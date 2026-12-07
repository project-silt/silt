"""Pay two overdue subnet windows through the public CLI while the scheduler processes other assets."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import tempfile

from common import ROOT, RESULTS, Scenario, save_report
from personal_rehearsal import wait_for
from sdk_cutoff_withdrawal import seed_genesis
from sdk_graded_work import practice_node


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fixture", required=True, type=Path,
                        help="100-roster SCALE fixture from the verified SDK v19 cutoff replay")
    parser.add_argument("--image", default="silt-runtime-payee:upgrade")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--localnet", action="store_true", help="submit the transactions through the Docker wallet")
    args = parser.parse_args()
    output = args.output or RESULTS / ("settlement-localnet.json" if args.localnet else "settlement.json")
    fixture = args.fixture.resolve()
    reference = ROOT / "substrate/localnet/verified-sdk-v19-cutoff-withdrawal.json"
    digest = sha256(fixture.read_bytes()).hexdigest()
    if digest != json.loads(reference.read_text())["fixtureSha256"]:
        parser.error("use the 100-roster fixture identified by the cutoff replay receipt")
    for key in list(os.environ):
        if key.startswith("SILT"):
            del os.environ[key]

    report = {"scenario": "settlement", "passed": False, "commands": [], "checks": {"fixtureSha256": digest}}
    try:
        with tempfile.TemporaryDirectory(prefix="silt-settlement-check-") as temp:
            directory = Path(temp).resolve()
            home = directory / "practice"
            def prepare(home, env):
                seed_genesis(home, env, fixture=fixture)
            with practice_node(home, args.image, ROOT / ".runs/siltcli/bin/silt-wallet", prepare) as (chain, ident, meta):
                s = Scenario(directory, home, chain, ident, meta, report, localnet=args.localnet)
                report.update(image=meta["image"], genesis=chain.genesis,
                              spec=chain.call("state_getRuntimeVersion", chain.head()[1])["specVersion"])
                def epoch(symbol, block=None):
                    return chain.query({"SubnetEpoch": {"asset": list(symbol.encode())}}, block)

                for group, symbol in (("subnet", "LOAD098"), ("subnets", "LOAD099")):
                    state = epoch(symbol)
                    due = state["through"] + state["config"]["tempo"]
                    wait_for(lambda: chain.head()[0], lambda h: h >= due, f"{symbol} window due")
                    assert epoch(symbol)["through"] < due, "scheduler caught up ahead of the test"
                    paid = s.cli("operator", group, "settle", symbol)
                    old = epoch(symbol, chain.call("chain_getHeader", paid["block"])["parentHash"])
                    new = epoch(symbol, paid["block"])
                    assert paid["finalized"] and new["through"] == old["through"] + old["config"]["tempo"] == due
                    assert new["last"]["through"] == due and new["last"]["issued"] > 0
                    s.note(symbol, {"paidAt": paid["height"], "previousThrough": old["through"], "through": due,
                                    "issuedGrains": new["last"]["issued"], "tx": paid["extrinsic_hash"]})
        report["passed"] = True
    finally:
        save_report(output, report)
    print("Both signed settlement commands paid an overdue window.", flush=True)


if __name__ == "__main__":
    main()
