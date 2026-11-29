"""Check that an opted-in v5 miner waits for late stake before sealing the election."""
import argparse
import hashlib
import json
import tempfile
import time
from pathlib import Path

from handoff import Node, SUBSIDY, account_entry, require, reserve_ports, wait_for


def run(binary, work):
    bond = 100_000_000
    spec = dict(pow_blocks=12, snapshot_height=10, bootstrap_height=6,
                pow_bootstrap_recovery=True, bootstrap_ratification=True, difficulty=256,
                maturity=1, seats=1, min_signers=1, min_self_bond=bond, min_signing_stake=bond)
    (work / 'spec.json').write_text(json.dumps(spec))
    n = Node('miner', reserve_ports(1)[0], [], work, binary, extra_args=('--guard-elections',))
    try:
        n.start()
        for _ in range(5):
            n.rpc('/mine-once', post=True)
        before = n.rpc('/status')
        preview = before['handoffReadiness']
        require(preview['localMiningGuardEnabled'] and preview['ifElectedNow']['validators'] == 0,
                'missing early warning before election')
        require(n.rpc('/mine-once', post=True, expect_error=True) == 400, 'unguarded manual mining')
        n.rpc('/mining/on', post=True)
        start = time.monotonic()
        while time.monotonic() - start < 1.5:
            status = n.rpc('/status')
            require(status['hash'] == before['hash'] and status['existing'] == 5 * SUBSIDY,
                    'underfunded election was mined')
            time.sleep(0.08)
        n.rpc(f'/bond/{bond}', post=True)
        wait_for('automatic mining of election after the signed bond', lambda: n.rpc('/status')['height'] >= 6)
        election = n.rpc('/block/6')
        require(election['parent'] == before['hash'] and election['committee'] == [{'account': n.account, 'stake': bond}]
                and account_entry(election['ledger'], 'bonds', n.account) == bond
                and election['existing'] == 6 * SUBSIDY, 'wrong resumed election or issuance')
        wait_for('same localnet handing off to NPoS', lambda: n.rpc('/status')['phase'] == 'pos')
        first = n.rpc('/block/13')
        require(first['powIssued'] == 12 * SUBSIDY and first['posIssued'] == SUBSIDY
                and first['existing'] == 13 * SUBSIDY, 'wrong handoff payout')
        n.stop()
        n.start()
        require(n.rpc('/block/13') == first, 'cold replay changed the handoff')
        return dict(profile=spec, binarySha256=hashlib.sha256(binary.read_bytes()).hexdigest(),
                    before=dict(height=5, hash=before['hash'], existing=before['existing'], projection=preview['ifElectedNow']),
                    resumed=dict(height=6, hash=election['hash'], parent=election['parent'], committee=election['committee']),
                    firstPos={k: first[k] for k in ('height', 'hash', 'powIssued', 'posIssued', 'existing')}, replayed=True)
    finally:
        n.stop()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', required=True, type=Path)
    parser.add_argument('--report', required=True, type=Path, help='fresh receipt path')
    args = parser.parse_args()
    if args.report.exists():
        parser.error('choose a fresh report path')
    with tempfile.TemporaryDirectory(prefix='silt-election-guard-') as work:
        result = run(args.node.resolve(strict=True), Path(work))
    with args.report.open('x') as out:
        json.dump(result, out, indent=2)
        out.write('\n')
    print('Automatic mining held at 5, accepted a late bond at 6, and replayed one staking reward at 13.')
