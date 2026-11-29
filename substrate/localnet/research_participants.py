"""Verify the shared-chain holder CLI against the packaged v8 genesis with four distinct holder keys."""

import argparse
import json
import hashlib
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from urllib.request import urlopen
from handoff import require, wait_for
from operator_package import run
from service_http import run_offers

ROOT = Path(__file__).resolve().parents[2]


def exercise(
    binary, package, work, voters, observer, explicit_relay=False, with_service=False
):
    spec = package / "testnet-spec.json"
    folder = work / "holders"
    folder.mkdir()
    accounts = {}
    keys = {}
    for name in ["owner", "worker", "r1", "r2"]:
        key = folder / (name + ".key")
        account = subprocess.check_output([binary, "keygen", key], text=True).strip()
        keys[name], accounts[name] = key, account
    keys["funder"] = voters[1].home / "operator.key"

    def cli(role, *args, fail=None):
        result = subprocess.run(
            [
                sys.executable,
                str(ROOT / "substrate/clients/research.py"),
                "--node",
                str(binary),
                "--genesis",
                str(spec),
                "--port",
                str(observer.rpc),
                *(
                    ["--submit-peer", f"http://127.0.0.1:{voters[0].peer}"]
                    if explicit_relay
                    else []
                ),
                "--key",
                str(keys[role]),
                *map(str, args),
            ],
            text=True,
            capture_output=True,
            timeout=100,
        )
        if fail:
            require(
                result.returncode != 0 and fail in result.stderr,
                f"expected {fail}: {result.stderr[-500:]}",
            )
            return
        require(result.returncode == 0, f"{role} {args[0]}: {result.stderr[-1200:]}")
        return json.loads(result.stdout)

    events = {}
    events["fund"] = cli(
        "funder", "fund", "--to", accounts["owner"], "--silt-grains", 1_100_000_000
    )
    initial = cli("worker", "status")
    require(
        initial["silt_grains"] == 0
        and initial["genesis"]
        == "abb17a260c444270593766cce063abd84e5dcf7f7f61311f5a5b97101ac681fd",
        "unexpected genesis or premine",
    )
    rules, brief, artifact = [folder / n for n in ("rules", "assignment", "result")]
    rules.write_text("Both reviewers independently verify the stated arithmetic.")
    brief.write_text("Give the sum of the first four positive integers.")
    artifact.write_text("1+2+3+4=10")
    events["register"] = cli(
        "owner",
        "register",
        "--asset",
        "SCI",
        "--rules",
        rules,
        "--reviewer",
        accounts["r1"],
        "--reviewer",
        accounts["r2"],
        "--max-burn-grains",
        1_000_000_000,
    )
    deadline = initial["finalized"] + 180
    events["open"] = cli(
        "owner",
        "open",
        "--asset",
        "SCI",
        "--worker",
        accounts["worker"],
        "--brief",
        brief,
        "--deadline",
        deadline,
    )

    def ballot(role, cmd, *direction):
        request = folder / (role + ".json")
        req = cli(
            role,
            cmd,
            "--asset",
            "SCI",
            "--brief",
            brief,
            "--artifact",
            artifact,
            "--out",
            request,
            *direction,
        )
        if role == "worker":
            cli(
                role,
                "execute",
                "--request",
                request,
                "--sponsor",
                accounts["owner"],
                fail="missing fee grant",
            )
        events[role + "_grant"] = cli(
            "owner",
            "grant",
            "--request",
            request,
            "--to",
            accounts[role],
            "--valid-until",
            deadline,
        )
        events[role + "_receipt"] = cli(
            role, "execute", "--request", request, "--sponsor", accounts["owner"]
        )
        if role == "worker":
            cli(
                role,
                "execute",
                "--request",
                request,
                "--sponsor",
                accounts["owner"],
                fail="stale participant nonce",
            )
        require(
            events[role + "_receipt"]["nonce"] == req["nonce"],
            "receipt covered wrong request nonce",
        )

    ballot("worker", "prepare-submit")
    ballot("r1", "prepare-vote", "--approve")
    ballot("r2", "prepare-vote", "--approve")
    result = cli("worker", "status", "--asset", "SCI")
    require(
        result["subnet"]["last"]["verdict"] == "Accepted"
        and result["subnet"]["issued"] == 250_000_000
        and result["balance_grains"] == 125_000_000,
        "incorrect worker award",
    )
    for reviewer in ("r1", "r2"):
        state = cli(reviewer, "status", "--asset", "SCI")
        require(
            state["balance_grains"] == 62_500_000 and state["silt_grains"] == 0,
            "incorrect reviewer award",
        )
    require(
        not result["book"]["bids"] and not result["book"]["asks"],
        "research required a bidder",
    )
    events["bid"] = cli(
        "owner",
        "bid",
        "--asset",
        "SCI",
        "--quantity-grains",
        500_000,
        "--silt-grains-per-lot",
        2000,
    )
    events["spend"] = cli(
        "worker",
        "spend",
        "--asset",
        "SCI",
        "--to",
        accounts["owner"],
        "--token-grains",
        1,
        "--min-price",
        2000,
        "--max-fee-token-grains",
        500000,
        "--max-change-grains",
        0,
        "--valid-until",
        deadline,
    )
    after = cli("worker", "status", "--asset", "SCI")
    require(
        after["silt_grains"] == 0 and after["balance_grains"] == 124_499_999,
        "wrong zero-SILT settlement",
    )
    receipt = events["spend"]
    service = None
    if with_service:
        folders = {"provider": work / "http-provider", "buyer": work / "http-buyer"}
        for directory in folders.values():
            directory.mkdir()
        keys["provider"] = folders["provider"] / "provider.key"
        accounts["provider"] = subprocess.check_output(
            [binary, "keygen", keys["provider"]], text=True
        ).strip()
        require(
            len(set(accounts.values())) == 5,
            "provider must control an independent wallet",
        )
        funding = cli(
            "funder", "fund", "--to", accounts["provider"], "--silt-grains", 50_000_000
        )
        provider_before = cli("provider", "status", "--asset", "SCI")
        require(
            provider_before["balance_grains"] == 0
            and provider_before["silt_grains"] == 50_000_000,
            "incorrect initial service funding",
        )
        observer_url = f"http://127.0.0.1:{observer.rpc}"

        def read(path):
            with urlopen(observer_url + path, timeout=10) as response:
                return json.load(response)

        service_events, download = run_offers(
            binary,
            spec,
            folders,
            {
                "provider": (keys["provider"], observer.rpc),
                "buyer": (keys["worker"], observer.rpc),
            },
            "SCI",
            lambda: read("/chain")["finalized"],
            lambda: read("/economy"),
            artifact.read_bytes(),
        )
        receipt = service_events["refund"]
        worker_after = cli("worker", "status", "--asset", "SCI")
        provider_after = cli("provider", "status", "--asset", "SCI")
        require(
            worker_after["silt_grains"] == 0
            and worker_after["balance_grains"] == after["balance_grains"] - 1,
            "refund or successful SCI invoice mis-settled the worker",
        )
        require(
            provider_after["balance_grains"] == 1,
            "independent provider did not receive exactly one SCI grain",
        )
        require(
            download["sha384"] == hashlib.sha384(artifact.read_bytes()).hexdigest(),
            "HTTP response differed from the reviewed research artifact",
        )
        final_state = read(f"/economy/{receipt['height']}")
        net = next(s for s in final_state["subnets"] if bytes(s["id"]) == b"SCI")
        require(
            net["service_escrow"] == 0
            and not final_state["purchases"]
            and not final_state["offers"]
            and net["subnet"]["issued"] == 250_000_000,
            "service claims or transfers changed supply or left escrow",
        )
        service = {
            "provider_funding": funding,
            "provider_wallet": accounts["provider"],
            "buyer_wallet": accounts["worker"],
            "asset": "SCI",
            "research_spend_height": events["spend"]["height"],
            "download": download,
            "altered_file_rejected": True,
            "offline_provider_refund": True,
            "provider_earned_grains": 1,
            "buyer_silt_before": after["silt_grains"],
            "buyer_silt_after": worker_after["silt_grains"],
            "buyer_sci_before": after["balance_grains"],
            "buyer_sci_after": worker_after["balance_grains"],
            "actions": service_events,
        }
        after = worker_after
    hashes = []
    for node in voters + [observer]:
        wait_for(
            "all peers passing holder receipt height",
            lambda: node.invoke("status")["finalized"] >= receipt["height"],
        )
        path = folder / (node.home.name + "-final.json")
        node.invoke("evidence", "--height", receipt["height"], "--out", path)
        hashes.append(
            next(
                b["hash"]
                for b in json.loads(path.read_bytes())["blocks"]
                if b["height"] == receipt["height"]
            )
        )
    require(
        set(hashes) == {receipt["hash"]}, "independent holders saw different settlement"
    )
    return {
        "scope": "one-host four validators, one observer, separate owner/worker/reviewer holder processes and keys",
        **({"same_chain_service": service} if service else {}),
        "genesis": initial["genesis"],
        "submission": "explicit validator peer"
        if explicit_relay
        else "outbound-only observer",
        "spec_sha256": hashlib.sha256(spec.read_bytes()).hexdigest(),
        "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
        "holders": accounts,
        "actions": events,
        "settlement_height": receipt["height"],
        "final_hash": hashes[0],
        "agreeing_peers": len(hashes),
        "worker_silt_grains": 0,
        "registration_burn_silt_grains": result["subnet"]["registration_burn"],
        "issued_research_grains": result["subnet"]["issued"],
        "resting_orders_at_reward": len(result["book"]["bids"])
        + len(result["book"]["asks"]),
        "reviewer_grains_each": 62500000,
        "worker_reward_grains": 125000000,
        "worker_final_grains": after["balance_grains"],
        "unfunded_grant_rejected": True,
        "spent_nonce_rejected": True,
    }


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--node", required=True, type=Path)
    p.add_argument(
        "--package",
        type=Path,
        default=ROOT
        if (ROOT / "silt_operator.py").is_file()
        else ROOT / "packages/silt-testnet",
    )
    p.add_argument("--report", required=True, type=Path)
    p.add_argument(
        "--with-service",
        action="store_true",
        help="continue from the earned SCI balance to HTTP purchase, authenticated delivery, and refund",
    )
    p.add_argument(
        "--explicit-relay",
        action="store_true",
        help="also support the older pull-only pool using an explicit validator endpoint",
    )
    a = p.parse_args()
    if a.with_service and a.explicit_relay:
        p.error("the integrated service run exercises submission through the observer")
    if a.report.exists():
        p.error("choose a fresh report path")
    with tempfile.TemporaryDirectory(prefix="silt-research-participants-") as directory:
        work = Path(directory)
        binary = work / "silt-node"
        shutil.copy2(a.node.resolve(), binary)
        package = a.package.resolve()
        report = run(
            package,
            binary,
            work,
            lambda voters, observer: exercise(
                binary,
                package,
                work,
                voters,
                observer,
                a.explicit_relay,
                a.with_service,
            ),
        )
    with a.report.open("x") as out:
        json.dump(report, out, indent=2)
        out.write("\n")
    print(
        "Verified shared v8 holder workflow at finalized height",
        report["settlement_height"],
    )
