"""Verify a v6 launch with two isolated, fully funded, disjoint electorates."""
import argparse
import hashlib
import http.client
import json
import tempfile
import time
from pathlib import Path

from checkpoint_partition import Partition, balances, brief
from handoff import SPEC, SUBSIDY, mine_and_sync, open_localnet, require, verify_history, wait_for


def install_manifest(node, manifest):
    connection = http.client.HTTPConnection('127.0.0.1', node.port, timeout=10)
    try:
        connection.request('POST', '/launch-manifest', body=json.dumps(manifest),
                           headers={'Authorization': 'Bearer ' + node.token})
        response = connection.getresponse()
        return response.status, json.loads(response.read())
    finally:
        connection.close()


def run(binary, work, chosen):
    bond = 150_000_000
    spec = dict(SPEC, anchored_launch=True, bootstrap_height=20, seats=2,
                min_signers=2, min_self_bond=bond, min_signing_stake=2 * bond)
    nodes = open_localnet(binary, work, spec)
    a, b, c, d, e, f, observer = nodes
    sides = [[a, c, e], [b, d, f]]
    representatives = [a, b]
    election_heights = [20, 23]
    losing = 1 - chosen
    try:
        with Partition(sides) as links:
            for n in nodes[:-1]:
                n.start()
            # Mine to every prospective validator before the groups lose contact.
            for h in range(1, 20):
                mine_and_sync([a, b, c, d][(h - 1) % 4], nodes[:-1], h)
            common = a.rpc('/block/19')['hash']
            links.cut()
            candidates = []
            isolated_tips = []
            for i, (group, miner, height) in enumerate(zip(sides, representatives, election_heights)):
                for h in range(20, height):
                    empty = mine_and_sync(miner, group, h)
                    require(not empty['committee'], 'an unfunded election froze')
                for voter in group[:2]:
                    voter.rpc(f'/bond/{bond}', post=True)
                wait_for('both signed bonds reaching the miner', lambda: miner.rpc('/pool')['count'] == 2)
                election = mine_and_sync(miner, group, height)
                require({v['account']: v['stake'] for v in election['committee']}
                        == {v.account: bond for v in group[:2]}, 'wrong independently elected committee')
                anchor = miner.rpc('/launch-anchor')['candidate']
                require(anchor == {'height': height, 'hash': election['hash']}, 'wrong first funded election')
                candidates.append(anchor)
                # Put the opposite history ahead of the chosen one in each run.
                for h in range(height + 1, (37 if i == chosen else 40) + 1):
                    mine_and_sync(miner, group, h)
                isolated_tips.append(brief(miner.rpc('/status')))
            genesis = a.rpc('/block/0')['hash']
            require(all(n.standard_rpc('chain_getFinalizedHead') == '0x' + genesis and
                        n.rpc('/status')['posIssued'] == 0 for n in nodes[:-1]),
                    'a disconnected group finalized using only its own election')

            anchor = candidates[chosen]
            wrong = candidates[losing]
            path = f'/launch-anchor/{anchor["height"]}/{anchor["hash"]}'
            offline = sides[chosen][1]
            offline.stop()
            require(a.rpc(path, post=True, authorized=False, expect_error=True) == 403,
                    'launch configuration requires operator authorization')
            lead = representatives[chosen]
            lead.rpc(path, post=True)
            manifest = lead.rpc('/launch-manifest')
            require(manifest == dict(genesis=genesis, election_height=anchor['height'], election_hash=anchor['hash']),
                    'exported configuration did not identify the independently checked election')
            for n in nodes[:-1]:
                if n is not offline:
                    require(install_manifest(n, manifest)[0] == 200, 'agreed launch manifest not installed')
            require(a.rpc(f'/launch-anchor/{wrong["height"]}/{wrong["hash"]}', post=True,
                          expect_error=True) >= 400, 'a configured launch hash could be overwritten')
            other = representatives[losing]
            other.stop()
            other.start()
            require(other.rpc('/launch-anchor')['configured'] == anchor, 'launch choice lost across restart')
            require(other.rpc('/mine-once', post=True, expect_error=True) >= 400,
                    'a miner could still extend a known conflicting history')
            blocked = links.heal()
            require(blocked > 0, 'partition relays did not isolate the islands')
            connected = [n for n in nodes[:-1] if n is not offline]
            wait_for('matching election with one of two elected keys still offline',
                     lambda: all(n.rpc('/launch-anchor')['matched'] for n in connected))
            require(all(n.standard_rpc('chain_getFinalizedHead') == '0x' + genesis and
                        n.rpc('/status')['posIssued'] == 0 for n in connected),
                    'a handoff was certified with only half the elected stake online')
            manifest_file = work / 'silt-launch.json'
            manifest_file.write_text(json.dumps(manifest) + '\n')
            offline.extra_args = ('--launch-manifest', str(manifest_file))
            offline.start()
            first = 33 + anchor['height'] - 20
            wait_for('six peers adopting the selected branch and switching to stake', lambda:
                     all(n.rpc('/status')['phase'] == 'pos' and n.rpc('/status')['height'] >= first + 2
                         for n in nodes[:-1]), timeout=90)
            for n in nodes[:-1]:
                n.rpc('/pause', post=True)
            wait_for('six stable finalized heads', lambda:
                     len({n.standard_rpc('chain_getFinalizedHead') for n in nodes[:-1]}) == 1)
            observer.start()
            observer.rpc('/pause', post=True)
            require(install_manifest(observer, dict(manifest, genesis='00' * 32))[0] == 400,
                    'observer accepted a manifest for another genesis')
            deadline = time.monotonic() + 2
            while time.monotonic() < deadline:
                require(observer.rpc('/launch-anchor')['configured'] is None and
                        observer.standard_rpc('chain_getFinalizedHead') == '0x' + genesis,
                        'unconfigured cold observer reported a finalized staking chain')
                time.sleep(.1)
            observer.stop()
            observer.extra_args = ('--launch-manifest', str(manifest_file))
            observer.start()
            observer.rpc('/pause', post=True)
            tip = a.rpc('/status')['hash']
            wait_for('cold observer verifying the same history', lambda: observer.rpc('/status')['hash'] == tip)
            history, hashes = verify_history(nodes, observer, terminal_height=first - 1)
            require(wrong['hash'] not in hashes and anchor['hash'] in hashes, 'incorrect winning election')
            pow_end = observer.rpc(f'/block/{first - 1}')
            payout = observer.rpc(f'/block/{first}')
            expected = balances(pow_end['ledger'])
            # At maturity one the terminal mining reward also becomes spendable here.
            for maturity, owner, amount in pow_end['ledger']['immature']:
                if maturity == first:
                    expected[bytes(owner).hex()] += amount
            for v in sides[chosen][:2]:
                expected[v.account] += SUBSIDY // 2
            require(expected == balances(payout['ledger']) and
                    set(payout['signers']) == {v.account for v in sides[chosen][:2]},
                    'first PoS payout or certificate differs from the elected stakes')
            observer.stop()
            observer.peers = []
            observer.extra_args = ()
            observer.start()
            require(observer.rpc('/status')['hash'] == tip and observer.rpc(f'/block/{first}') == payout,
                    'offline replay changed the handoff')
            return dict(profile=spec, commonBlock19=common, candidates=candidates,
                        isolatedTips=isolated_tips, chosen=anchor, crossConnectionsBlocked=blocked,
                        missingAtReconnect=offline.name, stakingIssuedWithoutQuorum=0,
                        electedAccounts=[[n.account for n in g[:2]] for g in sides],
                        firstPos=brief(payout), firstRewardPerValidator=SUBSIDY // 2,
                        canonicalHashes=[h['hash'] for h in history],
                        finalizedByPeer={n.name: n.standard_rpc('chain_getFinalizedHead') for n in nodes},
                        replayedOffline=True)
    finally:
        for n in nodes:
            n.stop()


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--node', type=Path, required=True)
    p.add_argument('--report', type=Path, required=True)
    args = p.parse_args()
    if args.report.exists():
        p.error('choose a new report path')
    binary = args.node.resolve(strict=True)
    cases = []
    for chosen in (0, 1):
        with tempfile.TemporaryDirectory(prefix='silt-anchored-handoff-') as directory:
            case = run(binary, Path(directory), chosen)
            cases.append(case)
            print(f'Seven peers verified the election at {case["chosen"]["height"]} and first staking block '
                  f'{case["firstPos"]["height"]}.', flush=True)
    with args.report.open('x') as out:
        json.dump(dict(binarySha256=hashlib.sha256(binary.read_bytes()).hexdigest(), cases=cases), out, indent=2)
        out.write('\n')
