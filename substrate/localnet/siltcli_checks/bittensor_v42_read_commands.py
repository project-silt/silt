"""Execute the installed btcli read commands on a digest-pinned loopback development chain."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
import subprocess
from pathlib import Path
import secrets
import tempfile

from bittensor.cli.query import REGISTRY, _cli_name

from bittensor_delegated_payout import Reference
from bittensor_reference import official_node

BASE = Path(__file__).resolve().parents[1] / "parity_catalog"


def exercise(ref, output, outcome_reads=False):
    created = ref.once("read-subnet", lambda: ref.command("owner", "subnet", "create"))
    born = ref.on_chain(created)
    n = ref.n = created["data"]["netuid"]
    started = ref.once("read-start", lambda: ref.net("owner", "sudo", "start"))
    ref.on_chain(started)
    cold, hot = (key.ss58_address for key in ref.keys["owner"])
    params = dict(
        coldkey_ss58=cold,
        coldkey_ss58s=cold,
        delegate_ss58=hot,
        account_ss58=cold,
        call_hash="0x" + "00" * 32,
        block=born,
        netuid=n,
        hotkey_ss58=hot,
        uid=0,
        service_hotkey_ss58=hot,
        amount_tao=1,
        amount_alpha=1,
        hotkey_ss58s=hot,
        mechid=0,
        channel=0,
        lease_id=0,
        crowdloan_id=0,
        netuids=str(n),
    )
    tree = json.loads((BASE / "silt42-cli-trees.json").read_text())["btcli"]
    # Populate identity so that the ordinary read and its aliases must return a known value.
    identity = ref.command(
        "owner",
        "sudo",
        "set-identity",
        "--netuid",
        str(n),
        "--name",
        "ParityRead",
        "--description",
        "private",
    )
    ref.on_chain(identity)
    jobs = []
    for entry in tree:
        path = entry["path"]
        if path.startswith("query "):
            name = entry["handler"].removeprefix("read:")
            args = [
                arg
                for k in REGISTRY[name].params
                if k != "lite"
                for arg in (_cli_name(k), str(params[k]))
            ]
            jobs.append((path, args))
    for path, args in {
        "subnet list": [],
        "sudo check-start": ["--netuid", str(n)],
        "sudo get-identity": [str(n)],
        "wallet balance": [],
        "wallet list": [],
        "addresses list": [],
        "stake list": [],
        "subnet metagraph": [str(n)],
        **({"subnet show": [str(n)], "wallet registrations": []} if outcome_reads else {}),
        "weights delegate show": ["--netuid", str(n), "--hotkey", hot],
    }.items():
        matches = [e for e in tree if e["path"] == path]
        if matches:
            jobs.extend(
                (e["path"], args)
                for e in tree
                if e["handler"] == matches[0]["handler"] and not e["path"].startswith(("tx ", "query "))
            )
    assert len({path for path, _ in jobs}) == len(jobs)
    if outcome_reads:
        queries = {"block-info", "block-time", "blocks-since-last-step", "blocks-since-last-update",
                   "blocks-until-next-epoch", "epoch-status", "immunity-period", "metagraph",
                   "netuids-for-hotkey", "neurons", "next-epoch-start-block", "parents", "stake",
                   "stake-for-coldkey", "stake-for-coldkeys", "staking-hotkeys", "subnet-hyperparameters",
                   "subnet-names", "timestamp", "total-alpha-staked", "weights"}
        jobs = [(path, args) for path, args in jobs if
                not path.startswith("query ") or path.split()[1].replace("_", "-") in queries]

    def run(job):
        path, args = job
        try:
            cmd = [ref.cli, *path.split(), *args, *ref.base, "--wallet", "owner", "--json"]
            env = {k: v for k, v in os.environ.items() if not k.startswith("BT_")}
            proc = subprocess.run(
                cmd, capture_output=True, text=True, stdin=subprocess.DEVNULL, env=env, timeout=60
            )
            raw_response = (proc.stdout or proc.stderr).strip()
            value = json.loads(raw_response or "null")
            ok = (
                proc.returncode == 0
                and bool(raw_response)
                and not (isinstance(value, dict) and ("error" in value or value.get("success") is False))
            )
            raw = json.dumps(value, sort_keys=True, separators=(",", ":")).encode()
            record = dict(
                argv=path.split() + args,
                success=ok,
                outputSha256=hashlib.sha256(raw).hexdigest(),
                outputType=type(value).__name__,
            )
            if outcome_reads or not ok or len(raw) < 700:
                record["result"] = value
            elif isinstance(value, (dict, list)):
                record["count"] = len(value)
            return path, record
        except (ValueError, RuntimeError, TypeError, subprocess.TimeoutExpired) as exc:
            return path, dict(argv=path.split() + args, success=False, error=str(exc)[:600])

    report = {k: ref.report[k] for k in ("spec", "genesis", "image", "runtimeCodeHash", "cli")}
    report.update(netuid=n, owner=cold, hot=hot, firstFinalized=ref.height(), commands={})
    with ThreadPoolExecutor(max_workers=4) as pool:
        for path, row in pool.map(run, jobs):
            report["commands"][path] = row
            if len(report["commands"]) % 20 == 0:
                print(len(report["commands"]), flush=True)
    for path, row in report["commands"].items():
        if not row["success"]:
            reason = row.get("result", {})
            inner = reason.get("error", reason) if isinstance(reason, dict) else {}
            assert (
                path.replace("_", "-").startswith("query quote-mint-gamma")
                and inner.get("name") == "GammaDisabled"
            ), (path, row)
    report["lastFinalized"] = ref.height()
    assert report["lastFinalized"] >= report["firstFinalized"] > 0
    for spelling in ("sudo get-identity", "sudo get_identity"):
        assert report["commands"][spelling]["result"]["subnet_name"] == "ParityRead"
    output.write_text(json.dumps(report, indent=2) + "\n")
    return report


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--btcli", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--outcome-reads", action="store_true", help="retain the full results of reads used in cross-chain comparisons")
    a = p.parse_args()
    with (
        tempfile.TemporaryDirectory() as tmp,
        official_node("bt-v42-reads-" + secrets.token_hex(4), cached=True) as port,
    ):
        exercise(Reference(port, Path(tmp), a.btcli), a.output, a.outcome_reads)
