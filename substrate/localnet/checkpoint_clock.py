"""Measure checkpoint retry behavior with explicitly offset clocks on localnet peers."""
import argparse
import hashlib
import json
import os
import tempfile
import time
from pathlib import Path
from unittest.mock import patch

from checkpoint_partition import Partition, brief
from handoff import GATE, SPEC, fund_candidates, mine_and_sync, open_localnet, require, verify_history, wait_for
from mining_finality import D_BOND, RIGHT_BOND, check_payout, committee, finalized, mine_range, proof

CLOCK_SETTING = 'SILT_LOCALNET_TEST_CLOCK_OFFSET_SECONDS'
PROFILE = dict(SPEC, bootstrap_height=20, anchored_launch=True)


def restart_with_offset(peers, offset):
    for n in peers:
        n.stop()
    with patch.dict(os.environ, {CLOCK_SETTING: str(offset)}):
        for n in peers:
            n.start()


def sample(voters):
    rows = {}
    for n in voters:
        cursor = n.rpc('/checkpoint')
        rows[n.name] = {k: cursor[k] for k in ('clockView', 'wallClockSeconds', 'retryView', 'wishedView', 'journalView',
                                      'retryMode', 'finalizedHeight')}
    return rows


def run_case(binary, directory, offset, offline_leader):
    nodes = open_localnet(binary, directory, PROFILE)
    a, b, c, d, e, f, observer = nodes
    peers = nodes[:-1]
    left, right = [a, c, d], [b, e, f]
    voters = [a, b, c, e]
    report = {'offsetSeconds': offset, 'offsetPeers': [n.name for n in left],
              'profile': PROFILE, 'binarySha256': hashlib.sha256(binary.read_bytes()).hexdigest()}
    try:
        with Partition([left, right]) as links:
            height = fund_candidates(nodes)
            mine_range(b, peers, height + 1, 20)
            anchor = b.rpc('/block/20')['hash']
            for n in peers:
                n.rpc('/launch-anchor/20/' + anchor, post=True)
            observer.extra_args = ('--launch-anchor', '20:' + anchor)
            report['agreedLaunchAnchor'] = anchor
            mine_range(b, peers, 21, 22)
            first = b.rpc('/block/22')
            wait_for('initial common mining certificate', lambda: all(finalized(n) == first['hash'] for n in peers))
            common = mine_and_sync(b, peers, 23)
            links.cut()
            d.rpc(f'/bond/{D_BOND}', post=True)
            b.rpc(f'/bond/{RIGHT_BOND}', post=True)
            target = mine_range(d, left, 24, GATE)
            rival = mine_range(b, right, 24, GATE)
            require(target[0]['hash'] != rival[0]['hash'], 'expected different mining checkpoints')
            def prepared():
                for group, block in (([a, c], target[0]), ([b, e], rival[0])):
                    for n in group:
                        ballot = n.rpc('/checkpoint')['prepared'] or {}
                        if ballot.get('view') != 0 or ballot.get('hash') != block['hash']:
                            return False
                return True
            wait_for('all four validators prepared their own island in the initial round', prepared)
            restart_with_offset(left, offset)
            wait_for('restarted voters retain their initial votes', prepared)
            clocks = sample(voters)
            def check_skew(clocks):
                require(all(v['retryMode'] == 'signedStakeWishes' for v in clocks.values()),
                        'logical checkpoint pacemaker is disabled')
                require(abs(clocks['a']['wallClockSeconds'] - clocks['b']['wallClockSeconds'] - offset) <= 1,
                        'skew is absent; use a binary with --features localnet-clock-test')
            check_skew(clocks)
            report['firstPrepared'] = {n.name: n.rpc('/checkpoint')['prepared'] for n in voters}
            report['beforeHeal'] = clocks
            first_view = 1 << 40
            offline = None
            if offline_leader:
                identities = sorted(committee(b.rpc('/block/20')))
                offline = next(n for n in voters if n.account == identities[first_view % len(identities)])
                offline.stop()
                report['offlineFirstRetryLeader'] = {'name': offline.name, 'account': offline.account}
            report['blockedConnections'] = links.heal()
            require(report['blockedConnections'] > 0, 'link filter did not isolate the peers')
            start = time.monotonic()
            if offline:
                reference = next(n for n in voters if n != offline)
                wait_for('another leader certifies block 24 while the scheduled leader is offline',
                         lambda: reference.rpc('/block/24')['checkpointView'] is not None, timeout=100)
                elected = reference.rpc('/block/24')
                require(elected['checkpointView'] > first_view and offline.account not in elected['signers'],
                        'offline first leader unexpectedly took part')
                report['secondsToCheckpointWithMissingLeader'] = round(time.monotonic() - start, 2)
                with patch.dict(os.environ, {CLOCK_SETTING: str(offset if offline in left else 0)}):
                    offline.start()
            wait_for('all six adopt staking while the clocks still disagree',
                     lambda: all(n.rpc('/status')['phase'] == 'pos' for n in peers), timeout=135)
            report['secondsToHandoff'] = round(time.monotonic() - start, 2)
            report['afterHandoff'] = sample(voters)
            check_skew(report['afterHandoff'])
            report['correctedClocksAfterReconnect'] = False
            observer.start()
            observer.rpc('/pause', post=True)
            wait_for('independent observer reaches staking', lambda: observer.rpc('/status')['phase'] == 'pos'
                     and observer.rpc('/status')['height'] >= GATE + 3)
            for n in peers:
                n.rpc('/pause', post=True)
            wait_for('all seven agree on finality', lambda: len({finalized(n) for n in nodes}) == 1)
            canonical, _ = verify_history(nodes, observer)
            source_roster = committee(observer.rpc('/block/20'))
            elected = observer.rpc('/block/24')
            election = proof(elected, source_roster)
            require(election['view'] > 0, 'checkpoint never exercised a retry')
            winner = d if elected['hash'] == target[0]['hash'] else b
            require(elected['hash'] in {target[0]['hash'], rival[0]['hash']}, 'unexpected election')
            terminal, first_pos = observer.rpc('/block/32'), observer.rpc('/block/33')
            payouts = check_payout(nodes, common, terminal, first_pos, winner, b)
            report.update(checkpoint=election, firstPos=brief(first_pos), payouts=payouts,
                          finalTip=canonical[-1], finalizedByPeer={n.name: finalized(n) for n in nodes})
            return report
    finally:
        for n in nodes:
            n.stop()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', required=True, type=Path)
    parser.add_argument('--report', required=True, type=Path)
    parser.add_argument('--work-dir', type=Path, help='fresh directory for disposable logs and databases')
    args = parser.parse_args()
    if args.report.exists() or (args.work_dir and args.work_dir.exists()):
        parser.error('choose fresh output paths')
    def run(work):
        results = []
        for offset, offline_leader in ((2, False), (12, False), (12, True)):
            directory = work / (str(offset) + ('-offline-leader' if offline_leader else ''))
            directory.mkdir(mode=0o700, parents=True)
            results.append(run_case(args.node.resolve(strict=True), directory, offset, offline_leader))
            print(f"Offset {offset}s, finalized {results[-1]['finalTip']['height']}, "
                  f"handoff after {results[-1]['secondsToHandoff']}s with offset retained.", flush=True)
        return results
    with patch.dict(os.environ, {CLOCK_SETTING: '0'}):
        if args.work_dir:
            result = run(args.work_dir)
        else:
            with tempfile.TemporaryDirectory(prefix='silt-checkpoint-clock-') as path:
                result = run(Path(path))
    with args.report.open('x') as output:
        json.dump(result, output, indent=2)
        output.write('\n')
