"""Authenticate one subnet task and reveal a salted grade on a disposable v32 node."""

import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from sdk_graded_work import practice_node, ROOT
from personal_rehearsal import wait_for
from sdk_wallet import require
from silt_work import WorkChannel


def exercise(chain, home, private_link=False):
    def cli(name, *args):
        words = [
            sys.executable,
            str(ROOT / "substrate/clients/siltcli"),
            "--json",
            "--rpc",
            chain.endpoint,
            "--wallet-bin",
            str(chain.wallet),
            "--genesis",
            chain.genesis,
            "--home",
            str(home / name),
            "--account",
            name,
            *args,
        ]
        return json.loads(subprocess.check_output(words, text=True, timeout=120))

    version = chain.call("state_getRuntimeVersion", chain.head()[1])
    require(
        version["specName"] == "silt-pq" and version["specVersion"] == 32, "expected disposable silt-pq v32"
    )
    genesis_key = home / "wallets/accounts/operator/wallet.key"
    roles, keys = {}, {}
    for name, fund in (("grader", 1_500_000_000), ("miner", 30_000_000)):
        roles[name] = cli(name, "wallet", "create", "--unencrypted")["account"]
        keys[name] = home / name / "accounts" / name / "wallet.key"
        chain.send(genesis_key, {"Transfer": {"to": list(bytes.fromhex(roles[name])), "amount": fund}})
    asset = list(b"WORK")
    cli(
        "grader",
        "subnet",
        "create",
        "WORK",
        "--tempo",
        "8",
        "--permits",
        "2",
        "--lot-grains",
        "1",
        "--max-burn",
        "1",
    )
    for key in keys.values():
        chain.send(key, {"Paid": {"fee": "Native", "call": {"Epoch": {"Enroll": {"asset": asset}}}}})
    cli("grader", "subnet", "schedule-commit-reveal", "WORK", "--period", "1")
    validator = list(bytes.fromhex(roles["grader"]))

    def commits(at=None):
        return chain.query({"WeightCommitments": {"asset": asset, "validator": validator}}, at)

    wait_for(commits, lambda data: data["policy"]["period"] == 1, "manual reveal policy")
    height, anchor = chain.head()
    netuid = chain.query({"Netuid": {"asset": asset}}, anchor)
    roster = chain.query({"Neurons": {"asset": asset}}, anchor)
    mine = next(n for n in roster if bytes(n["hotkey"]).hex() == roles["miner"])
    grade = next(n for n in roster if bytes(n["hotkey"]).hex() == roles["grader"])
    epoch = chain.query({"SubnetEpoch": {"asset": asset}}, anchor)
    require(epoch["members"][grade["uid"]]["permitted"], "grader did not hold an active permit")

    def channel(db):
        return WorkChannel(
            home / db,
            chain.genesis,
            netuid,
            bytes(grade["hotkey"]).hex(),
            bytes(mine["hotkey"]).hex(),
            chain.wallet,
        )

    requester, worker = channel("grader.sqlite"), channel("miner.sqlite")
    task, result = b"add 2 and 3", b"5"
    packet = requester.issue(keys["grader"], task)
    link_receipt = None
    if private_link:
        from subnet_work_link import exchange

        response, result, link_receipt = exchange(home, chain.genesis, netuid, roles, keys, packet, task)
    else:
        worker.accept_job(packet, task)
        response = worker.answer(keys["miner"], packet, task, result)
    require(
        requester.accept_answer(response, result) == roles["miner"] and int(result) == 2 + 3,
        "wrong worker or answer",
    )
    try:
        channel("grader.sqlite").accept_answer(response, result)
    except ValueError as err:
        require("no outstanding request" in str(err), "unexpected replay error")
    else:
        raise ValueError("replayed answer was accepted")
    source, private = home / "scores.json", home / "manual.json"
    source.write_text(json.dumps({"version_key": 0, "uids": [mine["uid"]], "weights": [65535]}))
    cli("grader", "subnet", "prepare-reveal", "--scores-file", str(source), "--output", str(private))
    committed = cli("grader", "subnet", "commit-weights", "WORK", "--reveal-file", str(private))
    row = commits(committed["block"])["commits"][0]
    require(
        set(row) == {"hash", "epoch", "height"} and row["height"] == committed["height"],
        "unexpected public commitment",
    )
    wait_for(commits, lambda page: page["policy"]["epoch"] == row["epoch"] + 1, "reveal epoch")
    revealed = cli("grader", "subnet", "reveal-weights", "WORK", "--reveal-file", str(private))
    require(not commits(revealed["block"])["commits"], "reveal did not consume the commitment")
    graph = chain.query({"SubnetEpoch": {"asset": asset}}, revealed["block"])
    grades = graph["members"][grade["uid"]]["weights"]
    require(len(grades) == 1 and grades[0][0] == mine["uid"] and grades[0][1] > 0, "revealed grade differs")
    return {
        "runtime": version["specName"],
        "version": version["specVersion"],
        "genesis": chain.genesis,
        "netuid": netuid,
        "finalizedRoster": {
            "height": height,
            "hash": anchor,
            "minerUid": mine["uid"],
            "graderUid": grade["uid"],
            "graderPermitted": True,
        },
        "work": {
            "task": task.decode(),
            "answer": result.decode(),
            "requestAndResponseVerified": True,
            "replayRejectedAfterVerifierReopen": True,
            **({"transport": link_receipt} if private_link else {}),
        },
        "commit": {"height": committed["height"], "block": committed["block"], "publicFields": sorted(row)},
        "reveal": {
            "height": revealed["height"],
            "block": revealed["block"],
            "weights": grades,
            "remainingCommitments": 0,
        },
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="silt-sdk:quantum-tools-v32")
    parser.add_argument("--wallet", type=Path, required=True, help="native silt-wallet build with work-sign")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument(
        "--private-link",
        action="store_true",
        help="send the signed work over the authenticated worker transport",
    )
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-private-work-") as directory:
        home = Path(directory).resolve() / "chain"
        with practice_node(home, args.image, args.wallet.resolve()) as (chain, _, _):
            receipt = exercise(chain, home, args.private_link)
    args.output.write_text(json.dumps(receipt, indent=2) + "\n")
