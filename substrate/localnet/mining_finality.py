"""Partition a Silt localnet before the successor election, then heal it after block 32."""
import argparse
import hashlib
import json
from pathlib import Path
import tempfile

from checkpoint_partition import Partition, balances, brief
from handoff import (BONDS, GATE, NOMINATION, SPEC, SUBSIDY, account_entry, fund_candidates,
                     mine_and_sync, open_localnet, require, verify_history, wait_for)


PROFILE = dict(SPEC, bootstrap_height=20)
ELECTION = PROFILE['snapshot_height']
FIRST_CHECKPOINT = PROFILE['bootstrap_height'] + 2
D_BOND = 20_000_000
RIGHT_BOND = 13


def committee(block):
    return {row['account']: row['stake'] for row in block['committee']}


def proof(block, voters):
    signers = block['signers']
    require(block['checkpointView'] is not None and len(set(signers)) == len(signers)
            and set(signers) <= voters.keys(), f'invalid mining or handoff certificate at {block["height"]}')
    signed = sum(voters[s] for s in signers)
    require(len(signers) >= PROFILE['min_signers'] and signed >= PROFILE['min_signing_stake']
            and signed * 3 > sum(voters.values()) * 2, f'no quorum at {block["height"]}')
    return {'height': block['height'], 'hash': block['hash'], 'view': block['checkpointView'],
            'signers': signers, 'signedGrains': signed, 'electorateGrains': sum(voters.values())}


def finalized(node):
    return node.standard_rpc('chain_getFinalizedHead').removeprefix('0x')


def mine_range(miner, group, start, stop):
    return [mine_and_sync(miner, group, h) for h in range(start, stop + 1)]


def observe(node):
    best = node.rpc('/status')
    head = node.standard_rpc('chain_getFinalizedHead')
    header = node.standard_rpc('chain_getHeader', [head])
    return {'best': brief(best), 'finalizedHash': head[2:], 'finalizedHeight': int(header['number'], 16)}


