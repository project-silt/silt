"""Reusable helpers for transaction-bearing SILT localnet drills."""
import http.client
import json
import shutil
import subprocess
import time
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path

from handoff import Node, SUBSIDY, account_entry, mine_and_sync, require, reserve_ports, wait_for

BASE_FEE = 1_000_000
GRAIN = 1_000_000_000


@dataclass(frozen=True)
class Wallet:
    key: Path
    account: str

    @property
    def raw(self):
        return list(bytes.fromhex(self.account))


def stage_binary(binary, work):
    """Pin the executable inode for the run even if another process rebuilds the node."""
    pinned = work / "silt-node-run"
    shutil.copyfile(binary, pinned)
    pinned.chmod(0o700)
    return pinned


def new_wallet(binary, work, name):
    key = work / (name + '.key')
    return Wallet(key, subprocess.check_output([binary, 'keygen', key], text=True).strip())


def submit_scale(node, wire):
    """Submit a signed SCALE transaction through the public endpoint."""
    connection = http.client.HTTPConnection('127.0.0.1', node.port, timeout=15)
    try:
        connection.request('POST', '/transaction', bytes.fromhex(wire),
                           {'Content-Type': 'application/octet-stream'})
        reply = connection.getresponse()
        return reply.status, json.loads(reply.read())
    finally:
        connection.close()


class Client:
    """A public client that scans finalized block receipts for its exact signed transaction."""
    def __init__(self, binary, work, node):
        self.binary = binary
        self.work = work
        self.node = node

    def wallet(self, *args):
        return subprocess.check_output([self.binary, 'wallet', *args], text=True).strip()

    def height(self):
        return self.node.rpc('/status')['height']

    def block(self, height=None):
        return self.node.rpc('/block/' + str(self.height() if height is None else height))

    def next_nonce(self, wallet):
        return account_entry(self.block()['ledger'], 'nonces', wallet.account)

    def sign(self, wallet, action, nonce=None):
        nonce = self.next_nonce(wallet) if nonce is None else nonce
        return json.loads(self.wallet('sign', '--key', wallet.key,
                                     '--genesis', self.work / 'spec.json', '--nonce', str(nonce),
                                     '--action', json.dumps(action)))

    def authorize(self, sponsor, worker, action, expires):
        raw_hash = json.loads(self.wallet('hash-call', '--call', json.dumps(action)))
        return self.paid(sponsor, {'Grant': {'worker': worker.raw, 'nonce': self.next_nonce(worker),
                                'call_hash': list(bytes.fromhex(raw_hash)), 'expires': expires}})

    def paid(self, wallet, call, fee='Native'):
        return self.send(wallet, {'Paid': {'fee': fee, 'call': call}})

    def send(self, wallet, action, expect_error=False):
        start = self.height()
        signed = self.sign(wallet, action)
        status, response = submit_scale(self.node, signed['scale'])
        require(status == 200, f'submission rejected: {response}')
        cursor = start
        found = []

        def locate():
            nonlocal cursor
            # Query fixed heights so a later proposal cannot replace our result.
            while cursor <= self.height():
                block = self.block(cursor)
                for receipt in block['ledger'].get('receipts', []):
                    if bytes(receipt['tx']).hex() == signed['tx_id']:
                        found.append((block, receipt))
                        break
                cursor += 1
                if found:
                    return True
            return False

        wait_for('finalized receipt for ' + signed['tx_id'], locate, timeout=90)
        block, receipt = found[0]
        final_hash = self.node.standard_rpc('chain_getFinalizedHead')
        final_header = self.node.standard_rpc('chain_getHeader', [final_hash])
        require(int(final_header['number'], 16) >= block['height'] and
                self.node.standard_rpc('chain_getBlockHash', [block['height']]) == '0x' + block['hash'],
                'receipt is outside finalized history')
        message = bytes(receipt['error'] or []).decode()
        require(bool(message) == expect_error, f'unexpected dispatch result: {message}')
        return {'height': block['height'], 'block': block['hash'], 'tx': signed['tx_id'],
                'nonce': receipt['nonce'], 'fee': receipt['fee'], 'sold': receipt['asset_sold'],
                'change': receipt['native_change'], 'error': message or None}


@contextmanager
def network(binary, work, session_upgrade_at=None, *, timed_pow=False, public_reads=False, retained_depth=None):
    """An economic localnet with two independently mined, staked validators and one observer."""
    spec = dict(pow_blocks=32, snapshot_height=24, bootstrap_height=8, anchored_launch=True,
                economy=True, difficulty=4, seats=2, min_signers=2,
                min_self_bond=100_000_000, min_signing_stake=200_000_000, maturity=1)
    if session_upgrade_at is not None:
        spec['session_upgrade_at'] = session_upgrade_at
    if timed_pow:
        spec['mining_start_ms'] = int(time.time() * 1000) - 1_000
    if retained_depth is not None:
        spec['sessions'] = True
    (work / 'spec.json').write_text(json.dumps(spec) + '\n')
    reserved = reserve_ports(4 if public_reads else 3)
    ports = reserved[:3]
    nodes = [Node(name, port, ports, work, binary, key=i < 2)
             for i, (name, port) in enumerate(zip(('miner-a', 'miner-b', 'observer'), ports))]
    a, b, observer = nodes
    if retained_depth is not None:
        a.extra_args=('--retain-blocks',str(retained_depth))
    if public_reads:
        observer.reader_port = reserved[3]
        observer.extra_args = ('--peer-listen', f'127.0.0.1:{observer.reader_port}')
    try:
        for node in nodes:
            node.start()
        for h in range(1, 5):
            mine_and_sync(a if h % 2 else b, nodes, h)
        for node in (a, b):
            node.rpc('/bond/100000000', post=True)
        wait_for('both independent signed bonds', lambda: a.rpc('/pool')['count'] == 2)
        for h in range(5, 9):
            mine_and_sync(a, nodes, h)
        anchor = a.rpc('/launch-anchor')['candidate']
        require(anchor['height'] == 8, 'unexpected first funded election')
        for node in nodes:
            node.rpc(f"/launch-anchor/{anchor['height']}/{anchor['hash']}", post=True)
        for h in range(9, 33):
            mine_and_sync(a, nodes, h)
        wait_for('three nodes reaching the first staking block', lambda:
                 all(n.rpc('/status')['phase'] == 'pos' for n in nodes), timeout=90)
        first = observer.rpc('/block/33')
        require(first['powIssued'] == 32 * SUBSIDY and first['posIssued'] == SUBSIDY and
                all(n.rpc('/block/33')['hash'] == first['hash'] for n in nodes),
                'handoff reward or hash disagreement')
        yield Client(binary, work, observer), nodes, first
    finally:
        for node in nodes:
            node.stop()


def asset_view(snapshot, ticker):
    return next(v for v in snapshot['subnets'] if bytes(v['id']).decode() == ticker)


def token_balance(view, wallet):
    return account_entry(view, 'balances', wallet.account)
