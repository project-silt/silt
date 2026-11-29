"""Run a disposable, multi-process Silt validator outage and catch-up drill."""
import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import signal
import socket
import subprocess
import tempfile
import time
from contextlib import ExitStack

SUBSIDY = 250_000_000
GATE = 32
SPEC = dict(pow_blocks=GATE, snapshot_height=24, difficulty=256, seats=4, min_signers=3,
            min_signing_stake=750_000_000, min_self_bond=150_000_000, maturity=1)
BONDS = (310_000_000, 300_000_000, 290_000_000, 285_000_000, 180_000_000)
NOMINATION = 150_000_000


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def native_holdings(ledger):
    return (sum(row[1] for row in ledger['balances']) + sum(row[1] for row in ledger['bonds'])
            + sum(row[1] for row in ledger['nominations']) + sum(row[2] for row in ledger['immature']))


def account_entry(ledger, field, account):
    return dict((bytes(key).hex(), amount) for key, amount in ledger[field]).get(account, 0)


def compact(n):
    if n < 1 << 6:
        return bytes([n << 2])
    if n < 1 << 14:
        return ((n << 2) + 1).to_bytes(2, 'little')
    if n < 1 << 30:
        return ((n << 2) + 2).to_bytes(4, 'little')
    return bytes([3]) + n.to_bytes(4, 'little')


def header_bytes(header, logs):
    return (bytes.fromhex(header['parentHash'][2:]) + compact(int(header['number'], 16))
            + bytes.fromhex(header['stateRoot'][2:]) + bytes.fromhex(header['extrinsicsRoot'][2:])
            + compact(len(logs)) + b''.join(logs))


def check_header(header, block, genesis):
    logs = [bytes.fromhex(log[2:]) for log in header['digest']['logs']]
    fingerprint = hashlib.blake2b(header_bytes(header, logs), digest_size=32).hexdigest()
    require(fingerprint == block['hash'], f'wrong SCALE header hash at {block["height"]}')
    if block['kind'] == 'pow':
        # SCALE DigestItem::Seal, engine "SILT", eight-byte little-endian nonce.
        require(len(logs) == 1 and logs[0][:6] == b'\x05SILT\x20' and len(logs[0]) == 14,
                'missing or malformed mining seal')
        nonce = int.from_bytes(logs[0][6:], 'little')
        candidate = hashlib.blake2b(header_bytes(header, []), digest_size=32).digest()
        digest = hashlib.sha384(b'silt-sdk-localnet-v1/pow\x00' + bytes.fromhex(genesis)
                                + bytes.fromhex(block['parent']) + block['height'].to_bytes(8, 'big')
                                + candidate + nonce.to_bytes(8, 'big')).digest()
        require(int.from_bytes(digest[:8], 'big') < (1 << 64) // SPEC['difficulty'],
                'mining seal failed independent verification')


def wait_for(label, check, timeout=60):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if check():
            return
        time.sleep(0.1)
    raise TimeoutError(label)


def reserve_ports(count):
    with ExitStack() as stack:
        ports = []
        for _ in range(count):
            sock = stack.enter_context(socket.socket())
            sock.bind(('127.0.0.1', 0))
            ports.append(sock.getsockname()[1])
        return ports


