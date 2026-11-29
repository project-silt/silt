"""Exercise competing PoS transactions on v7 or the v8 session turnover."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import http.client
import json
from pathlib import Path
import subprocess
import tempfile

from anchored_handoff import install_manifest
from checkpoint_partition import Partition
from handoff import SPEC, SUBSIDY, account_entry, mine_and_sync, open_localnet, require, wait_for


ASSET = list(b"VEC")
FEE = 1_000_000


def signed(owner, nonce, action):
    cmd = [owner.binary, 'wallet', 'sign', '--key', owner.key, '--genesis', owner.work / 'spec.json',
           '--nonce', str(nonce), '--action', json.dumps(action)]
    return json.loads(subprocess.check_output(cmd, text=True))


def send(node, tx):
    connection = http.client.HTTPConnection('127.0.0.1', node.port, timeout=10)
    try:
        connection.request('POST', '/transaction', bytes.fromhex(tx['scale']))
        response = connection.getresponse()
        body = response.read()
        require(response.status == 200, f'{node.name} refused signed transaction: {body[:200]!r}')
    finally:
        connection.close()


def business(section, name, **args):
    return {'Paid': {'fee': 'Native', 'call': {section: {name: args}}}}


def members(block):
    return {m['account']: m['stake'] for m in block['committee']}


def common(nodes, height):
    first = nodes[0].rpc(f'/block/{height}')
    wait_for(f'finalized block {height} on every online peer', lambda:
             all(n.rpc('/status')['height'] >= height and n.rpc(f'/block/{height}')['hash'] == first['hash']
                 for n in nodes))
    return first


def advance(leader, peers, target):
    leader.rpc('/resume', post=True)
    wait_for(f'{leader.name} finalizing {target}', lambda: leader.rpc('/status')['height'] >= target)
    leader.rpc('/pause', post=True)
    block = common(peers, target)
    require(leader.rpc('/status')['height'] == target, 'localnet advanced past the requested checkpoint')
    return block


def set_running(nodes, enable):
    with ThreadPoolExecutor(len(nodes)) as pool:
        list(pool.map(lambda n: n.rpc('/resume' if enable else '/pause', post=True), nodes))


def receipts(economy):
    return {bytes(row['tx']).hex(): row for row in economy['receipts']}


def stage(leader, peers, height, txs):
    for tx in txs:
        send(leader, tx)
    wait_for('ordered mempool gossip before proposal', lambda:
             len({n.rpc('/pool')['hash'] for n in peers}) == 1 and
             leader.rpc('/pool')['count'] == len(txs))
    advance(leader, peers, height)
    result = receipts(leader.rpc(f'/economy/{height}'))
    require(set(result) == {tx['tx_id'] for tx in txs}, 'wrong set of finalized transactions')
    for tx_id, row in result.items():
        require(row['error'] is None and row['fee'] == FEE, f'failed execution or incorrect fee for {tx_id}: {row}')


def drill(binary, work, require_turnover):
    bond = 150_000_000
    cfg = dict(SPEC, anchored_launch=True, economy=True, bootstrap_height=20,
               seats=4, min_signers=3, min_signing_stake=3*bond, min_self_bond=bond)
    # v8 certifies the sixteenth session block with outgoing keys and installs the next roster.
    boundary = cfg['pow_blocks'] + (16 if require_turnover else 17)
    if require_turnover:
        cfg['sessions'] = True
    nodes = open_localnet(binary, work, cfg)
    a, b, c, d, owner, worker, observer = nodes
    peers = nodes[:6]
    islands = [[a, c, owner], [b, d, worker]]
    try:
        with Partition(islands) as links:
            for node in peers:
                node.start()
                node.rpc('/pause', post=True)
            funding = [a, b, c, d] * 2 + [owner] * 7 + [worker]
            for h in range(1, 33):
                miner = funding[h-1] if h <= len(funding) else a
                if h == 17:
                    for validator in (a, b, c, d):
                        validator.rpc(f'/bond/{bond}', post=True)
                    wait_for('all mining bonds', lambda: a.rpc('/pool')['count'] == 4)
                mine_and_sync(miner, peers, h)
            first_election = a.rpc('/launch-anchor')['candidate']
            require(first_election['height'] == 20, 'unexpected election height')
            a.rpc(f'/launch-anchor/20/{first_election["hash"]}', post=True)
            manifest = a.rpc('/launch-manifest')
            for n in peers[1:]:
                require(install_manifest(n, manifest)[0] == 200, 'launch manifest refused')
            handoff = advance(a, peers, 33)
            require(handoff['powIssued'] == 32*SUBSIDY and handoff['posIssued'] == SUBSIDY,
                    'handoff paid twice or missed a subsidy')
            require(members(handoff) == {v.account: bond for v in (a, b, c, d)}, 'wrong launch committee')

            rules = dict(policy='Dot', split=dict(miner=10_000, reviewers=0, owner=0), admission='Open')
            register = business('Subnet', 'Register', id=ASSET, rules=rules, fixed=True, lot_size=1,
                                max_burn=1_000_000_000, bootstrap_miner=None)
            assign = business('Subnet', 'Open', id=ASSET, version=1, worker=list(bytes.fromhex(worker.account)),
                              deadline=100, assignment={'Dot': {'left': [3], 'right': [4]}}, bounty=0, fee_per_vote=0)
            stage(a, peers, 34, [signed(owner, 0, register), signed(owner, 1, assign)])
            submit = business('Subnet', 'Submit', id=ASSET, task=1, output={'Integer': 12})
            sell = business('Market', 'Place', asset=ASSET, side='Sell', quantity=10, price=5000)
            stage(a, peers, 35, [signed(worker, 0, submit), signed(worker, 1, sell)])
            stage(a, peers, 36, [signed(owner, 2, {'Bond': {'amount': 350_000_000}})])
            before = advance(a, peers, boundary-1)
            require(members(before) == members(handoff), 'stake changed the signing committee mid-session')
            view = a.rpc(f'/economy/{boundary-1}')['subnets'][0]
            require(len(view['book']['asks']) == 1 and view['book']['asks'][0]['remaining'] == 10,
                    'worker order lacks its ten grains of collateral')
            ask_id = view['book']['asks'][0]['id']
            cancel = signed(worker, 2, business('Market', 'Cancel', asset=ASSET, id=ask_id))
            keep_cash = signed(owner, 3, {'Transfer': {'to': list(bytes.fromhex(worker.account)), 'amount': 2}})
            # Same worker nonce on both islands. On the other island an independent buyer fills
            # the resting ask and the worker signs a separate transfer instead of cancelling.
            alternative = signed(worker, 2, {'Transfer': {'to': list(bytes.fromhex(owner.account)), 'amount': 1}})
            buy = signed(owner, 3, business('Market', 'Place', asset=ASSET, side='Buy', quantity=10, price=5000))
            links.cut()
            send(a, cancel)
            send(a, keep_cash)
            send(b, alternative)
            send(b, buy)
            for side in islands:
                wait_for('each side receiving its own transaction set', lambda:
                         all(n.rpc('/pool')['count'] == 2 for n in side) and
                         len({n.rpc('/pool')['hash'] for n in side}) == 1)
            set_running(peers, True)

            def split_votes():
                votes = [v.rpc('/checkpoint')['prepared'] for v in (a, c, b, d)]
                return (all(v and v['height'] == boundary and v['view'] == 0 for v in votes) and
                        votes[0]['hash'] == votes[1]['hash'] and votes[2]['hash'] == votes[3]['hash']
                        and votes[0]['hash'] != votes[2]['hash'])

            wait_for('opposing preparations at the session boundary', split_votes)
            choices = [a.rpc('/checkpoint')['prepared']['hash'], b.rpc('/checkpoint')['prepared']['hash']]
            require(all(n.rpc('/status')['height'] == boundary-1 for n in peers), 'a minority certified a transaction')
            c.stop()
            b.stop()
            b.start()
            require(b.rpc('/checkpoint')['prepared']['hash'] == choices[1], 'restart lost the prepared choice')
            rejected = links.heal()
            require(rejected > 0, 'partition did not isolate the voters')
            online = [v for v in peers if v is not c]
            wait_for('quorum recovering after voter restart and one continued outage', lambda:
                     all(v.rpc('/status')['height'] >= boundary+1 for v in online), timeout=120)
            set_running(online, False)
            winner = common(online, boundary)
            require(winner['hash'] in choices and winner['checkpointView'] > 0,
                    f'expected one of {choices}, finalized {winner["hash"]} in view {winner["checkpointView"]}')
            require(c.account not in winner['signers'] and set(winner['signers']) <= set(members(before)),
                    'wrong voters certified the boundary block')
            result = a.rpc(f'/economy/{boundary}')
            paid = receipts(result)
            require(all(row['error'] is None and row['fee'] == FEE for row in paid.values()), 'unexpected execution failure')
            cancelled = winner['hash'] == choices[0]
            require(set(paid) == ({cancel['tx_id'], keep_cash['tx_id']} if cancelled else {alternative['tx_id'], buy['tx_id']}),
                    'one of the losing proposal transactions settled at the disputed height')
            subnet = result['subnets'][0]
            supply = subnet['subnet']['issued']
            assets = {bytes(k).hex(): v for k, v in subnet['balances']}
            require(not subnet['book']['bids'] and not subnet['book']['asks'] and
                    assets.get(worker.account) == supply-(0 if cancelled else 10) and
                    assets.get(owner.account, 0) == (0 if cancelled else 10), 'wrong order settlement or refund')
            require(account_entry(winner['ledger'], 'nonces', worker.account) == 3 and
                    winner['posIssued'] == (boundary-32)*SUBSIDY, 'nonce or subsidy paid twice')
            after = common(online, boundary+1)
            if require_turnover:
                require(set(members(winner)) != set(members(before)) and owner.account in members(winner),
                        'session boundary failed to elect the newly bonded candidate')
                require(owner.account in after['signers'], 'newly required signing stake did not certify the next block')
            require(set(after['signers']) <= set(members(winner)), 'next block used a superseded committee')

            c.start()
            c.rpc('/pause', post=True)
            observer.start()
            observer.rpc('/pause', post=True)
            require(install_manifest(observer, manifest)[0] == 200, 'cold observer rejected launch manifest')
            wait_for('all seven heads stable after reconnect', lambda:
                     len({n.standard_rpc('chain_getFinalizedHead') for n in nodes}) == 1)
            require(all(n.rpc(f'/block/{boundary}')['hash'] == winner['hash'] and n.rpc(f'/economy/{boundary}') == result
                        and n.rpc('/block/33')['posIssued'] == SUBSIDY for n in nodes), 'cold replay disagreed')
            observer.stop()
            observer.peers = []
            observer.start()
            require(observer.rpc(f'/economy/{boundary}') == result and observer.rpc('/block/33')['hash'] == handoff['hash'],
                    'offline restart changed settlement or handoff')
            return dict(genesis=manifest['genesis'], launchElection=first_election,
                        handoff=dict(height=33, hash=handoff['hash'], powIssued=handoff['powIssued'], posIssued=SUBSIDY),
                        partitionParent=before['hash'], competingBlocks=choices, offline=c.account, restarted=b.account,
                        rejectedCrossConnections=rejected, winningBlock=winner['hash'], retryView=winner['checkpointView'],
                        settlement='cancel' if cancelled else 'fill', receipts=sorted(paid), workerNonce=3,
                        disputedHeight=boundary, nextHeight=boundary+1, oldCommittee=members(before), nextCommittee=members(winner),
                        boundarySigners=winner['signers'], nextSigners=after['signers'], coldReplayVerified=True,
                        finalizedByPeer={n.name:n.standard_rpc('chain_getFinalizedHead') for n in nodes})
    finally:
        for n in nodes:
            n.stop()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', type=Path, required=True)
    parser.add_argument('--report', type=Path, required=True)
    parser.add_argument('--require-turnover', action='store_true')
    args = parser.parse_args()
    if args.report.exists():
        parser.error('choose a new report path')
    binary = args.node.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix='silt-transaction-consensus-') as path:
        report = drill(binary, Path(path), args.require_turnover)
    report['binarySha256'] = hashlib.sha256(binary.read_bytes()).hexdigest()
    with args.report.open('x') as out:
        json.dump(report, out, indent=2)
        out.write('\n')
