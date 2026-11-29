"""Exercise mixed-version peer sync, cancellable mining and paged bootstrap evidence."""
import argparse
import hashlib
import json
from pathlib import Path
import tempfile
import time

from handoff import Node, SPEC, SUBSIDY, account_entry, require, reserve_ports, wait_for


def mixed_versions(work, new, old):
    spec = dict(SPEC, pow_blocks=500, snapshot_height=440, bootstrap_height=400,
                pow_bootstrap_recovery=True, bootstrap_ratification=True, difficulty=1)
    (work / 'spec.json').write_text(json.dumps(spec))
    ports = reserve_ports(4)
    origin = Node('legacy-origin', ports[0], [], work, old)
    relay = Node('relay', ports[1], [origin.port], work, new, key=False)
    old_client = Node('legacy-client', ports[2], [relay.port], work, old, key=False)
    new_client = Node('paged-client', ports[3], [], work, new)
    try:
        origin.start()
        for _ in range(286):
            origin.rpc('/mine-once', post=True)
        history = origin.rpc('/chain')['hashes']
        relay.start()
        wait_for('new relay importing an old peer', lambda: relay.rpc('/status')['height'] == 286)
        require(relay.rpc('/chain')['hashes'] == history, 'legacy fallback changed the history')
        origin.stop()
        # The modern client has a real, longer-than-one-window competing
        # suffix. A single short page would lose the work comparison.
        new_client.start()
        for _ in range(140):
            new_client.rpc('/mine-once', post=True)
        orphan = new_client.rpc('/status')['hash']
        require(new_client.rpc('/sync/hash/1') != history[1], 'expected independent mining histories')
        new_client.stop()
        new_client.peers = [relay.port]
        old_client.start()
        new_client.start()
        for client in (old_client, new_client):
            wait_for('follower catching up from new relay', lambda: client.rpc('/status')['height'] == 286)
            require(client.rpc('/chain')['hashes'] == history, 'canonical history differs')
        require(relay.rpc('/sync/tip')['hash'] == history[-1] and
                relay.rpc('/sync/hash/178') == history[178] and
                len(relay.rpc(f'/sync/blocks/250/{history[250]}/32')) == 32, 'wrong indexed page')
        total = new_client.rpc('/status')['existing']
        require(total == 286 * SUBSIDY, 'wrong supply after sync')
        return {'headersCheckedPerClient': len(history), 'tip': history[-1], 'supplyGrains': total,
                'displacedMiningHeight': 140, 'displacedMiningHash': orphan,
                'paths': ['old to new', 'new to old', 'new to new']}
    finally:
        for n in (origin, relay, old_client, new_client):
            n.stop()


def mining_pause(work, node):
    spec = dict(SPEC, difficulty=4_294_967_295)
    (work / 'spec.json').write_text(json.dumps(spec))
    miner = Node('miner', reserve_ports(1)[0], [], work, node)
    try:
        miner.start()
        miner.rpc('/mining/on', post=True)
        wait_for('miner actively searching', lambda: miner.rpc('/mining')['searching'])
        start = time.monotonic()
        before = miner.rpc('/status')['hash']
        miner.rpc('/pause', post=True)
        wait_for('nonce search cancelling', lambda: not miner.rpc('/mining')['searching'])
        elapsed = time.monotonic() - start
        require(before == miner.rpc('/status')['hash'], 'tip changed during the cancellation check')
        return {'observedActiveSearch': True, 'tipAfterCancellation': before, 'secondsToReadAndPause': round(elapsed, 3)}
    finally:
        miner.stop()


def detached_work(work, node):
    spec = dict(SPEC, bootstrap_height=20, pow_bootstrap_recovery=True, bootstrap_ratification=True,
                difficulty=1, seats=1, min_signers=1, min_signing_stake=1, min_self_bond=1)
    (work / 'spec.json').write_text(json.dumps(spec))
    src, dst = reserve_ports(2)
    producer = Node('producer', src, [], work, node)
    observer = Node('observer', dst, [src], work, node, key=False)
    recipient = '42' * 32
    try:
        producer.start()
        producer.rpc('/pause', post=True)
        # One source validator lets the drill independently control the start
        # of finality. Signed transfers produce a realistic, sizeable proof.
        for h in range(1, 425):
            if h == 2:
                producer.rpc('/bond/1', post=True)
            if h > 20:
                producer.rpc(f'/transfer/1/{recipient}', post=True)
            producer.rpc('/mine-once', post=True)
        provisional = producer.rpc('/status')
        require(provisional['height'] == 424 and provisional['powIssued'] == 424 * SUBSIDY,
                'wrong provisional mining height/supply')
        producer.rpc('/resume', post=True)
        wait_for('handoff after long provisional fork', lambda: producer.rpc('/status')['phase'] == 'pos')
        producer.rpc('/pause', post=True)
        target = producer.rpc('/status')
        wire = producer.rpc('/bootstrap-work')
        tip = producer.rpc('/sync/tip')['retainedWork']
        require(len(wire) > 4 * 1024 * 1024 and tip == [424, provisional['hash']],
                'fixture must exceed one legacy response')
        observer.start()
        observer.rpc('/pause', post=True)
        wait_for('complete detached mining evidence', lambda: observer.rpc('/sync/tip')['retainedWork'] == tip,
                 timeout=180)
        require(observer.rpc('/bootstrap-work') == wire and observer.rpc('/status')['hash'] == target['hash'],
                'paged evidence or canonical tip differs')
        producer.stop()
        observer.stop()
        observer.peers = []
        observer.start()
        first = observer.rpc('/block/33')
        require(first['existing'] == 33 * SUBSIDY and first['posIssued'] == SUBSIDY and
                account_entry(first['ledger'], 'balances', recipient) == 12 and
                observer.rpc('/bootstrap-work') == wire, 'cold verifier lost payouts or evidence')
        return {'electionHeight': 20, 'provisionalWork': tip, 'detachedBlocks': tip[0] - 20,
                'hexBytes': len(wire), 'workDigestSha256': hashlib.sha256(bytes.fromhex(wire)).hexdigest(),
                'firstStakingBlock': first['hash'], 'firstStakingSupplyGrains': first['existing'],
                'firstStakingIssuedGrains': first['posIssued'], 'survivingTransferGrains': 12,
                'coldReplay': True}
    finally:
        producer.stop()
        observer.stop()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', type=Path, required=True)
    parser.add_argument('--legacy', type=Path, required=True, help='earlier binary supporting the v5 genesis')
    parser.add_argument('--report', type=Path, required=True, help='new receipt path')
    args = parser.parse_args()
    if args.report.exists():
        parser.error('choose a new report path')
    new = args.node.resolve(strict=True)
    old = args.legacy.resolve(strict=True)
    if old.read_bytes() == new.read_bytes():
        parser.error('--legacy must identify a different binary')
    result = {k: hashlib.sha256(f.read_bytes()).hexdigest() for k, f in [('binarySha256', new), ('legacySha256', old)]}
    with tempfile.TemporaryDirectory(prefix='silt-host-verification-') as data:
        for name, task in [('mixedVersions', lambda w: mixed_versions(w, new, old)),
                           ('miningPause', lambda w: mining_pause(w, new)),
                           ('detachedWork', lambda w: detached_work(w, new))]:
            area = Path(data) / name
            area.mkdir(mode=0o700)
            result[name] = task(area)
            print(name, result[name], flush=True)
    with args.report.open('x') as output:
        json.dump(result, output, indent=2)
        output.write('\n')
