"""Check grading, public weights, manual reveal and a genuine Quicknet relay through siltcli."""
import json
import time
from urllib.error import HTTPError, URLError

from common import run_scenario
from personal_rehearsal import wait_for
from silt_timed_grades import QUICKNET_GENESIS, QUICKNET_PERIOD, pulse_signature


def exercise(s):
    """Submit grades and verify finalized rows, policy transitions, fees and public beacon decryption."""
    symbol = "GRADES"
    asset = list(symbol.encode())
    grader = s.operator["address"]
    actor = list(bytes.fromhex(s.operator["account"]))

    def subnet(*words, role="operator"):
        return s.cli(role, "subnet", *words)

    def query(kind, block=None, **fields):
        return s.chain.query({kind: dict(asset=asset, **fields)}, block)

    def row(receipt):
        return query("SubnetEpoch", receipt["block"])["members"][0]["weights"]

    def commitments():
        return query("WeightCommitments", validator=actor)

    def early_in_epoch():
        # Leave several finalized slots for the transaction and the separate corroborating read.
        def read():
            height, block = s.chain.head()
            state = query("SubnetEpoch", block)
            return height - state["through"], state["config"]["tempo"]
        wait_for(read, lambda elapsed: elapsed[0] < elapsed[1] // 2, "opening of grading epoch")

    # A Docker CLI invocation includes a fresh wallet container and its startup time.
    tempo = 18 if s.localnet else 12
    learner = s.cli("miner", "wallet", "create", "--unencrypted")
    relay = s.cli("relay", "wallet", "create", "--unencrypted")
    for role in ("miner", "relay"):
        s.cli("operator", "transfer", "0.05", "--to-account", role)

    create = subnet("create", symbol, "--tempo", tempo, "--permits", 1, "--mode", "Yuma",
                    "--max-burn", "1", "--lot-grains", 1)
    assert query("Subnet", create["block"])["subnet"]["owner"] == actor
    subnet("enroll", symbol)
    subnet("register", symbol, role="miner")
    epoch = subnet("epoch", symbol)
    assert epoch["members"][0]["account"] == actor and epoch["members"][0]["permitted"]
    assert bytes(epoch["members"][1]["account"]).hex() == learner["account"]

    early_in_epoch()
    change = subnet("mode", symbol, "--mode", "Null", "--permits", 1)
    assert query("SubnetEpoch", change["block"])["pending"] is not None
    cancel = subnet("cancel-mode", symbol)
    config = query("SubnetEpoch", cancel["block"])
    assert config["pending"] is None and config["config"]["mode"] == "Yuma"
    s.note("cancelledMode", {"scheduledAt": change["height"], "cancelledAt": cancel["height"]})

    weights = subnet("weights", symbol, "1=1")
    assert row(weights) == [[1, 65535]]
    alias = subnet("set-weights", symbol, "0=1,1=1")
    assert row(alias) == [[0, 65535], [1, 65535]]
    wait_for(lambda: query("Subnet")["subnet"]["issued"], lambda issued: issued > 0, "completed fair launch")
    burn = subnet("burn", symbol, "--until-block", s.chain.head()[0] + 5)
    assert burn["transactions"] and burn["reason"] == "until_block"
    assert row(burn["transactions"][0]) == [[65535, 65535]]
    s.note("burn", {"height": burn["height"], "weightBlock": burn["transactions"][0]["height"],
                    "feesPaid": burn["fees_paid"]})

    v = subnet("schedule-weights-version", symbol, "--minimum", 1)
    wait_for(lambda: query("WeightsVersion")["minimum"], lambda minimum: minimum == 1, "active software minimum")
    assert subnet("weights-version", symbol)["minimum"] == 1
    g = subnet("schedule-grade-policy", symbol, "--min-allowed-weights", 1,
               "--max-weights-limit", 65535, "--weights-rate-limit", 0)
    limits = {"min_allowed_weights": 1, "max_weights_limit": 65535, "weights_rate_limit": 0}
    wait_for(lambda: query("GradePolicy")["active"], lambda active: active == limits, "active grading policy")
    assert subnet("grade-policy", symbol)["active"] == limits
    assert "Blocks between submissions" in s.text("operator", "subnet", "grade-policy", symbol)
    s.note("policies", {"versionScheduledAt": v["height"], "gradingScheduledAt": g["height"], "minimumVersion": 1,
                        "activeLimits": limits})

    scores = s.directory / "scores.json"
    scores.write_text(json.dumps({"uids": [1], "weights": [20], "version_key": 1}))
    reveal_file = s.directory / "private-reveal.json"
    prep = subnet("prepare-reveal", "--scores-file", scores, "--output", reveal_file)
    assert prep["file"] == str(reveal_file) and reveal_file.stat().st_mode & 0o077 == 0
    second = s.directory / "new-private-reveal.json"
    prepared = s.text("operator", "subnet", "prepare-reveal", "--scores-file", scores, "--output", second)
    assert prepared.strip() == "Private reveal saved at " + str(second) and second.stat().st_mode & 0o077 == 0
    subnet("schedule-commit-reveal", symbol, "--period", 1)
    wait_for(commitments, lambda p: p["policy"]["period"] == 1, "active reveal period")
    early_in_epoch()
    commit = subnet("commit-weights", symbol, "--reveal-file", reveal_file)
    queued = subnet("weight-commitments", symbol, "--validator", grader)
    assert len(queued["commits"]) == 1 and queued["commits"][0]["height"] == commit["height"]
    assert "Queued commitments: 1" in s.text("operator", "subnet", "weight-commitments", symbol, "--validator", grader)
    expected_epoch = queued["commits"][0]["epoch"] + 1
    wait_for(commitments, lambda p: p["policy"]["epoch"] == expected_epoch, "manual reveal window")
    reveal = subnet("reveal-weights", symbol, "--reveal-file", reveal_file)
    assert row(reveal) == [[1, 65535]] and not commitments()["commits"]
    s.note("manualReveal", {"committed": commit["height"], "revealed": reveal["height"], "epoch": expected_epoch,
                            "normalizedWeights": row(reveal), "commitQueueEmpty": True})

    early_in_epoch()
    scores.write_text(json.dumps({"uids": [0, 1], "weights": [10, 10], "version_key": 1}))
    payer = {"account": list(bytes.fromhex(relay["account"]))}
    if s.report["spec"] >= 32:
        try:
            subnet("timed-weights", symbol, "--scores-file", scores)
        except RuntimeError as error:
            if "Quicknet timelocks are disabled" not in str(error):
                raise
        else:
            raise AssertionError("PQ-network client accepted a new Quicknet commitment")
        assert not commitments()["commits"]
        s.note("newQuicknetRejected", True)
    else:
        encrypted = subnet("timed-weights", symbol, "--scores-file", scores)
        envelope = subnet("timed-grade", symbol, "--operator", grader)
        assert envelope["ciphertext"] and envelope["commit_hash"] == commitments()["commits"][0]["hash"]
        assert str(envelope["round"]) in s.text("operator", "subnet", "timed-grade", symbol, "--operator", grader)
        # The default relay downloads this real public pulse. Wait for publication so a
        # slow beacon is distinguishable from a broken relay or an expired on-chain window.
        number = envelope["round"]
        def published():
            if time.time() < QUICKNET_GENESIS + (number - 1) * QUICKNET_PERIOD + 1:
                return None
            try:
                return pulse_signature(number)
            except HTTPError as err:
                if err.code not in (404, 425, 429) and not 500 <= err.code < 600:
                    raise
            except (TimeoutError, URLError):
                pass
            return None
        signature = wait_for(published, bool, f"Quicknet pulse {number}")
        wait_for(commitments, lambda p: p["policy"]["epoch"] == envelope["reveal_epoch"], "timed reveal window")
        before = s.chain.query({"Account": payer})
        pulse_args = []
        if s.plural:
            pulses = s.directory / "public pulses"
            pulses.mkdir()
            (pulses / f"{number}.json").write_text(json.dumps({"round": number, "signature": signature}))
            pulse_args = ["--pulse-directory", pulses]
        relayed = subnet("relay-grades", symbol, "--operator", grader, "--once", *pulse_args, role="relay")
        tx, = relayed["relayed"]
        assert row(tx) == [[0, 65535], [1, 65535]]
        assert subnet("timed-grade", symbol, "--operator", grader) is None and not commitments()["commits"]
        after = s.chain.query({"Account": payer}, tx["block"])
        assert after["nonce"] == before["nonce"] + 1 and before["free"] - after["free"] == s.chain.query("Supply")["fee"]
        assert not subnet("relay-grades", symbol, "--operator", grader, "--once", role="relay")["relayed"]
        s.note("timedReveal", {"submitted": encrypted["height"], "round": number, "relayed": tx,
                               "payer": relay["address"], "paidFee": before["free"] - after["free"],
                               "normalizedWeights": row(tx), "repeatedScanEmpty": True,
                               "pulseSource": "published pulse file" if pulse_args else "public Quicknet API"})

    # An independent settler should see when to return without spending a fee.
    early_in_epoch()
    before = s.chain.query({"Account": payer})
    try:
        subnet("settle", symbol, role="relay")
    except RuntimeError as err:
        if "epoch is not due until block" not in str(err):
            raise
        after = s.chain.query({"Account": payer})
        assert (before["free"], before["nonce"]) == (after["free"], after["nonce"])
        s.note("settleOnCurrentSubnet", {"result": "rejected before signing", "feePaid": 0, "nonce": after["nonce"]})
    else:
        raise AssertionError("settled an already current window")


if __name__ == "__main__":
    run_scenario("grades", exercise)