class Node:
    def __init__(self, name, port, peers, work, binary, key=True, extra_args=()):
        self.name, self.port, self.peers = name, port, peers
        self.binary, self.work = binary, work
        self.base = work / name
        self.key = work / (name + '.key') if key else None
        self.token = secrets.token_hex(32)
        self.process = None
        self.account = None
        self.extra_args = extra_args
        if self.key:
            self.account = subprocess.check_output([binary, 'keygen', self.key], text=True).strip()
            require(len(bytes.fromhex(self.account)) == 32, 'invalid keygen account')

    def start(self):
        args = [self.binary, 'run', '--spec', self.work / 'spec.json', '--base-path', self.base,
                '--port', str(self.port), '--peers', ','.join(str(p) for p in self.peers if p != self.port),
                '--interval-ms', '650']
        if self.key:
            args.extend(['--key', self.key])
        args.extend(self.extra_args)
        with (self.work / (self.name + '.log')).open('ab') as log:
            self.process = subprocess.Popen(args, stdout=log, stderr=log,
                                           env={**os.environ, 'SILT_CONTROL_TOKEN': self.token})
        def ready():
            require(self.process.poll() is None, f'{self.name} exited; see {self.work / (self.name + ".log")}')
            try:
                return self.rpc('/status') is not None
            except (OSError, http.client.HTTPException):
                return False
        wait_for('starting ' + self.name, ready)

    def stop(self):
        if self.process is not None and self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=4)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        self.process = None

    def rpc(self, path, post=False, authorized=True, expect_error=False):
        connection = http.client.HTTPConnection('127.0.0.1', self.port, timeout=10)
        headers = {'Authorization': 'Bearer ' + self.token} if post and authorized else {}
        try:
            connection.request('POST' if post else 'GET', path, headers=headers)
            response = connection.getresponse()
            body = response.read()
            if expect_error:
                return response.status
            require(response.status == 200, f'{self.name} {path}: HTTP {response.status} {body[:180]!r}')
            return json.loads(body) if body else None
        finally:
            connection.close()

    def standard_rpc(self, method, params=None):
        connection = http.client.HTTPConnection('127.0.0.1', self.port, timeout=10)
        try:
            body = json.dumps({'jsonrpc': '2.0', 'id': 1, 'method': method, 'params': params or []})
            connection.request('POST', '/', body, {'Content-Type': 'application/json'})
            reply = json.loads(connection.getresponse().read())
            require('result' in reply, f'{self.name} {method}: {reply}')
            return reply['result']
        finally:
            connection.close()


def open_localnet(binary, work, spec=SPEC):
    ports = reserve_ports(7)
    (work / 'spec.json').write_text(json.dumps(spec) + '\n')
    return [Node(name, port, ports, work, binary, key=(index < 6))
            for index, (name, port) in enumerate(zip('abcdefg', ports))]


def mine_and_sync(miner, peers, height):
    miner.rpc('/mine-once', post=True)
    block = miner.rpc(f'/block/{height}')
    require(block['kind'] == 'pow', f'{miner.name}: expected mining block {height}')
    wait_for(f'sync mining block {height}', lambda: all(n.rpc('/status')['height'] >= height and
             n.rpc(f'/block/{height}')['hash'] == block['hash'] for n in peers))
    return block


def fund_candidates(nodes):
    """Start six nodes with empty balances, mine funds and submit five bonds and a nomination."""
    peers = nodes[:-1]
    for peer in peers:
        peer.start()
    height = 0
    for _ in range(2):
        for miner in peers:
            height += 1
            mine_and_sync(miner, peers, height)
    for miner, amount in zip(peers, BONDS):
        miner.rpc(f'/bond/{amount}', post=True)
        height += 1
        mine_and_sync(miner, peers, height)
    nominator = peers[-1]
    nominator.rpc(f'/nominate/{NOMINATION}/{peers[4].account}', post=True)
    mine_and_sync(nominator, peers, height + 1)
    return height + 1


def verify_history(nodes, reference_node, terminal_height=GATE):
    """Check every peer against independent header, custody and per-phase issuance calculations."""
    tip = reference_node.rpc('/status')
    genesis = reference_node.rpc('/block/0')['hash']
    checked, canonical_hashes = [], set()
    last_hash = None
    for h in range(tip['height'] + 1):
        reference = reference_node.rpc(f'/block/{h}')
        fields = ('height', 'kind', 'hash', 'parent', 'stateRoot', 'powIssued', 'posIssued', 'existing')
        canonical = {k: reference[k] for k in fields}
        block_id = reference_node.standard_rpc('chain_getBlockHash', [h])
        require(block_id == '0x' + canonical['hash'], 'standard RPC returned a different hash')
        check_header(reference_node.standard_rpc('chain_getHeader', [block_id]), canonical, genesis)
        for node in nodes:
            actual = node.rpc(f'/block/{h}')
            require(all(actual[k] == canonical[k] for k in fields), f'{node.name}: disagreed at height {h}')
            require(actual['ledger'] == reference['ledger'] and native_holdings(actual['ledger']) == h * SUBSIDY,
                    f'{node.name}: account holdings or nonces differed at height {h}')
        require(h == canonical['height'] and (h == 0 or canonical['parent'] == last_hash), f'broken parent at {h}')
        require(canonical['hash'] not in canonical_hashes, f'repeated canonical hash at {h}')
        expected_kind = 'genesis' if h == 0 else 'pow' if h <= terminal_height else 'pos'
        require(canonical['kind'] == expected_kind, f'wrong consensus phase at {h}')
        require(int(canonical['powIssued']) == min(h, terminal_height) * SUBSIDY and
                int(canonical['posIssued']) == max(0, h - terminal_height) * SUBSIDY and
                int(canonical['existing']) == h * SUBSIDY, f'subsidy or supply mismatch at {h}')
        canonical_hashes.add(canonical['hash'])
        checked.append(canonical)
        last_hash = canonical['hash']
    return checked, canonical_hashes


