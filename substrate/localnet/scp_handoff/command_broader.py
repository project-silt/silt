"""Run literal standalone CLI paths against the private, certified RPC and disposable wallets."""

from concurrent.futures import ThreadPoolExecutor
import hashlib
import json


def exercise(cli, tx, query, rpc, rows, record, base, n, owner, hot, home):
    net = ["--netuid", str(n)]
    ticker = "PARITY"
    worker = hot["address"]
    key = list(bytes.fromhex(owner["account"]))

    def head():
        return rpc("chain_getFinalizedHead")

    reads = []

    def add(path, args=()):
        reads.append((path, list(args)))

    for prefix in ("subnet", "subnets"):
        for verb in (
            "balance",
            "epoch",
            "metagraph",
            "show",
            "burn-cost",
            "grade-policy",
            "mechanisms",
            "roster-policy",
            "weights-version",
            "validators",
            "custody-offer",
            "destination",
        ):
            add(f"{prefix} {verb}", [ticker])
        for verb in ("list", "create-cost", "uid-limits", "buy-plan"):
            add(f"{prefix} {verb}")
        add(f"{prefix} timed-grade", [ticker, "--operator", worker])
        add(f"{prefix} weight-commitments", [ticker, "--validator", worker])
        for verb in ("position", "children"):
            add(f"{prefix} {verb}", [ticker, worker])
    for group in ("sudo", "hparams"):
        for v in ("check-start", "get"):
            add(f"{group} {v}", net)
        for v in ("get-identity", "get_identity"):
            add(f"{group} {v}", [str(n)])
    for v in ("subnet-owner-hotkey", "subnet-start-schedule", "subnet-identity", "token-symbols"):
        for spelling in (v, v.replace("-", "_")):
            add("query " + spelling, [] if v == "token-symbols" else net)
    for path, args in (
        ("market book", [ticker, "--side", "bid"]),
        ("market orders", [ticker]),
        ("axon show", [*net, "--hotkey", worker]),
        ("weights delegate show", [*net, "--hotkey", worker]),
        ("wallet", []),
        ("wallet show", []),
        ("wallet list", []),
        ("wallet balance", []),
        ("status", []),
        ("stake list", []),
        ("stake", []),
        ("rewards", []),
        ("stake rewards", []),
        ("validators", []),
        ("election", []),
        ("addresses list", []),
        ("config get", []),
    ):
        add(path, args)

    def invoke(job):
        path, args = job
        words = [*path.split(), *args]
        try:
            value = cli("owner", *words)
            wire = json.dumps(value, separators=(",", ":"), sort_keys=True).encode()
            info = dict(
                kind="read",
                resultSha256=hashlib.sha256(wire).hexdigest(),
                resultType=type(value).__name__,
            )
            if len(wire) < 1800:
                info["result"] = value
            elif isinstance(value, (dict, list)):
                info["count"] = len(value)
            if isinstance(value, dict) and ("error" in value or value.get("success") is False):
                info["kind"] = "refusal"
        except (RuntimeError, ValueError) as exc:
            info = dict(kind="refusal", reason=str(exc)[-850:])
        return path, dict(command=words, **info)

    old = head()
    with ThreadPoolExecutor(max_workers=3) as pool:
        for path, row in pool.map(invoke, reads):
            rows["cli " + path] = row
    new = head()
    for path, _ in reads:
        rows["cli " + path].update(fromFinalized=old, throughFinalized=new)
    record()
    print("literal read commands recorded", flush=True)

    def state(name, params):
        return lambda h, b: query({name: params}, b)

    new_wallet = cli("reader", "wallet", "create", "--unencrypted")
    new_hot = cli("reader/default", "wallet", "show")
    d = tx(
        "fund-reader",
        "owner",
        ["transfer", "0.5", new_wallet["address"]],
        state("Account", {"account": list(bytes.fromhex(new_wallet["account"]))}),
    )
    assert d["free"] >= 500_000_000
    tx("typed-registration", "reader", ["tx", "burned_register", *net], state("Neurons", base))
    position = state(
        "SubnetPosition", dict(base, holder=key, validator=list(bytes.fromhex(new_hot["account"])))
    )
    staked = tx(
        "plural-stake", "owner", ["subnets", "stake", ticker, new_hot["address"], "0.001"], position
    )
    assert int(staked["shares"]) > 0
    removed = tx(
        "unstake-alias", "owner", ["subnet", "unstake", ticker, new_hot["address"], "all"], position
    )
    assert int(removed["shares"]) == 0
    bought = tx(
        "configure-buy",
        "owner",
        ["subnet", "set-buy-plan", ticker, "10", "--max-price", "1", "--max-spend", "0.1"],
        state("RewardBuyPlan", {"account": key}),
    )
    assert bought
    tx("cancel-buy", "owner", ["subnets", "cancel-buy-plan"], state("RewardBuyPlan", {"account": key}))
    tx(
        "plural-alpha-transfer",
        "owner",
        ["subnets", "transfer-alpha", ticker, "0.001", "--to", new_wallet["address"]],
        state("Holding", dict(base, account=list(bytes.fromhex(new_wallet["account"])))),
    )
    for prefix, verb, name in (
        ("sudo", "set_identity", "LiteralA"),
        ("hparams", "set-identity", "LiteralB"),
        ("hparams", "set_identity", "LiteralC"),
        ("tx", "set_subnet_identity", "LiteralD"),
    ):
        switch = "--subnet-name" if prefix == "tx" else "--name"
        tx(
            "identity-" + name,
            "owner",
            [prefix, verb, *net, switch, name],
            state("SubnetIdentity", {"netuid": n}),
        )
    tx(
        "literal-weight",
        "owner",
        ["weights", "set", *net, "--uids", "1", "--weights", "1", "-H", "default"],
        state("SubnetEpoch", base),
    )

    def action(label, who, words, kind):
        before = head()
        try:
            value = cli(who, *words)
            row = dict(kind=kind)
            if isinstance(value, dict) and "receipt" in value:
                assert (
                    value["receipt"]["error"] is None
                    and rpc("chain_getBlockHash", value["height"]) == value["block"]
                )
                row.update(
                    height=value["height"], hash=value["block"], txId=value["tx_id"], kind="included"
                )
            elif isinstance(value, dict) and value.get("success") is False:
                row.update(kind="refusal", reason=str(value.get("error")))
            else:
                row["resultSha256"] = hashlib.sha256(
                    json.dumps(value, sort_keys=True).encode()
                ).hexdigest()
                if kind == "preview":
                    assert isinstance(value, dict) and (
                        "quote" in value or "dry_run" in value or "preview" in value
                    ), value
        except (ValueError, RuntimeError) as exc:
            row = dict(kind="refusal", reason=str(exc)[-1000:])
        row.update(command=words, signer=who, fromFinalized=before, throughFinalized=head())
        rows[label] = row
        record()
        return row

    for args in (
        ["addresses", "add", "reader-peer", new_wallet["address"], "--yes"],
        ["addresses", "show", "reader-peer"],
        ["addresses", "remove", "reader-peer", "--yes"],
        ["config", "set", "wallet", "owner", "--yes"],
        ["config", "get", "wallet"],
        ["config", "unset", "wallet", "--yes"],
        ["wallet", "new-hotkey", "-H", "spare", "--unencrypted", "--yes"],
    ):
        result = action("local " + " ".join(args[:2]), "owner", args, "local")
        assert result["kind"] == "local", result

    spare = cli("owner/spare", "wallet", "show")["address"]
    (home / "read-scores.json").write_text(json.dumps(dict(uids=[1], weights=[42], version_key=0)))
    for group in ("subnet", "subnets"):
        action(
            group + " prepare-reveal local",
            "owner",
            [
                group,
                "prepare-reveal",
                "--scores-file",
                "/home/read-scores.json",
                "--output",
                "/home/" + group + "-reveal.json",
                "--yes",
            ],
            "local",
        )
        action(
            group + " timed-grade-refusal",
            "owner/default",
            [group, "timed-weights", ticker, "--scores-file", "/home/read-scores.json", "--yes"],
            "operation",
        )
        action(
            group + " relay local-only",
            "owner",
            [
                group,
                "relay-grades",
                ticker,
                "--once",
                "--operator",
                worker,
                "--pulse-directory",
                "/home",
                "--yes",
            ],
            "read",
        )

    for who, words in (
        ("owner", ["bond", "0.01"]),
        ("owner", ["stake", "bond", "0.01"]),
        ("owner", ["nominate", "0.01", worker]),
        ("owner", ["unstake", "0.01"]),
        ("owner", ["unbond", "0.01"]),
        ("owner", ["withdraw"]),
        ("owner", ["stake", "withdraw"]),
        ("owner", ["set-payee", "staked"]),
        ("owner", ["stake", "set-payee", "staked"]),
    ):
        action("SCP " + " ".join(words), who, words + ["--yes"], "operation")

    def signed(who, *words):
        label = "signed " + " ".join(words[:2])
        if label in rows:
            label += " " + str(len(rows))
        return action(label, who, [*words, "--yes"], "operation")

    signed("owner", "hparams", "set", *net, "--name", "kappa", "--value", "32100")
    signed("owner", "hparams", "start", *net)
    signed("owner", "tx", "start-call", *net)
    signed("owner", "tx", "start_call", *net)
    for prefix in ("subnet", "subnets"):
        signed("owner", prefix, "set-destination", ticker, new_hot["address"])
        signed("owner", prefix, "set-destination", ticker, "self")
        signed("owner", prefix, "prepare-hotkey", ticker, spare)
        signed("owner", prefix, "cancel-hotkey", ticker)
        signed("owner", prefix, "set-buy-plan", ticker, "11", "--max-price", "1", "--max-spend", "0.1")
        signed("owner", prefix, "cancel-buy-plan")
        signed("owner", prefix, "transfer-alpha", ticker, "0.00001", "--to", new_wallet["address"])
        signed("owner", prefix, "stake", ticker, new_hot["address"], "0.0001")
        signed("owner", prefix, "switch", ticker, new_hot["address"], worker, "all")
        signed("owner", prefix, "withdraw", ticker, worker, "all")
        signed("owner", prefix, "stake", ticker, new_hot["address"], "0.0001")
        signed("owner", prefix, "unstake", ticker, new_hot["address"], "all")
        signed("owner/default", prefix, "set-weights", ticker, "1=2")
        signed("owner/default", prefix, "weights", ticker, "1=3")
        signed("owner", prefix, "schedule-weights-version", ticker, "--minimum", "0")
    for v in ("set", "revoke"):
        extra = ["--delegate", new_hot["address"]] if v == "set" else []
        signed("owner", "weights", "delegate", v, *net, "-H", "default", *extra)
    for v in ("reset-axon", "reset_axon"):
        signed("owner", "tx", v, *net, "-H", "default")
    signed("owner", "axon", "reset", *net, "-H", "default")
