"""Split live localnet peer links after block 31; verify checkpoint recovery and issuance."""
import argparse
import asyncio
from collections import Counter
import hashlib
import json
from pathlib import Path
import tempfile
from threading import Thread

from handoff import (BONDS, GATE, NOMINATION, SPEC, SUBSIDY, account_entry, fund_candidates,
                     mine_and_sync, native_holdings, open_localnet, require, verify_history, wait_for)


class Partition:
    """Each cross-island peer address is a TCP relay. Local links always stay up."""
    def __init__(self, islands):
        self.islands = islands
        self.loop = asyncio.new_event_loop()
        self.thread = Thread(target=self.loop.run_forever, daemon=True)
        self.servers = []
        self.active = set()
        self.forwarded = {}
        self.blocked = False
        self.rejected = 0

    def run(self, coroutine):
        return asyncio.run_coroutine_threadsafe(coroutine, self.loop).result(timeout=15)

    async def relay(self, reader, writer, port):
        task = asyncio.current_task()
        self.active.add(task)
        writers = [writer]
        pipes = []

        async def copy(source, destination):
            while data := await source.read(65536):
                destination.write(data)
                await destination.drain()

        try:
            if self.blocked:
                self.rejected += 1
                return
            remote, upstream = await asyncio.open_connection('127.0.0.1', port)
            writers.append(upstream)
            pipes = [asyncio.create_task(copy(reader, upstream)), asyncio.create_task(copy(remote, writer))]
            await asyncio.wait(pipes, return_when=asyncio.FIRST_COMPLETED)
        except OSError:
            pass
        finally:
            for pipe in pipes:
                pipe.cancel()
            for stream in writers:
                stream.close()
            await asyncio.gather(*pipes, return_exceptions=True)
            await asyncio.gather(*(stream.wait_closed() for stream in writers), return_exceptions=True)
            self.active.discard(task)

    async def setup(self):
        peers = [n for island in self.islands for n in island]
        for n in peers:
            async def handler(reader, writer, port=n.port):
                await self.relay(reader, writer, port)
            server = await asyncio.start_server(handler, '127.0.0.1', 0)
            self.servers.append(server)
            self.forwarded[n.port] = server.sockets[0].getsockname()[1]
        for island in self.islands:
            for node in island:
                node.peers = [n.port if n in island else self.forwarded[n.port] for n in peers if n != node]

    def __enter__(self):
        self.thread.start()
        self.run(self.setup())
        return self

    async def switch(self, blocked):
        self.blocked = blocked
        if blocked:
            connections = list(self.active)
            for task in connections:
                task.cancel()
            await asyncio.gather(*connections, return_exceptions=True)
        return self.rejected

    def cut(self):
        self.run(self.switch(True))

    def heal(self):
        return self.run(self.switch(False))

    def __exit__(self, *_):
        async def close():
            for server in self.servers:
                server.close()
            await asyncio.gather(*(s.wait_closed() for s in self.servers))
            await self.switch(True)
        try:
            self.run(close())
        finally:
            self.loop.call_soon_threadsafe(self.loop.stop)
            self.thread.join()
            self.loop.close()


def split_ballots(voters, terminals):
    records = {}
    for voter, terminal in zip(voters, terminals):
        record = voter.rpc('/checkpoint').get('prepared')
        if not record or record['view'] != 0 or record['checkpoint'] != terminal['hash']:
            return None
        records[voter.name] = record
    return records


