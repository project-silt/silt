"""Split before the first election, then test bootstrap recovery or replay the historical profile."""
import argparse
import hashlib
import json
import tempfile
import time
from pathlib import Path
from urllib.request import urlopen

from checkpoint_partition import Partition, brief
from handoff import (BONDS, GATE, NOMINATION, SPEC, SUBSIDY, check_header, compact, fund_candidates,
                     mine_and_sync, open_localnet, require, verify_history, wait_for)
from mining_finality import D_BOND, check_payout, committee, finalized, proof


def verify_recovery(nodes, online, common, branches, provisional, heavier, work_tail):
    a, b, c, d, e, f, fresh = nodes
    winner, loser = (1, 0) if heavier == 'right' else (0, 1)
    mining_account = (d, b)[winner]
    election = branches[winner][0]
    transition = GATE + 1
    wait_for('connected peers switching to the most-work election',
             lambda: all(n.rpc('/status')['phase'] == 'pos' for n in online), timeout=100)
    expected_roster = {a.account: BONDS[0], b.account: BONDS[1], e.account: BONDS[4] + NOMINATION}
    if winner == 0:
        expected_roster[d.account] = BONDS[3] + D_BOND
    else:
        expected_roster[c.account] = BONDS[2]
    require(committee(election) == expected_roster, 'wrong independently calculated first electorate')
    certified = proof(b.rpc('/block/22'), expected_roster)
    if heavier == 'left':
        require(set(certified['signers']) == {b.account, d.account, e.account},
                'first certificate must include both B and E after preparing on the opposite anchor')
        # A has the winning mining history. F missed the vote and still has the losing election.
        a.start()
        f.start()
    wait_for('all six peers adopting the same first NPoS block',
             lambda: all(n.rpc('/status')['phase'] == 'pos' for n in nodes[:-1]) and
             len({n.rpc('/block/33')['hash'] for n in nodes[:-1]}) == 1)
    fresh.start()
    fresh.rpc('/pause', post=True)
    wait_for('fresh observer verifying the PoW and staking transition',
             lambda: fresh.rpc('/status')['phase'] == 'pos' and fresh.rpc('/status')['height'] >= GATE + 5)
    for n in nodes[:-1]:
        n.rpc('/pause', post=True)
    wait_for('seven matching finalized heads', lambda: len({finalized(n) for n in nodes}) == 1)
    canonical, hashes = verify_history(nodes, fresh)
    certs = [proof(fresh.rpc(f'/block/{h}'), expected_roster) for h in (22, 24, 32, 33)]
    for h in (20, 24, 32):
        block = fresh.rpc(f'/block/{h}')
        require(block['hash'] == branches[winner][h-20]['hash'] and committee(block) == expected_roster,
                f'wrong winning history or elected weights at {h}')
    orphan_hashes = {block['hash'] for block in branches[loser]} | {provisional['hash']}
    require(not orphan_hashes.intersection(hashes), 'a losing block or the provisional mining block 33 survived')
    first = fresh.rpc(f'/block/{transition}')
    terminal = fresh.rpc(f'/block/{GATE}')
    require(first['kind'] == 'pos' and first['parent'] == terminal['hash'], 'wrong first PoS parent')
    require(all(n.rpc('/mine-once', post=True, expect_error=True) >= 400 for n in nodes[:-1]),
            'mining was accepted after the handoff')
    payout = check_payout(nodes, common, terminal, first, mining_account, b, right_bond=0)
    heads = {n.name: finalized(n) for n in nodes}
    require(set(heads.values()) == {canonical[-1]['hash']}, 'one of the seven nodes disagreed on finality')
    work_tip = [provisional['height'], provisional['hash']]
    wait_for('seven peers retaining the winning mining proof',
             lambda: all(n.rpc('/chain').get('retainedWork') == work_tip for n in nodes))
    witness = bytes.fromhex(fresh.rpc('/bootstrap-work'))
    expected_work = (bytes.fromhex(canonical[0]['hash'] + election['hash'])
                     + election['height'].to_bytes(4, 'little') + work_tail)
    require(witness == expected_work, 'retained work differs from the sealed blocks mined before healing')
    require(all(bytes.fromhex(n.rpc('/bootstrap-work')) == witness for n in nodes), 'peers retained different work')
    # Re-execute the database from disk without an available peer or key.
    fresh.stop()
    fresh.peers = []
    fresh.start()
    replay, _ = verify_history([fresh, b], fresh)
    require(replay == canonical and finalized(fresh) == canonical[-1]['hash'] and
            fresh.rpc('/chain')['retainedWork'] == work_tip and fresh.rpc('/bootstrap-work') == witness.hex() and
            fresh.rpc(f'/block/{transition}') == first and
            [proof(fresh.rpc(f'/block/{v["height"]}'), expected_roster) for v in certs] == certs,
            'offline replay changed a certificate, a balance or issuance')
    return {'winner': heavier, 'electionRoster': expected_roster, 'certificates': certs,
            'canonicalHashes': [v['hash'] for v in canonical], 'orphanedHashes': sorted(orphan_hashes),
            'orphanedPow33': brief(provisional), 'firstPos': brief(first), 'payouts': payout,
            'finalTip': canonical[-1], 'finalizedByPeer': heads,
            'verifiedWork': {'tip': work_tip, 'proofSha256': hashlib.sha256(witness).hexdigest(),
                             'firstHeight': election['height'] + 1, 'lastHeight': provisional['height']},
            'offlineReplay': {'observer': fresh.name, 'heightsChecked': len(replay), 'tip': finalized(fresh)}}