def drill(binary, work, on_verified):
    nodes = open_localnet(binary, work)
    a, b, c, d, e, nominator, fresh = nodes
    report = {'profile': SPEC, 'binarySha256': hashlib.sha256(binary.read_bytes()).hexdigest(),
              'subsidyGrains': SUBSIDY, 'peers': {n.name: n.account for n in nodes}}
    try:
        height = fund_candidates(nodes)
        require(b.rpc('/mine-once', post=True, authorized=False, expect_error=True) in (401, 403),
                'unauthenticated operator call was accepted')

        def mine(miner):
            nonlocal height
            height += 1
            mine_and_sync(miner, [n for n in nodes if n.process], height)
        while height < GATE - 2:
            mine(b)
        report['beforeOutage'] = {'height': height, 'hash': b.rpc('/status')['hash']}
        a.stop()
        c.stop()
        report['outage'] = {'stopped': ['a', 'c'], 'remainingElected': ['b', 'e'], 'heightStopped': height,
                            'firstRestart': 'c', 'secondRestart': 'a', 'freshDatabasePeer': 'g'}
        print(f'Stopped elected validators a and c at height {height}.', flush=True)

        while height < GATE + 3:
            if height == GATE:
                b.rpc('/bond/1', post=True)
            mine(b)
        anchor = b.rpc(f'/block/{GATE}')
        genesis = b.rpc('/block/0')['hash']
        require(b.standard_rpc('chain_getFinalizedHead') == '0x' + genesis, 'PoW tip reported as finalized')
        expected_backing = {n.account: amount for n, amount in zip(nodes[:3], BONDS[:3])}
        expected_backing[e.account] = BONDS[4] + NOMINATION
        elected = {row['account']: int(row['stake']) for row in anchor['committee']}
        require(elected == expected_backing, f'election mismatch: {elected}')
        report['electedAtCheckpoint'] = elected
        report['terminalPow'] = {'height': GATE, 'hash': anchor['hash'], 'stateRoot': anchor['stateRoot']}
        provisional = [b.rpc(f'/block/{h}') for h in range(GATE + 1, height + 1)]
        require(all(row['kind'] == 'pow' and int(row['posIssued']) == 0 for row in provisional),
                'unexpected PoS block or issuance with only two elected keys online')
        require(int(provisional[-1]['powIssued']) == height * SUBSIDY, 'incorrect provisional mining subsidy')
        require(account_entry(provisional[-1]['ledger'], 'bonds', b.account) == BONDS[1] + 1,
                'the provisional signed bond was not included')
        time.sleep(2)
        require(all(n.rpc('/status')['hash'] == provisional[-1]['hash'] for n in [b, d, e, nominator]),
                'online nodes moved off the provisional tip without a quorum')
        report['provisionalPow'] = [{'height': r['height'], 'hash': r['hash'],
                                      'powIssued': r['powIssued'], 'posIssued': r['posIssued']} for r in provisional]
        print(f'With 2/4 elected keys online, the chain reached PoW height {height}.', flush=True)

        c.start()
        online = [b, c, d, e, nominator]
        wait_for('PoS handoff with one validator still offline',
                 lambda: all(n.rpc('/status')['phase'] == 'pos' and n.rpc('/status')['height'] >= GATE + 3 for n in online),
                 timeout=90)
        first = b.rpc(f'/block/{GATE + 1}')
        require(first['kind'] == 'pos' and first['parent'] == anchor['hash'], 'wrong handoff parent')
        require(set(first['signers']) == {b.account, c.account, e.account} and len(first['signers']) == 3,
                'first PoS block lacks the expected three distinct signers')
        require(account_entry(first['ledger'], 'bonds', b.account) == BONDS[1] and
                account_entry(first['ledger'], 'nonces', b.account) == account_entry(anchor['ledger'], 'nonces', b.account),
                'orphaned bond or nonce survived handoff')
        report['orphanedBond'] = {'account': b.account, 'canonicalGrains': BONDS[1],
                                  'provisionalGrains': BONDS[1] + 1,
                                  'restoredNonce': account_entry(first['ledger'], 'nonces', b.account)}
        report['firstPos'] = {k: first[k] for k in ['height', 'hash', 'parent', 'stateRoot', 'signers', 'powIssued', 'posIssued']}
        print(f'After c restarted, three elected validators certified height {GATE + 1} while a remained offline.', flush=True)

        a.start()
        fresh.start()
        wait_for('restarted and fresh peers catching up',
                 lambda: all(n.rpc('/status')['phase'] == 'pos' and n.rpc('/status')['height'] >= GATE + 5 for n in nodes))
        for node in nodes:
            node.rpc('/pause', post=True)

        def common_tip():
            tips = [n.rpc('/status') for n in nodes]
            return len({(t['height'], t['hash'], t['stateRoot']) for t in tips}) == 1
        wait_for('identical paused tips', common_tip)
        tip = b.rpc('/status')
        checked, canonical_hashes = verify_history(nodes, b)
        require(not canonical_hashes.intersection(row['hash'] for row in provisional), 'orphan subsidy block survived')
        require(b.rpc('/mine-once', post=True, expect_error=True) >= 400, 'mining accepted after finality')
        tips = {}
        for node in nodes:
            status = node.rpc('/status')
            require(node.standard_rpc('chain_getFinalizedHead') == '0x' + status['hash'],
                    f'{node.name}: finalized hash differs from the certified tip')
            tips[node.name] = {k: status[k] for k in ['height','hash','stateRoot','powIssued','posIssued','existing']}
        report.update({'canonicalBlocks': checked, 'checkedPeers': len(nodes), 'tips': tips})
        print(f'All {len(nodes)} peers matched from genesis through {tip["height"]}; '
              f'{tip["powIssued"]} PoW grains + {tip["posIssued"]} PoS grains = {tip["existing"]} live grains.', flush=True)
        on_verified(report, nodes)
    finally:
        for node in nodes:
            node.stop()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', required=True, type=Path, help='compiled silt-node executable')
    parser.add_argument('--report', type=Path, help='write a new JSON receipt after all checks pass')
    parser.add_argument('--work-dir', type=Path, help='a new directory to preserve databases and logs (contains disposable keys)')
    parser.add_argument('--keep-open', action='store_true',
                        help='keep peers serving local RPC with production paused after verification; requires --work-dir')
    args = parser.parse_args()
    binary = args.node.resolve(strict=True)
    if args.report and args.report.exists():
        parser.error('choose a new report path')
    if args.keep_open and not args.work_dir:
        parser.error('--keep-open requires --work-dir')

    def verified(result, nodes):
        if args.report:
            with args.report.open('x') as output:
                json.dump(result, output, indent=2)
                output.write('\n')
        if not args.keep_open:
            return
        addresses = {n.name: f'http://127.0.0.1:{n.port}' for n in nodes}
        (args.work_dir / 'peers.json').write_text(json.dumps(addresses, indent=2) + '\n')
        command_file = args.work_dir / 'command'
        print(f'All nodes are serving at the verified height. Observer RPC: {addresses["g"]}. '
              f'Write pause, resume or stop to {command_file}.', flush=True)
        while True:
            time.sleep(0.5)
            if not command_file.exists():
                continue
            command = command_file.read_text().strip()
            if command not in ('pause', 'resume', 'stop'):
                continue
            command_file.unlink()
            if command == 'stop':
                break
            for node in nodes:
                node.rpc('/' + command, post=True)

    def shutdown(_number, _frame):
        raise SystemExit(0)
    signal.signal(signal.SIGTERM, shutdown)
    if args.work_dir:
        args.work_dir.mkdir(mode=0o700, parents=True)
        drill(binary, args.work_dir, verified)
    else:
        with tempfile.TemporaryDirectory(prefix='silt-localnet-') as work:
            drill(binary, Path(work), verified)


if __name__ == '__main__':
    main()