def reward_by_owner(nodes):
    a, b, c, _, e, f, _ = nodes
    stakes = {a.account: BONDS[0], b.account: BONDS[1], c.account: BONDS[2],
              e.account: BONDS[4], f.account: NOMINATION}
    total = sum(stakes.values())
    result = {who: amount * SUBSIDY // total for who, amount in stakes.items()}
    by_remainder = sorted(stakes, key=lambda who: (-(stakes[who] * SUBSIDY % total), who))
    for who in by_remainder[:SUBSIDY - sum(result.values())]:
        result[who] += 1
    return result


def balances(ledger):
    return Counter({bytes(owner).hex(): value for owner, value in ledger['balances']})


def brief(block):
    return {field: block[field] for field in ('height', 'kind', 'hash', 'parent', 'stateRoot',
                                                'powIssued', 'posIssued', 'existing')}


def exercise(binary, work, majority):
    nodes = open_localnet(binary, work)
    a, b, c, d, e, f, fresh = nodes
    left = [a, c, e, f] if majority else [a, c, d]
    right = [b, d] if majority else [b, e, f]
    scenario = 'certified-shorter-branch' if majority else 'split-vote-retry'
    report = {'scenario': scenario, 'islands': [[n.name for n in side] for side in [left, right]],
              'profile': SPEC, 'accounts': {n.name: n.account for n in nodes}}
    try:
        with Partition([left, right]) as links:
            height = fund_candidates(nodes)
            for h in range(height + 1, GATE):
                mine_and_sync(b, nodes[:-1], h)
            common = b.rpc(f'/block/{GATE - 1}')
            snap = b.rpc(f'/block/{SPEC["snapshot_height"]}')
            genesis = b.rpc('/block/0')['hash']
            required = {a.account: BONDS[0], b.account: BONDS[1], c.account: BONDS[2],
                        e.account: BONDS[4] + NOMINATION}
            require({row['account']: row['stake'] for row in snap['committee']} == required, 'wrong frozen election')
            report.update({'genesis': genesis, 'commonParent': brief(common), 'snapshotHash': snap['hash'],
                           'frozenBacking': required})
            links.cut()

            # The markers are signed on their respective island; a winner may only retain its own.
            b.rpc('/bond/13', post=True)
            right_terminal = mine_and_sync(b, right, GATE)
            right_tail = [mine_and_sync(b, right, h) for h in range(GATE + 1, GATE + (9 if majority else 4))]
            a.rpc('/bond/11', post=True)
            left_terminal = mine_and_sync(a, left, GATE)
            terminals = [left_terminal, right_terminal]
            require(left_terminal['hash'] != right_terminal['hash'] and
                    all(t['parent'] == common['hash'] and t['committee'] == snap['committee'] for t in terminals),
                    'expected two PoW children of the same block with the frozen committee')
            all_mining_tails = list(right_tail)
            report['contendingBlocks'] = [brief(t) for t in terminals]
            if majority:
                wait_for('isolated majority finalizing its child',
                         lambda: all(n.rpc('/status')['phase'] == 'pos' for n in left))
                for n in left:
                    n.rpc('/pause', post=True)
                first = a.rpc(f'/block/{GATE + 1}')
                require(first['parent'] == left_terminal['hash'] and
                        set(first['signers']) == {a.account, c.account, e.account}, 'incorrect isolated certificate')
                require(right_tail[-1]['height'] > max(n.rpc('/status')['height'] for n in left),
                        'minority must have the taller tip when links are restored')
                for n in right:
                    n.rpc('/pause', post=True)
                report['isolatedDecision'] = {**brief(first), 'signers': first['signers'],
                                              'view': first['checkpointView']}
            else:
                left_tail = [mine_and_sync(a, left, h) for h in range(GATE + 1, GATE + 3)]
                all_mining_tails.extend(left_tail)
                voters = [a, c, b, e]
                forks = [left_terminal, left_terminal, right_terminal, right_terminal]
                wait_for('durable view-zero prepares for both checkpoints', lambda: split_ballots(voters, forks))
                report['isolatedPrepares'] = split_ballots(voters, forks)
                # Reopening the same data and key must retain the original prepare during the partition.
                a.stop()
                a.start()
                wait_for('restored split vote', lambda: split_ballots(voters, forks))
                require(a.rpc('/checkpoint')['prepared'] == report['isolatedPrepares']['a'], 'vote changed on restart')
                require(all(n.standard_rpc('chain_getFinalizedHead') == '0x' + genesis for n in nodes[:-1]),
                        'a partition without a quorum finalized a block')

            report['beforeHeal'] = {n.name: brief(n.rpc('/status')) for n in nodes[:-1]}
            require(all(n.rpc('/status')['posIssued'] == 0 for n in right), 'minority issued PoS before healing')
            print(f'{scenario}: different PoW blocks at 32; restoring peer links.', flush=True)
            report['blockedConnections'] = links.heal()
            require(report['blockedConnections'] > 0, 'the partition filtered no traffic')
            if majority:
                # Both islands still import peer blocks while block production is paused.
                wait_for('minority adopting the shorter certified history',
                         lambda: all(n.rpc('/status')['phase'] == 'pos' for n in right))
                report['minorityAfterImport'] = {n.name: brief(n.rpc('/status')) for n in right}
                require(all(tip['height'] < right_tail[-1]['height'] for tip in report['minorityAfterImport'].values())
                        and all(n.rpc(f'/block/{GATE + 1}')['hash'] == first['hash'] for n in right),
                        'minority did not replace its taller PoW tip with the isolated majority decision')
                for n in nodes[:-1]:
                    n.rpc('/resume', post=True)
            wait_for('six peers switching to one PoS chain after reconnect',
                     lambda: all(n.rpc('/status')['phase'] == 'pos' and n.rpc('/status')['height'] >= GATE + 3
                                 for n in nodes[:-1]), timeout=120)
            # The complete decision must be verifiable by a peer without any local ballot or preferred fork.
            fresh.start()
            wait_for('fresh peer checking the decision from genesis',
                     lambda: fresh.rpc('/status')['phase'] == 'pos' and fresh.rpc('/status')['height'] >= GATE + 5)
            for n in nodes:
                n.rpc('/pause', post=True)

            def same_tip():
                return len({n.rpc('/status')['hash'] for n in nodes}) == 1
            wait_for('all seven peers reaching the same paused tip', same_tip)
            canonical, hashes = verify_history(nodes, fresh)
            first = fresh.rpc(f'/block/{GATE + 1}')
            winner = next((s for s, term in enumerate(terminals) if term['hash'] == first['parent']), None)
            require(winner is not None and (not majority or winner == 0), 'unexpected terminal checkpoint')
            if not majority:
                require(first['checkpointView'] > 0, 'split initial votes did not require a new view')
            winning, losing = terminals[winner], terminals[1 - winner]
            require(losing['hash'] not in hashes and all(t['hash'] not in hashes for t in all_mining_tails),
                    'a losing or provisional mining block survived')
            require(first['powIssued'] == GATE * SUBSIDY and first['posIssued'] == SUBSIDY,
                    'incorrect subsidy at the first PoS height')
            lgr = first['ledger']
            marker_changes = {}
            for index, (account, marker) in enumerate([(a.account, 11), (b.account, 13)]):
                delta = int(index == winner)
                changes = {field: account_entry(lgr, field, account) - account_entry(common['ledger'], field, account)
                           for field in ('bonds', 'nonces')}
                require(changes == {'bonds': delta * marker, 'nonces': delta},
                        'fork-specific bond or nonce applied incorrectly')
                marker_changes[account] = changes
            terminal_balances = balances(winning['ledger'])
            expected = terminal_balances.copy()
            coinbase = winning['ledger']['immature']
            paid_miner = [a, b][winner].account
            require(len(coinbase) == 1 and coinbase[0][0] == GATE + 1 and
                    bytes(coinbase[0][1]).hex() == paid_miner and coinbase[0][2] == SUBSIDY,
                    'incorrect terminal mining payout')
            expected[paid_miner] += SUBSIDY
            shares = reward_by_owner(nodes)
            expected.update(shares)
            require(not lgr['immature'] and balances(lgr) == expected and native_holdings(lgr) == (GATE+1)*SUBSIDY,
                    'handoff did not pay the canonical miner and each PoS entitlement exactly once')
            # Replay the finalized journal without a peer that could repair it or supply missing data.
            fresh.stop()
            fresh.peers = []
            fresh.start()
            replay, _ = verify_history([fresh, a], fresh)
            require(replay == canonical and fresh.rpc(f'/block/{GATE + 1}') == first,
                    'offline replay changed the checkpoint, payouts or final tip')
            report.update({'canonicalTerminal': winning['hash'], 'orphanTerminal': losing['hash'],
                           'orphanTail': [brief(row) for row in all_mining_tails],
                           'firstPos': {**brief(first), 'view': first['checkpointView'], 'signers': first['signers']},
                           'payoutCheckGrains': {'maturingMiner': paid_miner, 'maturingCoinbase': SUBSIDY,
                               'expectedStakingRewards': shares,
                               'observedLiquidBalanceChanges': {who: value - terminal_balances[who]
                                                                for who, value in balances(lgr).items()},
                               'bondAndNonceChangesFrom31': marker_changes},
                           'canonicalHashes': [row['hash'] for row in canonical], 'tip': canonical[-1],
                           'offlineReplay': {'peer': fresh.name, 'tip': replay[-1], 'heightsChecked': len(replay)},
                           'finalizedByPeer': {n.name: n.standard_rpc('chain_getFinalizedHead') for n in nodes},
                           'binarySha256': hashlib.sha256(binary.read_bytes()).hexdigest()})
            require(set(report['finalizedByPeer'].values()) == {'0x' + canonical[-1]['hash']},
                    'one or more peers disagreed on finality')
            print(f'{scenario}: all seven finalized height {canonical[-1]["height"]}; first PoS block paid once '
                  f'in view {first["checkpointView"]}.', flush=True)
            return report
    finally:
        for node in nodes:
            node.stop()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', required=True, type=Path)
    parser.add_argument('--report', type=Path, help='new JSON receipt file')
    parser.add_argument('--work-dir', type=Path, help='new directory to retain logs, databases and disposable keys')
    parser.add_argument('--scenario', choices=('both','split','majority'), default='both')
    args = parser.parse_args()
    if args.report and args.report.exists():
        parser.error('choose a fresh report path')
    binary = args.node.resolve(strict=True)

    def run(work):
        results = []
        for kind in ('split', 'majority'):
            if args.scenario not in (kind, 'both'):
                continue
            folder = work / kind
            folder.mkdir(mode=0o700)
            results.append(exercise(binary, folder, kind == 'majority'))
        if args.report:
            with args.report.open('x') as output:
                json.dump(results, output, indent=2)
                output.write('\n')
    if args.work_dir:
        args.work_dir.mkdir(mode=0o700, parents=True)
        run(args.work_dir)
    else:
        with tempfile.TemporaryDirectory(prefix='silt-checkpoints-') as directory:
            run(Path(directory))


if __name__ == '__main__':
    main()
