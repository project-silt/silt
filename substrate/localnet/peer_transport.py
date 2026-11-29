"""Connect two validators exclusively through separate IPv4 and IPv6 peer endpoints."""
import argparse
import hashlib
import http.client
import json
from pathlib import Path
import socket
import tempfile

from anchored_handoff import install_manifest
from handoff import Node, SUBSIDY, account_entry, mine_and_sync, require, reserve_ports, wait_for
from transaction_consensus import signed


def call(address, port, method, path, data=b'', token=None):
    conn = http.client.HTTPConnection(address, port, timeout=10)
    try:
        headers = {'Authorization': 'Bearer ' + token} if token else {}
        conn.request(method, path, data, headers=headers)
        response = conn.getresponse()
        body = response.read()
        return response.status, json.loads(body) if body else None
    finally:
        conn.close()


def run(binary, work):
    cfg = dict(anchored_launch=True, economy=True, pow_blocks=12, snapshot_height=10,
               bootstrap_height=6, difficulty=32, seats=2, min_signers=2, min_self_bond=100_000_000,
               min_signing_stake=200_000_000, maturity=1)
    (work / 'spec.json').write_text(json.dumps(cfg))
    operator_a, operator_b, p4 = reserve_ports(3)
    with socket.socket(socket.AF_INET6, socket.SOCK_STREAM) as sock:
        sock.bind(('::1', 0))
        p6 = sock.getsockname()[1]
    a = Node('a', operator_a, [f'[::1]:{p6}'], work, binary, extra_args=('--peer-listen', f'127.0.0.1:{p4}'))
    b = Node('b', operator_b, [f'127.0.0.1:{p4}'], work, binary, extra_args=('--peer-listen', f'[::1]:{p6}'))
    try:
        for node in (a, b):
            node.start()
            node.rpc('/pause', post=True)
        blocked = []
        for host, port, owner in [('127.0.0.1', p4, a), ('::1', p6, b)]:
            require(call(host, port, 'GET', '/sync/tip')[0] == 200, 'peer endpoint unavailable')
            for method, route in [('POST', '/mine-once'), ('POST', '/pause'), ('POST', '/launch-manifest'),
                                  ('GET', '/status'), ('POST', '/')]:
                status, _ = call(host, port, method, route, token=owner.token)
                require(status == 403, f'{route} should be private even with the correct operator token')
                blocked.append([owner.name, route, status])
        for height in range(1, 13):
            if height == 4:
                for voter in [a,b]:
                    voter.rpc('/bond/100000000', post=True)
                wait_for('signed bonds over peer endpoints', lambda: a.rpc('/pool')['count'] == 2)
            mine_and_sync(b if height == 2 else a, [a,b], height)
        election = a.rpc('/launch-anchor')['candidate']
        a.rpc(f'/launch-anchor/{election["height"]}/{election["hash"]}', post=True)
        require(install_manifest(b, a.rpc('/launch-manifest'))[0] == 200, 'private anchor installation failed')
        a.rpc('/resume', post=True)
        wait_for('two endpoint identities signing the handoff', lambda: b.rpc('/status')['height'] >= 13)
        handoff = b.rpc('/block/13')
        require(handoff['posIssued'] == SUBSIDY and set(handoff['signers']) == {a.account,b.account},
                'handoff did not carry the two elected signatures')
        before = account_entry(a.rpc('/status')['ledger'], 'nonces', b.account)
        recipient = [83] * 32
        tx = signed(b, before, {'Transfer': {'to': recipient, 'amount': 177}})
        status, _ = call('::1', p6, 'POST', '/transaction', bytes.fromhex(tx['scale']))
        require(status == 200, 'public signed transaction submission failed')
        wait_for('public submission finalized on both operators', lambda:
                 all(account_entry(n.rpc('/status')['ledger'], 'nonces', b.account) == before+1 for n in (a,b)))
        a.rpc('/pause', post=True)
        wait_for('same finalized head over static peers', lambda:
                 a.standard_rpc('chain_getFinalizedHead') == b.standard_rpc('chain_getFinalizedHead'))
        final = a.rpc('/status')
        payment = None
        for height in range(14, final['height']+1):
            for row in b.rpc(f'/economy/{height}')['receipts']:
                if bytes(row['tx']).hex() == tx['tx_id']:
                    require(row['error'] is None and payment is None, 'duplicate or failed public transaction')
                    payment = height
        require(payment is not None and account_entry(final['ledger'],'balances',bytes(recipient).hex()) == 177,
                'public transfer did not settle')
        return dict(peerTransport='HTTP over separate IPv4 and IPv6 peer sockets', privateControls=blocked,
                    handoffHash=handoff['hash'], handoffSigners=handoff['signers'], handoffPosIssued=SUBSIDY,
                    publicTransaction=tx['tx_id'], includedAt=payment, finalized=final['hash'])
    finally:
        for node in [a,b]:
            node.stop()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', type=Path, required=True)
    parser.add_argument('--report', type=Path, required=True)
    args = parser.parse_args()
    if args.report.exists():
        parser.error('choose a new report path')
    binary = args.node.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix='silt-peer-transport-') as directory:
        report = run(binary, Path(directory))
    report['binarySha256'] = hashlib.sha256(binary.read_bytes()).hexdigest()
    with args.report.open('x') as out:
        json.dump(report, out, indent=2)
        out.write('\n')
