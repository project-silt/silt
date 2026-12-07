"""Exercise owner grading limits and an independent Quicknet relay on a fresh Docker localnet."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
from unittest.mock import patch

from sdk_graded_work import practice_node, ROOT
from personal_rehearsal import wait_for
from sdk_wallet import require
from silt_subtensor import SiltSubtensor


# Authentic public Quicknet round 1000, also used by Subtensor's drand pallet fixtures.
PULSE = {
    "round": 1000,
    "signature": "b44679b9a59af2ec876b1a6b1ad52ea9b1615fc3982b19576350f93447cb1125e342b73a8dd2bacbe47e4b6b63ed5e39",
}


def exercise(chain, meta, home):
    cli = [
        sys.executable,
        str(ROOT / "substrate/clients/siltcli"),
        "--json",
        "--rpc",
        chain.endpoint,
        "--wallet-bin",
        chain.wallet,
        "--genesis",
        chain.genesis,
    ]
    asset = list(b"GRADES")

    def command(account, *words):
        return cli + ["--home", str(home / account), "--account", account, *words]

    def run(account, *words):
        return json.loads(subprocess.check_output(command(account, *words), text=True, timeout=180))

    def send(key, name, **fields):
        return chain.send(
            key, {"Paid": {"fee": "Native", "call": {"Epoch": {name: {"asset": asset, **fields}}}}}
        )

    def q(name, at=None, **fields):
        return chain.query({name: dict(asset=asset, **fields)}, at)

    def rejects(key, name, reason, **fields):
        try:
            send(key, name, **fields)
        except ValueError as err:
            require(reason in str(err), f"unexpected rejection: {err}")
            return reason
        raise ValueError(f"expected rejection: {reason}")

    def brief(receipt):
        return {k: receipt[k] for k in ("height", "block", "extrinsic_hash")}

    wallets = {}
    operator = home / "wallets/accounts/operator/wallet.key"
    for name, amount in [("grader", 1500000000), ("relay", 30000000), ("miner", 10000000)]:
        ident = run(name, "wallet", "create", "--unencrypted")
        account = list(bytes.fromhex(ident["account"]))
        key = home / name / "accounts" / name / "wallet.key"
        wallets[name] = (account, key)
        chain.send(operator, {"Transfer": {"to": account, "amount": amount}})
    grader, grade_key = wallets["grader"]
    relayer, relay_key = wallets["relay"]
    registered = run(
        "grader",
        "subnet",
        "create",
        "GRADES",
        "--tempo",
        "8",
        "--permits",
        "1",
        "--mode",
        "Yuma",
        "--lot-grains",
        "1",
        "--max-burn",
        "1",
    )
    for _, key in wallets.values():
        send(key, "Enroll")
    limits = dict(min_allowed_weights=2, max_weights_limit=32768, weights_rate_limit=6)
    run(
        "grader",
        "subnet",
        "schedule-grade-policy",
        "GRADES",
        "--min-allowed-weights",
        "2",
        "--max-weights-limit",
        "32768",
        "--weights-rate-limit",
        "6",
    )
    wait_for(lambda: q("GradePolicy"), lambda p: p["active"] == limits, "active grade policy")
    require(
        q("GradePolicy", registered["block"])["active"]
        == {
            "min_allowed_weights": 0,
            "max_weights_limit": 65535,
            "weights_rate_limit": 0,
        },
        "grading settings at the historical registration block changed",
    )
    coverage = rejects(grade_key, "SetWeights", "fewer registered UIDs", weights=[[1, 100]])
    capped = rejects(grade_key, "SetWeights", "maximum per-UID share", weights=[[1, 1], [2, 3]])
    netuid = q("Netuid")
    client = SiltSubtensor(chain.endpoint, chain.genesis, str(chain.wallet))
    valid = client.set_weights(grade_key, netuid, [0, 1], [1, 1]).receipt
    require("SetWeights" in valid["preflight"]["action"]["Paid"]["call"]["Epoch"], "wrong public grade call")
    cooldown = rejects(grade_key, "SetWeights", "cooldown", weights=[[1, 1], [2, 1]])
    run("grader", "subnet", "schedule-commit-reveal", "GRADES", "--period", "1")
    wait_for(
        lambda: q("WeightCommitments", validator=grader),
        lambda p: p["policy"]["period"] == 1,
        "enabled reveal delay",
    )
    wait_for(lambda: chain.head()[0], lambda n: n >= valid["height"] + 6, "grade cooldown")

    from silt_timed_grades import seal

    def archived_beacon(genesis, number, hotkey, uids, weights, version, projected_round, mechanism):
        return seal(genesis, number, hotkey, uids, weights, version, PULSE["round"], mechanism)

    # Substitute the recorded beacon round only, so this test needs no outbound network.
    # The normal worker API decides how to submit, produces the salt/ciphertext, signs and submits.
    with patch("silt_timed_grades.seal", side_effect=archived_beacon) as encrypted:
        committed = client.set_weights(grade_key, netuid, [1, 2], [120, 120]).receipt
        projected_round = encrypted.call_args.args[-2]
    fields = committed["preflight"]["action"]["Paid"]["call"]["Epoch"]["CommitTimedWeights"]
    pending = q("TimedGrade", operator=grader)
    require(
        pending["commit_hash"] == fields["commit_hash"] and pending["round"] == PULSE["round"],
        "wrong envelope",
    )
    # This grader was generated inside the disposable fixture. Leave no private
    # key for the independent process to reopen anywhere on the test machine.
    grade_key.unlink()
    require(not grade_key.exists(), "disposable grader private key still exists")
    pulse_dir = home / "quicknet"
    pulse_dir.mkdir()
    relay_args = command(
        "relay",
        "subnet",
        "relay-grades",
        "GRADES",
        "--operator",
        bytes(grader).hex(),
        "--pulse-directory",
        str(pulse_dir),
        "--poll-seconds",
        "1",
    )
    start = chain.query({"Account": {"account": relayer}})
    proc = subprocess.Popen(relay_args, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        wait_for(
            lambda: q("WeightCommitments", validator=grader),
            lambda p: p["policy"]["epoch"] == pending["reveal_epoch"],
            "permitted reveal window",
        )
        time.sleep(1.3)
        require(
            q("TimedGrade", operator=grader) is not None and proc.poll() is None,
            "missing pulse or offline grade lost",
        )
        (pulse_dir / "1000.json").write_text(json.dumps(PULSE))
        wait_for(
            lambda: q("TimedGrade", operator=grader),
            lambda p: p is None,
            "independent automatic timed reveal",
        )
    finally:
        proc.terminate()
        proc.communicate(timeout=15)
    # Locate the finalized relay block and verify which account paid the fee.
    record = None
    from silt_timed_grades import open_grade

    for h in range(committed["height"] + 1, chain.head()[0] + 1):
        block = chain.call("chain_getBlockHash", h)
        after = chain.query({"Account": {"account": relayer}}, block)
        if after["nonce"] == start["nonce"] + 1:
            record = dict(
                height=h, block=block, nonce=after["nonce"], feeGrains=start["free"] - after["free"]
            )
            break
    require(record and record["feeGrains"] == chain.query("Supply")["fee"], "relayer did not pay one fee")
    require(
        q("SubnetEpoch", record["block"])["members"][0]["weights"] == [[1, 65535], [2, 65535]],
        "invalid finalized score row",
    )
    require(q("WeightCommitments", validator=grader)["commits"] == [], "revealed commitment remains queued")
    replay = open_grade(chain.genesis, netuid, pending, PULSE["signature"])
    try:
        send(relay_key, "RelayTimedWeights", operator=grader, **replay)
    except ValueError:
        pass
    else:
        raise ValueError("duplicate relay accepted")
    end = chain.query({"Account": {"account": relayer}})
    require(
        end["free"] == start["free"] - record["feeGrains"] and end["nonce"] == record["nonce"],
        "duplicate changed relay fee or nonce",
    )
    settled = wait_for(
        lambda: q("SubnetEpoch")["last"],
        lambda r: r and r["through"] > record["height"],
        "first settlement after the relay",
    )
    miner_income = {bytes(account): income for account, income, _ in settled["payouts"]}
    recipient_amounts = [miner_income.get(bytes(wallets[name][0]), 0) for name in ("relay", "miner")]
    require(
        min(recipient_amounts) > 0 and max(recipient_amounts) - min(recipient_amounts) <= 1,
        "the relayed equal scores did not pay both graded miners equally",
    )
    require(
        miner_income.get(bytes(grader), 0) == 0 and sum(miner_income.values()) == sum(recipient_amounts),
        "the settled scores paid an ungraded miner",
    )
    return dict(
        scope="Single-signer Docker localnet, separate funded relay, recorded Quicknet round",
        genesis=chain.genesis,
        image=meta["image"],
        runtime=chain.call("state_getRuntimeVersion")["specVersion"],
        registration=brief(registered),
        limits=limits,
        rejections=[coverage, capped, cooldown],
        publicGrade=brief(valid),
        commit=brief(committed),
        workerMethodForBoth="SiltSubtensor.set_weights",
        walletProjectedQuicknetRound=projected_round,
        quicknetRound=PULSE["round"],
        relay=record,
        checkedValidatorKeyOffline=True,
        disposableGraderKeyRemoved=True,
        missingPulseRetainedEnvelope=True,
        replayChangedFeeOrNonce=False,
        netuid=netuid,
        payoutThrough=settled["through"],
        minerIncomeGrains={"uid1": recipient_amounts[0], "uid2": recipient_amounts[1]},
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--image", required=True)
    p.add_argument("--wallet", required=True, type=Path)
    p.add_argument("--output", required=True, type=Path)
    args = p.parse_args()
    require(not args.output.exists(), "choose a new receipt path")
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="silt-graded-relay-") as d:
        home = Path(d).resolve() / "chain"
        with practice_node(home, args.image, args.wallet.resolve()) as (chain, _, meta):
            receipt = exercise(chain, meta, home)
            with args.output.open("x") as f:
                json.dump(receipt, f, indent=2)
                f.write("\n")
            print("Timed grade relayed once; replay protected and validator offline.", flush=True)
