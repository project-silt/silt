"""Prove that attempting to reveal an expired commitment leaves a third-party grader's SILT and nonce intact."""
import json

from common import run_scenario
from personal_rehearsal import wait_for


def exercise(s):
    symbol = "EXPIRY"
    asset = list(symbol.encode())
    grader = s.cli("grader", "wallet", "create", "--unencrypted")
    account = list(bytes.fromhex(grader["account"]))
    s.cli("operator", "transfer", "1", "--to-account", "grader")

    def subnet(*args):
        return s.cli("grader", "subnet", *args)

    def commitments():
        return s.chain.query({"WeightCommitments": {"asset": asset, "validator": account}})

    def funds():
        balance = s.chain.query({"Account": {"account": account}})
        return balance["nonce"], balance["free"]

    create = ("create", symbol, "--tempo", 5, "--permits", 1, "--mode", "Yuma", "--max-burn", "1", "--lot-grains", 1)
    before = funds()
    try:
        subnet(*create)
    except RuntimeError as error:
        if "registration burn" not in str(error) or "charged dispatch" in str(error):
            raise
    else:
        raise AssertionError("registered with only the burn funded")
    assert funds() == before
    s.cli("operator", "transfer", "0.1", "--to-account", "grader")
    created = subnet(*create)
    s.note("registration", {"underfundedFee": 0, "unchangedFree": before[1], "unchangedNonce": before[0],
                            "fundedAt": created["height"], "fundedFee": created["receipt"]["fee"]})
    subnet("enroll", symbol)
    subnet("schedule-commit-reveal", symbol, "--period", 1)
    wait_for(commitments, lambda state: state["policy"]["period"] == 1, "active reveal policy")

    scores = s.directory / "scores.json"
    reveal_file = s.directory / "reveal.json"
    scores.write_text(json.dumps({"uids": [0], "weights": [1], "version_key": 0}))
    subnet("prepare-reveal", "--scores-file", scores, "--output", reveal_file)
    signed = subnet("commit-weights", symbol, "--reveal-file", reveal_file)
    queued = commitments()
    commit, = queued["commits"]
    last_epoch = commit["epoch"] + queued["policy"]["period"]
    expired = wait_for(commitments, lambda state: state["policy"]["epoch"] > last_epoch, "expired commitment")
    assert any(entry["hash"] == commit["hash"] for entry in expired["commits"])
    before = funds()
    try:
        subnet("reveal-weights", symbol, "--reveal-file", reveal_file)
    except RuntimeError as error:
        if "expired after epoch" not in str(error) or "charged dispatch" in str(error):
            raise
    else:
        raise AssertionError("accepted an expired commitment")
    after = funds()
    assert after == before
    s.note("expiredReveal", {"commitAt": signed["height"], "allowedEpoch": last_epoch,
                             "finalizedEpoch": expired["policy"]["epoch"], "nonceBefore": before[0],
                             "nonceAfter": after[0], "freeBefore": before[1], "freeAfter": after[1], "feePaid": 0})


if __name__ == "__main__":
    run_scenario("expired-grade", exercise)
