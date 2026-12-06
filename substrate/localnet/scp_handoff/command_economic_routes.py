"""Check epoch, admission and commission spellings against an active private subnet."""

import time


def exercise(cli, tx, query, rpc, rows, record, base, n, address, owner, hot):
    def head():
        return rpc("chain_getFinalizedHead")

    def height():
        return int(rpc("chain_getHeader", head())["number"], 16)

    def epoch(b):
        return query({"SubnetEpoch": base}, b)

    def roster(b):
        return query({"Neurons": base}, b)

    def snap(label, who, words, read):
        return tx(
            label,
            who,
            words,
            lambda h, b: dict(before=read(rpc("chain_getHeader", b)["parentHash"]), after=read(b)),
        )

    holder = list(bytes.fromhex(owner["account"]))
    work_key = list(bytes.fromhex(hot["account"]))
    deadline = time.monotonic() + 120
    while query({"Holding": dict(base, account=holder)}, head())["balance"] < 1_000_000:
        if time.monotonic() >= deadline:
            raise TimeoutError("owner issuance")
        time.sleep(0.4)
    tx(
        "back-validator",
        "owner",
        ["subnet", "stake", "PARITY", hot["address"], "0.001"],
        lambda h, b: query({"SubnetPosition": dict(base, holder=holder, validator=work_key)}, b),
    )
    for group in ("subnet", "subnets"):
        words = [group, "burn", "PARITY", "--until-block", str(height() + 6)]
        outcome = cli("owner/default", *words)
        assert outcome["reason"] == "until_block" and outcome["height"] >= int(words[-1])
        rows[group + "-burn"] = dict(command=words, kind="operation", state=outcome)
        for i, receipt in enumerate(outcome["transactions"]):
            assert rpc("chain_getBlockHash", receipt["height"]) == receipt["block"]
            rows[f"{group}-burn-inclusion-{i}"] = dict(
                command=words, height=receipt["height"], hash=receipt["block"], txId=receipt["tx_id"]
            )
        record()

    for who, verb in (("registered", "register"), ("claimed", "claim-uid")):
        wallet = cli(who, "wallet", "create", "--unencrypted")
        work = cli(who + "/default", "wallet", "show")
        key = list(bytes.fromhex(wallet["account"]))
        tx(
            "fund-" + who,
            "funder",
            ["wallet", "transfer", "--dest", wallet["address"], "--amount", "0.2"],
            lambda h, b: query({"Account": {"account": key}}, b)["free"],
        )
        words = ["subnets", verb, "--netuid", str(n)]
        change = snap(verb, who, words, roster)
        assert len(change["after"]) == len(change["before"]) + 1
        if verb == "register":
            neuron = next(
                v for v in change["after"] if v["hotkey"] == list(bytes.fromhex(work["account"]))
            )
            stable = address(neuron["account"])
            retired = snap("retirement", who, ["subnets", "retire-hotkey", "PARITY", stable], roster)
            assert len(retired["after"]) + 1 == len(retired["before"])
    for group, pct in (("subnet", "2"), ("subnets", "1")):
        words = [group, "commission", "PARITY", pct]

        def terms(b):
            return query({"SubnetValidators": dict(base, after=None, limit=16)}, b)

        changes = snap(group + "-commission", "claimed", words, terms)
        assert any(
            k == key and v["take"] == int(pct) * 65535 // 100 for k, v in changes["after"]["entries"]
        )
    # A longer epoch allows both observers to read the pending change before it takes effect.
    tx(
        "longer-epoch",
        "owner",
        ["subnet", "mode", "PARITY", "--mode", "Yuma", "--tempo", "60"],
        lambda h, b: epoch(b)["config"],
    )
    deadline = time.monotonic() + 180
    while epoch(head())["config"]["tempo"] != 60:
        if time.monotonic() > deadline:
            raise TimeoutError("long epoch activation")
        time.sleep(0.5)
    for group in ("subnet", "subnets"):
        words = [group, "settle", "PARITY"]
        try:
            result = cli("owner", *words, "--yes")
        except RuntimeError as e:
            assert "epoch is not due" in str(e), str(e)
            rows[group + "-settle"] = dict(
                command=words, kind="refusal", reason=str(e), observedAt=head()
            )
        else:
            assert result["receipt"]["error"] is None
            rows[group + "-settle"] = dict(
                command=words, height=result["height"], hash=result["block"], txId=result["tx_id"]
            )
        record()
        tx(
            group + "-schedule",
            "owner",
            [group, "mode", "PARITY", "--mode", "Yuma", "--tempo", "51"],
            lambda h, b: epoch(b)["pending"],
        )
        changed = snap(
            group + "-cancel", "owner", [group, "cancel-mode", "PARITY"], lambda b: epoch(b)["pending"]
        )
        assert changed["before"] is not None and changed["after"] is None