def check_payout(nodes, before, terminal, first, winner, right_miner, right_bond=RIGHT_BOND):
    a, b, c, d, e, f, _ = nodes
    is_left = winner == d
    stakes = {a.account: BONDS[0], b.account: BONDS[1], e.account: BONDS[4], f.account: NOMINATION}
    if is_left:
        stakes[d.account] = BONDS[3] + D_BOND
    else:
        stakes[c.account] = BONDS[2]
        stakes[right_miner.account] += right_bond
    total = sum(stakes.values())
    shares = {owner: SUBSIDY * stake // total for owner, stake in stakes.items()}
    order = sorted(stakes, key=lambda owner: (-(SUBSIDY * stakes[owner] % total), owner))
    for owner in order[:SUBSIDY - sum(shares.values())]:
        shares[owner] += 1

    # The miner's existing (immature) H32 coinbase becomes liquid at H33.
    unlocks = terminal['ledger']['immature']
    require(len(unlocks) == 1 and unlocks[0][0] == GATE + 1 and
            bytes(unlocks[0][1]).hex() == winner.account and unlocks[0][2] == SUBSIDY,
            'wrong terminal mining reward')
    at32 = balances(terminal['ledger'])
    expected = at32.copy()
    expected[winner.account] += SUBSIDY
    expected.update(shares)
    liquid = balances(first['ledger'])
    require(liquid == expected and not first['ledger']['immature'], 'wrong individual first PoS payouts')
    require(first['powIssued'] == GATE * SUBSIDY and first['posIssued'] == SUBSIDY and
            first['existing'] == (GATE + 1) * SUBSIDY, 'wrong handoff accounting')
    changes = {}
    for actor, marker, kept in [(d, D_BOND, is_left), (right_miner, right_bond, not is_left and right_bond > 0)]:
        change = {field: account_entry(first['ledger'], field, actor.account)
                  - account_entry(before['ledger'], field, actor.account) for field in ('bonds', 'nonces')}
        require(change == {'bonds': marker * int(kept), 'nonces': int(kept)}, 'orphan election marker survived')
        changes[actor.account] = change
    return {'maturingCoinbaseGrains': SUBSIDY, 'terminalMiner': winner.account, 'stakingSharesGrains': shares,
            'observedLiquidDeltas': {who: val - at32[who] for who, val in liquid.items()},
            f'bondAndNonceChangesFrom{before["height"]}': changes}


def run_case(binary, work, majority):
    nodes = open_localnet(binary, work, PROFILE)
    a, b, c, d, e, f, fresh = nodes
    left = [a, b, d, e] if majority else [a, c, d]
    right = [c, f] if majority else [b, e, f]
    right_miner = right[0]
    peers = nodes[:-1]
    bootstrap = {a.account: BONDS[0], b.account: BONDS[1], c.account: BONDS[2], e.account: BONDS[4] + NOMINATION}
    left_roster = {who: stake for who, stake in bootstrap.items() if who != c.account}
    left_roster[d.account] = BONDS[3] + D_BOND
    right_roster = dict(bootstrap)
    right_roster[right_miner.account] += RIGHT_BOND
    scenario = 'quorum-on-one-side' if majority else 'neither-side-has-quorum'
    report = {'scenario': scenario, 'profile': PROFILE, 'binarySha256': hashlib.sha256(binary.read_bytes()).hexdigest(),
              'accounts': {n.name: n.account for n in peers}, 'groups': [[n.name for n in side] for side in (left, right)]}

    try:
        with Partition([left, right]) as links:
            height = fund_candidates(nodes)
            mine_range(b, peers, height + 1, FIRST_CHECKPOINT)
            initial = b.rpc(f'/block/{PROFILE["bootstrap_height"]}')
            require(committee(initial) == bootstrap, 'wrong bootstrap roster')
            block22 = b.rpc(f'/block/{FIRST_CHECKPOINT}')
            wait_for('six nodes finalizing a mined block', lambda: all(finalized(n) == block22['hash'] for n in peers))
            report['bootstrap'] = {'height': initial['height'], 'hash': initial['hash'], 'backing': bootstrap}
            report['firstMinedCertificate'] = proof(b.rpc(f'/block/{FIRST_CHECKPOINT}'), bootstrap)
            common = mine_and_sync(b, peers, ELECTION - 1)
            require(all(observe(n)['finalizedHeight'] == FIRST_CHECKPOINT for n in peers) and common['posIssued'] == 0,
                    'mining must continue after the first certified mining block')
            report['lastSharedBlock'] = brief(common)
            links.cut()

            d.rpc(f'/bond/{D_BOND}', post=True)
            right_miner.rpc(f'/bond/{RIGHT_BOND}', post=True)
            left_election = mine_and_sync(d, left, ELECTION)
            right_election = mine_and_sync(right_miner, right, ELECTION)
            require(committee(left_election) == left_roster and committee(right_election) == right_roster
                    and left_election['hash'] != right_election['hash']
                    and left_election['parent'] == right_election['parent'] == common['hash'],
                    'partition did not produce distinct successor committees on sibling blocks')
            report['elections'] = [{'block': brief(block), 'backing': committee(block)}
                                   for block in (left_election, right_election)]
            left_online = list(left)
            if majority:
                wait_for('incumbents finalizing the changed election while mining',
                         lambda: all(finalized(n) == left_election['hash'] for n in left))
                cert24 = proof(d.rpc(f'/block/{ELECTION}'), bootstrap)
                require(set(cert24['signers']) == {a.account, b.account, e.account},
                        'the new D key must not certify its own election')
                report['isolatedElectionCertificate'] = cert24
                # Only B, D and E will be available for the terminal and first PoS votes.
                # The old committee counts just B and E, so success requires D's new seat.
                a.stop()
                left_online.remove(a)

            # Mine the longer right-hand fork first so an isolated left quorum cannot
            # outgrow it before the shorter certified fork is offered after healing.
            right_blocks = mine_range(right_miner, right, ELECTION + 1, GATE + (6 if majority else 3))
            left_blocks = mine_range(d, left_online, ELECTION + 1, GATE)
            terminals = [left_blocks[-1], right_blocks[GATE - ELECTION - 1]]
            require(all(block['kind'] == 'pow' and block['posIssued'] == 0 and
                        block['powIssued'] == GATE * SUBSIDY for block in terminals)
                    and terminals[0]['hash'] != terminals[1]['hash'], 'expected two distinct fully mined block 32s')
            report['competingTerminals'] = [brief(t) for t in terminals]

            if majority:
                wait_for('isolated majority handing off',
                         lambda: all(n.rpc('/status')['phase'] == 'pos' for n in left_online))
                for n in left_online + right:
                    n.rpc('/pause', post=True)
                report['isolatedTerminalCertificate'] = proof(d.rpc(f'/block/{GATE}'), left_roster)
                isolated_pos = d.rpc(f'/block/{GATE + 1}')
                report['isolatedFirstPos'] = proof(isolated_pos, left_roster)
                required = {b.account, d.account, e.account}
                require(isolated_pos['parent'] == terminals[0]['hash']
                        and set(report['isolatedTerminalCertificate']['signers']) == required
                        and set(isolated_pos['signers']) == required, 'handoff must use the successor committee')
                a.start()
                a.rpc('/pause', post=True)
                wait_for('returning incumbent syncing on its isolated side',
                         lambda: a.rpc('/status')['phase'] == 'pos' and
                         a.rpc(f'/block/{GATE + 1}')['hash'] == isolated_pos['hash'])
                report['incumbentOutage'] = {'peer': a.name, 'stoppedAfterFinalized': ELECTION,
                                             'rejoinedBeforeReconnect': observe(a)}
            else:
                # Observe durable votes for different H24s, with neither group able to finalize one.
                votes = {}
                for n in (a, c, b, e):
                    expected_hash = left_election['hash'] if n in left else right_election['hash']
                    def voted():
                        ballot = n.rpc('/checkpoint')
                        record = ballot.get('prepared')
                        if ballot.get('voteHeight') == ELECTION and record and record.get('hash') == expected_hash:
                            votes[n.name] = record
                            return True
                        return False
                    wait_for(f'{n.name} attempting its island election', voted)
                report['isolatedVotes'] = votes

            before = {n.name: observe(n) for n in peers}
            require(all(s['best']['height'] >= GATE for s in before.values()), 'network healed before height 32')
            minority = right if majority else peers
            require(all(before[n.name]['finalizedHash'] == block22['hash'] and before[n.name]['best']['posIssued'] == 0
                        for n in minority), 'a group finalized without an incumbent quorum')
            if majority:
                require(min(before[n.name]['best']['height'] for n in right)
                        > max(before[n.name]['best']['height'] for n in left), 'expected the minority to have more work')
            isolated_proofs = {}
            for n in peers:
                row = n.rpc(f'/block/{ELECTION}')
                certified = majority and n in left
                require((row['checkpointView'] is not None) == certified and bool(row['signers']) == certified,
                        'unexpected local certification state for the competing elections')
                isolated_proofs[n.name] = {'block24': row['hash'], 'certificate':
                                           proof(row, bootstrap) if certified else None}
            report['electionProofByPeerBeforeReconnect'] = isolated_proofs
            report['beforeReconnect'] = before
            report['blockedConnections'] = links.heal()
            require(report['blockedConnections'] > 0, 'partition blocked no peer traffic')
            print(f'{scenario}: reconnected after both groups mined distinct block 32s.', flush=True)
            if majority:
                wait_for('minority adopting certified shorter chain while block production is paused',
                         lambda: all(n.rpc('/status')['phase'] == 'pos' for n in right))
                imports = {n.name: observe(n) for n in right}
                require(all(s['best']['height'] < before[name]['best']['height'] for name, s in imports.items())
                        and all(n.rpc(f'/block/{GATE + 1}')['hash'] == isolated_pos['hash'] for n in right),
                        'minority failed to adopt the shorter isolated decision')
                report['minorityAfterImport'] = imports
                for n in peers:
                    n.rpc('/resume', post=True)
            wait_for('all six peers adopting NPoS',
                     lambda: all(n.rpc('/status')['phase'] == 'pos' for n in peers), timeout=120)
            fresh.start()
            # The six producers have no dial-back address for this new observer.
            # A paused observer still imports evidence but cannot collect and
            # publish a new certificate that none of the six would discover.
            fresh.rpc('/pause', post=True)
            wait_for('fresh observer verifying the handoff', lambda: fresh.rpc('/status')['height'] >= GATE + 5
                     and fresh.rpc('/status')['phase'] == 'pos', timeout=120)
            for n in nodes:
                n.rpc('/pause', post=True)
            wait_for('all seven arriving at one certified tip',
                     lambda: len({(n.rpc('/status')['hash'], finalized(n)) for n in nodes}) == 1)
            canonical, hashes = verify_history(nodes, fresh)
            first = fresh.rpc(f'/block/{GATE + 1}')
            block24 = fresh.rpc(f'/block/{ELECTION}')
            block32 = fresh.rpc(f'/block/{GATE}')
            is_left = block24['hash'] == left_election['hash']
            winner = d if is_left else right_miner
            roster = left_roster if is_left else right_roster
            require(block24['hash'] in (left_election['hash'], right_election['hash'])
                    and committee(block24) == roster and (not majority or is_left), 'unknown winning election')
            require(committee(block32) == roster and first['parent'] == block32['hash']
                    and block32['hash'] == terminals[0 if is_left else 1]['hash'], 'unexpected mining or staking ancestry')
            rejected = ([right_election] + right_blocks if is_left else [left_election] + left_blocks)
            all_orphans = {r['hash'] for r in rejected + right_blocks[GATE - ELECTION:]}
            require(not (all_orphans & hashes), 'orphaned mining history survived')
            certificates = [proof(fresh.rpc(f'/block/{FIRST_CHECKPOINT}'), bootstrap),
                            proof(block24, bootstrap), proof(block32, roster), proof(first, roster)]
            if not majority:
                require(certificates[1]['view'] > 0, 'two incompatible first-round votes did not need a retry')
            payouts = check_payout(nodes, common, block32, first, winner, right_miner)
            tip = canonical[-1]
            require(all(finalized(n) == tip['hash'] for n in nodes), 'peers disagreed about finality')
            fresh.stop()
            fresh.peers = []
            fresh.start()
            replay, _ = verify_history([fresh, d], fresh)
            require(replay == canonical and finalized(fresh) == tip['hash'] and fresh.rpc(f'/block/{GATE + 1}') == first
                    and [proof(fresh.rpc(f'/block/{p["height"]}'), bootstrap if p['height'] <= ELECTION else roster)
                         for p in certificates] == certificates, 'offline replay changed finality or payouts')
            report.update({'winner': 'left' if is_left else 'right', 'canonicalCertificates': certificates,
                           'firstPos': brief(first), 'payouts': payouts, 'finalTip': tip, 'canonicalHashes':
                           [r['hash'] for r in canonical], 'orphanedHashes': sorted(all_orphans),
                           'finalizedByPeer': {n.name: finalized(n) for n in nodes},
                           'offlineReplay': {'observer': fresh.name, 'heightsChecked': len(replay), 'tip': tip['hash']}})
            print(f'{scenario}: seven peers finalized {tip["height"]}, H33 issued {first["posIssued"]} staking grains.',
                  flush=True)
            return report
    finally:
        for n in nodes:
            n.stop()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', type=Path, required=True)
    parser.add_argument('--report', type=Path, help='new JSON receipt path')
    parser.add_argument('--work-dir', type=Path, help='new directory for logs, databases and disposable keys')
    parser.add_argument('--scenario', choices=('both', 'balanced', 'majority'), default='both')
    args = parser.parse_args()
    binary = args.node.resolve(strict=True)
    if args.report and args.report.exists():
        parser.error('choose a fresh report path')

    def run(work):
        results = []
        for choice in ('balanced', 'majority'):
            if args.scenario not in (choice, 'both'):
                continue
            folder = work / choice
            folder.mkdir(mode=0o700)
            results.append(run_case(binary, folder, choice == 'majority'))
        if args.report:
            with args.report.open('x') as output:
                json.dump(results, output, indent=2)
                output.write('\n')

    if args.work_dir:
        args.work_dir.mkdir(mode=0o700, parents=True)
        run(args.work_dir)
    else:
        with tempfile.TemporaryDirectory(prefix='silt-mining-finality-') as work:
            run(Path(work))


if __name__ == '__main__':
    main()
