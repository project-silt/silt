"""Verify the archived private 100-account join, outage and return through siltcli."""
import argparse
import json
from pathlib import Path
import subprocess


def replay(args):
    fixture = json.loads(args.reference.read_text())
    base = [str(args.cli.resolve()), "--json", "--rpc", args.rpc, "--genesis", fixture["genesis"],
            "--wallet-bin", str(args.wallet.resolve())]
    rows = []
    for i, block in enumerate(fixture["blocks"]):
        height = block["height"]
        report = json.loads(subprocess.check_output([
            *base, "verify-scp-finality", "--anchor", str(args.anchor), "--height", str(height),
            "--address", fixture["target"],
        ]))
        account = report["account"]
        eligible_next = i + 1 < len(fixture["blocks"]) and fixture["blocks"][i + 1]["targetEligible"]
        if report["block"] != block["hash"] or account["freeGrains"] != block["freeGrains"]:
            raise ValueError(f"archive hash or balance disagrees at {height}")
        if bool(account.get("grossVoteRewardGrains")) != block["priorVotePaid"]:
            raise ValueError(f"vote payment disagrees at {height}")
        if i + 1 < len(fixture["blocks"]) and account["accountEligible"] != eligible_next:
            raise ValueError(f"eligibility disagrees at {height}")
        rows.append({"height": height, "phase": block["phase"], **account})
    return rows


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("cli", "wallet", "anchor", "reference"):
        parser.add_argument("--" + name, required=True, type=Path)
    parser.add_argument("--rpc", required=True)
    print(json.dumps(replay(parser.parse_args()), indent=2))