def observe(binary, work, heavier=None, ratification=False):
    spec = dict(SPEC, bootstrap_height=20)
    if heavier:
        spec['pow_bootstrap_recovery'] = True
    if ratification:
        spec['bootstrap_ratification'] = True
    nodes = open_localnet(binary, work, spec)
    a, b, c, d, e, f, _ = nodes
    left, right = [a, c, d], [b, e, f]
    peers = nodes[:-1]
    names = {n.account: n.name for n in peers}

    def evidence(n):
        head = n.standard_rpc('chain_getFinalizedHead')
        header = n.standard_rpc('chain_getHeader', [head])
        return {'tip': brief(n.rpc('/status')), 'firstElection': n.rpc('/block/20')['hash'],
                'finalizedHeight': int(header['number'], 16), 'finalizedHash': head}

    try:
        with Partition([left, right]) as links:
            height = fund_candidates(nodes)
            for h in range(height + 1, 20):
                mine_and_sync(b, peers, h)
            common_block = b.rpc('/block/19')
            common = common_block['hash']
            links.cut()
            d.rpc('/bond/20000000', post=True)
            first = [mine_and_sync(d, left, 20), mine_and_sync(b, right, 20)]
            rosters = [sorted(names[row['account']] for row in block['committee']) for block in first]
            require(rosters == [list('abde'), list('abce')] and first[0]['hash'] != first[1]['hash']
                    and all(block['parent'] == common for block in first), 'expected distinct first elections')
            branches = [[first[0]], [first[1]]]
            for h in range(21, GATE + 1):
                branches[0].append(mine_and_sync(d, left, h))
                branches[1].append(mine_and_sync(b, right, h))
            # The extra provisional block makes the best-work preference unambiguous after reconnection.
            longer_miner, longer_group = (d, left) if heavier == 'left' else (b, right)
            provisional = mine_and_sync(longer_miner, longer_group, GATE + 1)
            work_tail = None
            if heavier:
                start, stop = first[0]['height'] + 1, provisional['height'] + 1
                genesis = longer_miner.rpc('/block/0')['hash']
                for h in range(start, stop):
                    blk = longer_miner.rpc(f'/block/{h}')
                    header = longer_miner.standard_rpc('chain_getHeader', ['0x' + blk['hash']])
                    check_header(header, blk, genesis)
                work_tail = compact(stop - start) + b''.join(
                    bytes.fromhex(longer_miner.rpc(f'/wire/{h}')) for h in range(start, stop))
            voters = [a, d, b, e]

            def prepared_on_both():
                return all((n.rpc('/checkpoint').get('prepared') or {}).get('height') == 22 for n in voters)

            wait_for('each half durably voting at the first mining checkpoint', prepared_on_both)
            ballots = {n.name: n.rpc('/checkpoint')['prepared'] for n in voters}
            for n in voters:
                island = 0 if n in left else 1
                require(ballots[n.name]['hash'] == branches[island][2]['hash']
                        and n.rpc('/checkpoint')['anchorHash'] == first[island]['hash'],
                        f'{n.name} did not prepare its own first mining checkpoint')
            before = {n.name: evidence(n) for n in peers}
            require(all(v['finalizedHeight'] == 0 and v['tip']['posIssued'] == 0 for v in before.values()),
                    'a group without the required votes certified during isolation')
            online = list(peers)
            restarted = None
            restart_receipt = None
            if heavier:
                restarted = b if heavier == 'left' else a
                restarted.stop()
                losing_anchor = first[1 if heavier == 'left' else 0]['hash']
                journals = list((restarted.base / 'votes').glob(f'*-22.{losing_anchor}.tentative'))
                require(len(journals) == 1, 'losing prepare journal missing while signer was stopped')
                require(all(not any((n.base / 'votes').glob('*-22.checkpoint')) for n in voters),
                        'a signer had already committed to one of the isolated elections')
                restarted.start()
                saved = restarted.rpc('/checkpoint')
                ballot = saved['prepared']
                require(saved['anchorHash'] == losing_anchor and ballot and ballot['hash'] == ballots[restarted.name]['hash'],
                        'losing prepare was not recovered on restart')
                restart_receipt = {'peer': restarted.name, 'anchor': losing_anchor, 'prepare': ballot}
            if heavier == 'left':
                # D alone on the left cannot finalize. Both B and E must change anchors.
                for offline in (a, f):
                    offline.stop()
                    online.remove(offline)
            blocked = links.heal()
            require(blocked > 0, 'partition filtered no peer traffic')
            # Check both cross-group relay paths directly so an unhealed link cannot explain a stall.
            relayed = {}
            for node in (d, b):
                port = links.forwarded[node.port]
                with urlopen(f'http://127.0.0.1:{port}/block/19', timeout=5) as response:
                    relayed[node.name] = json.load(response)['hash']
            require(all(value == common for value in relayed.values()), 'cross-group relay check failed')
            if heavier:
                result = verify_recovery(nodes, online, common_block, branches, provisional, heavier, work_tail)
                result.update({'scenario': f'block-19-split-{heavier}-has-more-work', 'profile': spec,
                               'commonHeight': 19, 'commonHash': common, 'rosters': rosters,
                               'accounts': {n.name: n.account for n in peers}, 'electionHashes': [v['hash'] for v in first],
                               'initialVotes': ballots, 'beforeReconnect': before,
                               'groups': [[n.name for n in side] for side in [left, right]],
                               'onlineAtReconnect': [n.name for n in online],
                               'joinedAfterHandoff': [n.name for n in peers if n not in online],
                               'restartedBeforeReconnect': restart_receipt,
                               'reconnectedProbes': relayed, 'blockedConnections': blocked, 'convergedToPos': True,
                               'binarySha256': hashlib.sha256(binary.read_bytes()).hexdigest()})
                print(f"{heavier} had more work: seven peers finalized {result['finalTip']['height']}, "
                      f"first staking issuance {result['firstPos']['posIssued']} grains.", flush=True)
                return result
            # Six-second voting views, four elected validators. Observe several complete rotations.
            start = time.monotonic()
            while time.monotonic() - start < 55:
                if all(n.rpc('/status')['phase'] == 'pos' for n in peers):
                    break
                time.sleep(0.5)
            elapsed = time.monotonic() - start
            after = {n.name: evidence(n) for n in peers}
            first_pos = {n.name: brief(n.rpc('/block/33')) for n in peers if n.rpc('/status')['phase'] == 'pos'}
            if first_pos:
                require(len(first_pos) == len(peers) and len({v['hash'] for v in first_pos.values()}) == 1
                        and all(v['posIssued'] == SUBSIDY and v['existing'] == 33 * SUBSIDY for v in first_pos.values()),
                        'handoff only partially converged or first PoS accounting disagreed')
            else:
                require(all(v['tip']['posIssued'] == 0 for v in after.values()), 'unexpected PoS issuance')
            return {'scenario': 'split-before-first-election', 'profile': spec, 'commonHeight': 19,
                    'commonHash': common, 'rosters': rosters, 'electionHashes': [v['hash'] for v in first],
                    'initialVotes': ballots,
                    'beforeReconnect': before, 'afterReconnect': after, 'firstPosByNode': first_pos,
                    'reconnectedProbes': relayed,
                    'convergedToPos': bool(first_pos), 'secondsObservedAfterReconnect': round(elapsed, 2),
                    'blockedConnections': blocked, 'binarySha256': hashlib.sha256(binary.read_bytes()).hexdigest()}
    finally:
        for n in nodes:
            n.stop()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', required=True, type=Path)
    parser.add_argument('--report', required=True, type=Path, help='new JSON receipt')
    parser.add_argument('--recover', action='store_true', help='require v4 recovery with each fork in turn having more work')
    parser.add_argument('--ratification', action='store_true', help='repeat the preliminary-vote recovery drill under v5 rules')
    parser.add_argument('--work-dir', type=Path, help='new directory to retain logs, databases and disposable keys')
    args = parser.parse_args()
    if args.ratification and not args.recover:
        parser.error('--ratification requires --recover')
    if args.report.exists():
        parser.error('choose a fresh report path')
    def run(work):
        binary = args.node.resolve(strict=True)
        if not args.recover:
            return observe(binary, work)
        results = []
        for heavier in ('right', 'left'):
            case = work / heavier
            case.mkdir(mode=0o700)
            results.append(observe(binary, case, heavier, args.ratification))
        return results
    if args.work_dir:
        args.work_dir.mkdir(mode=0o700, parents=True)
        result = run(args.work_dir)
    else:
        with tempfile.TemporaryDirectory(prefix='silt-before-first-election-') as work:
            result = run(Path(work))
    with args.report.open('x') as output:
        json.dump(result, output, indent=2)
        output.write('\n')
    if not args.recover:
        print(f"Converged to PoS: {result['convergedToPos']}. Observed {result['secondsObservedAfterReconnect']} seconds.")
