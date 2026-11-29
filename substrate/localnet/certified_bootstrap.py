"""Heal a split before the first election after the shorter mining history has entered NPoS."""
import argparse
import hashlib
import json
import tempfile
import time
from pathlib import Path
from urllib.request import urlopen

from checkpoint_partition import Partition, brief
from handoff import BONDS, GATE, NOMINATION, SPEC, SUBSIDY, fund_candidates, open_localnet, require, verify_history, wait_for
from mining_finality import D_BOND, RIGHT_BOND, check_payout, committee, finalized, mine_range, observe, proof

PROFILE = dict(SPEC, bootstrap_height=20, pow_bootstrap_recovery=True, bootstrap_ratification=True)


def run(binary, work, certified_side, legacy=False):
    spec = dict(PROFILE)
    if legacy:
        del spec['bootstrap_ratification']
    nodes = open_localnet(binary, work, spec)
    a, b, c, d, e, f, observer = nodes
    peers = nodes[:-1]
    if certified_side == 'left':
        target, source = [a, d, e], [b, c, f]
        target_miner, source_miner = d, b
    else:
        target, source = [b, c, e], [a, d, f]
        target_miner, source_miner = b, d
    # The two source-side candidates and E are the only eligible keys we keep
    # available at recovery. The certified side, by itself, lacks a source quorum.
    offline_target, source_voters = target[0], source[:2]
    expected_rosters = {
        'left': {a.account: BONDS[0], b.account: BONDS[1], d.account: BONDS[3] + D_BOND, e.account: BONDS[4] + NOMINATION},
        'right': {a.account: BONDS[0], b.account: BONDS[1] + RIGHT_BOND, c.account: BONDS[2], e.account: BONDS[4] + NOMINATION},
    }
    target_roster = expected_rosters[certified_side]
    source_roster = expected_rosters['right' if certified_side == 'left' else 'left']
    report = {'scenario': 'already-certified-' + certified_side, 'profile': spec,
              'accounts': {n.name: n.account for n in peers}, 'binarySha256': hashlib.sha256(binary.read_bytes()).hexdigest()}
    try:
        with Partition([target, source]) as links:
            h = fund_candidates(nodes)
            common = mine_range(b, peers, h + 1, 19)[-1]
            links.cut()
            d.rpc(f'/bond/{D_BOND}', post=True)
            b.rpc(f'/bond/{RIGHT_BOND}', post=True)
            source_blocks = mine_range(source_miner, source, 20, GATE + 6)
            target_blocks = mine_range(target_miner, target, 20, GATE)
            src, dst = source_blocks[0], target_blocks[0]
            require(src['hash'] != dst['hash'] and src['parent'] == dst['parent'] == common['hash']
                    and committee(src) == source_roster and committee(dst) == target_roster, 'wrong competing elections')
            wait_for('shorter PoW chain finalizes the handoff before reconnection',
                     lambda: all(n.rpc('/status')['phase'] == 'pos' for n in target))
            for n in peers:
                n.rpc('/pause', post=True)
            wait_for('certified island settles at a common head', lambda: len({finalized(n) for n in target}) == 1)
            before = {n.name: observe(n) for n in peers}
            original_pos = target_miner.rpc('/block/33')
            cert22 = proof(target_miner.rpc('/block/22'), target_roster)
            overlap = sum(source_roster.get(k, 0) for k in cert22['signers'])
            total = sum(source_roster.values())
            require(overlap * 3 > total and overlap * 3 <= 2 * total, 'target signers must lack an independent source quorum')
            require(all(before[n.name]['finalizedHeight'] >= 33 and before[n.name]['best']['height'] < 38 for n in target)
                    and all(before[n.name]['best']['height'] == 38 and before[n.name]['finalizedHeight'] == 0
                            and before[n.name]['best']['posIssued'] == 0 for n in source), 'invalid pre-heal state')
            report.update(common=brief(common), beforeReconnect=before, sourceElection=brief(src), targetElection=brief(dst),
                          sourceRoster=source_roster, targetRoster=target_roster, targetCertificate=cert22,
                          targetSignersBackingOnSource=overlap, originalFirstPos=brief(original_pos))
            if not legacy:
                for n in (offline_target, f, e):
                    n.stop()
            report['blockedConnections'] = links.heal()
            require(report['blockedConnections'] > 0, 'expected isolated peer traffic')
            for n in (source_voters[0], target_miner if target_miner != offline_target else target[1]):
                with urlopen(f'http://127.0.0.1:{links.forwarded[n.port]}/block/19', timeout=5) as result:
                    require(json.load(result)['hash'] == common['hash'], 'cross-island link failed to heal')
            # The target is reachable. Missing stake must leave the heavier chain untouched.
            start = time.monotonic()
            while time.monotonic() - start < (7 if legacy else 3):
                for n in source if legacy else source_voters:
                    require(n.rpc('/status')['hash'] == source_blocks[-1]['hash'] and
                            observe(n)['finalizedHeight'] == 0, 'adopted a weaker anchor without a source quorum')
                time.sleep(0.15)
            report['unchangedAfterHealSeconds'] = round(time.monotonic() - start, 2)
            if legacy:
                return report
            e.start()
            e.rpc('/pause', post=True)
            wait_for('the two heavier-fork validators adopt the isolated checkpoint', lambda: all(
                n.rpc('/status')['phase'] == 'pos' and n.rpc('/block/33')['hash'] == original_pos['hash']
                for n in source_voters), timeout=100)
            path = '/bootstrap-ratification/' + src['hash']
            adopter = source_voters[0]
            receipt = adopter.rpc(path)
            signers = receipt['signers']
            require(set(signers) == {n.account for n in [*source_voters, e]} and len(signers) == len(set(signers))
                    and receipt['sourceAnchor'] == src['hash'] and receipt['targetAnchor'] == dst['hash']
                    and receipt['targetHash'] == cert22['hash'] and receipt['targetHeight'] == 22, 'wrong ratification')
            source_weight = sum(source_roster[k] for k in signers)
            require(source_weight * 3 > 2 * total and source_weight >= spec['min_signing_stake']
                    and len(signers) >= spec['min_signers'], 'missing source approval')
            report['ratification'] = {k: v for k, v in receipt.items() if k != 'certificate'}
            report['ratification'].update(signedGrains=source_weight, totalGrains=total,
                         certificateSha256=hashlib.sha256(bytes.fromhex(receipt['certificate'])).hexdigest())
            # The laggard has only its stranded H38 database. The only available
            # peer has no access to other signers and must serve the persisted proof.
            for n in peers:
                n.stop()
            saved_peers = {n.name: n.peers for n in (adopter, f)}
            adopter.peers = []
            adopter.start()
            adopter.rpc('/pause', post=True)
            require(adopter.rpc(path) == receipt, 'ratification lost at restart')
            f.peers = [adopter.port]
            f.start()
            f.rpc('/pause', post=True)
            wait_for('stranded peer imports cached ratification with voters offline',
                     lambda: f.rpc('/status')['phase'] == 'pos' and f.rpc('/block/33')['hash'] == original_pos['hash'])
            require(f.rpc(path) == receipt, 'relayed ratification changed')
            report['offlineCatchup'] = {'peer': f.name, 'onlyPeer': adopter.name, 'result': observe(f)}
            adopter.stop()
            f.stop()
            for n in (adopter, f):
                n.peers = saved_peers[n.name]
            for n in peers:
                n.start()
            observer.start()
            observer.rpc('/pause', post=True)
            wait_for('seven nodes resume after handoff', lambda: min(n.rpc('/status')['height'] for n in nodes) >= 37
                     and all(n.rpc('/status')['phase'] == 'pos' for n in nodes))
            for n in peers:
                n.rpc('/pause', post=True)
            wait_for('identical finalized tips', lambda: len({finalized(n) for n in nodes}) == 1)
            history, canonical = verify_history(nodes, observer)
            first = observer.rpc('/block/33')
            require(first['hash'] == original_pos['hash'] and first['parent'] == target_blocks[-1]['hash']
                    and not canonical.intersection(v['hash'] for v in source_blocks), 'orphan history survived recovery')
            for n in peers:
                require(n.rpc('/mine-once', post=True, expect_error=True) >= 400, 'late mining accepted')
            payouts = check_payout(nodes, common, target_blocks[-1], first, target_miner, b)
            certs = [proof(observer.rpc(f'/block/{h}'), target_roster) for h in (22, 24, 32, 33)]
            observer.stop()
            observer.peers = []
            observer.start()
            replay, _ = verify_history([observer], observer)
            require(replay == history and observer.rpc('/block/33') == first and
                    history[-1]['hash'] == finalized(observer), 'offline replay diverged')
            report.update(firstPos=brief(first), payouts=payouts, certificates=certs,
                          canonicalHashes=[v['hash'] for v in history], finalTip=history[-1],
                          orphanHashes=[v['hash'] for v in source_blocks],
                          finalizedByPeer={n.name: finalized(n) for n in nodes}, replayedHeights=len(replay))
            return report
    finally:
        for n in nodes:
            n.stop()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', required=True, type=Path)
    parser.add_argument('--report', required=True, type=Path)
    parser.add_argument('--work-dir', type=Path, help='fresh directory for disposable keys and logs')
    parser.add_argument('--legacy-v4', action='store_true', help='reproduce the refusal on the original rules')
    args = parser.parse_args()
    if args.report.exists():
        parser.error('choose a fresh report path')
    def scenarios(work):
        results = []
        for side in ('left',) if args.legacy_v4 else ('left', 'right'):
            case = work / side
            case.mkdir(mode=0o700, parents=True)
            result = run(args.node.resolve(strict=True), case, side, legacy=args.legacy_v4)
            results.append(result)
            print(side, 'v4 retained the competing mining fork' if args.legacy_v4 else
                  f"seven nodes finalized {result['finalTip']['height']}, first staking reward {result['firstPos']['posIssued']} grains", flush=True)
        return results

    if args.work_dir:
        if args.work_dir.exists():
            parser.error('choose a fresh work directory')
        results = scenarios(args.work_dir)
    else:
        with tempfile.TemporaryDirectory(prefix='silt-certified-bootstrap-') as work:
            results = scenarios(Path(work))
    with args.report.open('x') as f:
        json.dump(results, f, indent=2)
        f.write('\n')
