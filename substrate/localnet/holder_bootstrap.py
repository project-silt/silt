"""Verify a non-mining holder's bond and a returning observer's saved finalized checkpoint."""
import argparse
import hashlib
import http.client
import json
import tempfile
import time
from pathlib import Path

from handoff import Node, SUBSIDY, account_entry, mine_and_sync, require, reserve_ports, wait_for


def run(binary, work):
    bond = 100_000_000
    spec = dict(pow_blocks=12, snapshot_height=10, bootstrap_height=6, pow_bootstrap_recovery=True,
                bootstrap_ratification=True, difficulty=4, seats=1, min_signers=1,
                min_self_bond=bond, min_signing_stake=bond, maturity=1)
    (work / 'spec.json').write_text(json.dumps(spec))
    ports = reserve_ports(4)
    miner = Node('miner', ports[0], [ports[1]], work, binary, extra_args=('--guard-elections',))
    holder = Node('holder', ports[1], [ports[0]], work, binary)
    nodes = [miner, holder]
    try:
        for node in nodes:
            node.start()
        for height in (1, 2):
            mine_and_sync(miner, nodes, height)
        miner.rpc(f'/transfer/{bond}/{holder.account}', post=True)
        funding = mine_and_sync(miner, nodes, 3)
        miner.stop()
        holder.rpc(f'/bond/{bond}', post=True)
        pool = holder.rpc('/pool')
        require(pool['count'] == 1, 'missing holder bond')
        holder.stop()
        holder.start()
        require(holder.rpc('/pool') == pool, 'pending bond lost on restart')
        miner.start()
        wait_for('other miner learning the signed holder bond', lambda: miner.rpc('/pool') == pool)
        # One SCALE-encoded transaction follows the compact vector length.
        encoded = bytes.fromhex(miner.rpc('/pool/' + pool['hash']))
        require(encoded[0] == 4, 'unexpected pool encoding')
        connection = http.client.HTTPConnection('127.0.0.1', miner.port, timeout=5)
        try:
            connection.request('POST', '/transaction', encoded[1:])
            reply = connection.getresponse()
            require(reply.status == 200 and json.loads(reply.read()) == pool, 'duplicate submission changed pool')
        finally:
            connection.close()
        for height in range(4, 13):
            mine_and_sync(miner, nodes, height)
        wait_for('holder entering NPoS', lambda: all(n.rpc('/status')['phase'] == 'pos' for n in nodes))
        for n in nodes:
            n.rpc('/pause', post=True)
        first = miner.rpc('/block/13')
        require(first['powIssued'] == 12 * SUBSIDY and first['posIssued'] == SUBSIDY and
                first['existing'] == 13 * SUBSIDY, 'unexpected issuance at handoff')
        require(account_entry(first['ledger'], 'bonds', holder.account) == bond and
                account_entry(first['ledger'], 'nonces', holder.account) == 1 and
                account_entry(first['ledger'], 'balances', holder.account) == SUBSIDY and
                [row['account'] for row in first['committee']] == [holder.account], 'wrong elected holder or balance')
        known = Node('known', ports[2], [miner.port], work, binary, key=False,
                     extra_args=('--trusted-finalized', '13:0x' + first['hash']))
        other = Node('wrong', ports[3], [miner.port], work, binary, key=False,
                     extra_args=('--trusted-finalized', '13:' + 'ff' * 32))
        nodes.extend((known, other))
        known.start()
        other.start()
        wait_for('verified cold join', lambda: known.rpc('/status')['phase'] == 'pos' and
                 known.rpc('/block/13') == first)
        time.sleep(1)
        require(other.rpc('/status')['height'] == 0, 'observer accepted a mismatching checkpoint')
        known.stop()
        known.peers = []
        known.extra_args = ()
        known.start()
        require(known.rpc('/block/13') == first, 'offline restart lost its checkpoint')
        return dict(binarySha256=hashlib.sha256(binary.read_bytes()).hexdigest(),
                    genesis=miner.rpc('/status')['genesis'], fundingBlock=funding['hash'],
                    pendingSurvivedRestart=True, relayedToOtherMiner=True, duplicateSubmissionChangedPool=False,
                    firstValidator=holder.account, registeredStakeGrains=bond, firstPosHash=first['hash'],
                    firstPosHeight=13, existingGrains=first['existing'], newStakingGrains=first['posIssued'],
                    knownPinVerifiedAfterOfflineRestart=True, mismatchingPinObserverHeight=0)
    finally:
        for node in nodes:
            node.stop()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', required=True, type=Path)
    parser.add_argument('--report', required=True, type=Path)
    args = parser.parse_args()
    if args.report.exists():
        parser.error('choose a fresh report path')
    with tempfile.TemporaryDirectory(prefix='silt-holder-bootstrap-') as work:
        receipt = run(args.node.resolve(strict=True), Path(work))
    with args.report.open('x') as output:
        json.dump(receipt, output, indent=2)
        output.write('\n')
