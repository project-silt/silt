"""Capture postconditions for shared paths whose earlier receipts retained only output hashes."""


def exercise(cli, tx, query, rows, record, base, n, hot, address):
    net = ["--netuid", str(n)]

    def local(label, who, words, kind="local"):
        value = cli(who, *words)
        # Wallet creation may return backup information; retain only its public address.
        public = (
            {"address": value["address"]}
            if words[:2] in (["wallet", "create"], ["wallet", "new-hotkey"])
            else value
        )
        rows[label] = dict(command=words, kind=kind, result=public)
        record()
        return public

    reader = local(
        "wallet create", "reader", ["wallet", "create", "--unencrypted", "--yes"]
    )
    extra = local(
        "wallet new-hotkey",
        "reader",
        ["wallet", "new-hotkey", "-H", "spare", "--unencrypted", "--yes"],
    )
    default = cli("reader/default", "wallet", "show")
    assert (
        extra["address"] != default["address"]
        and cli("reader/spare", "wallet", "show")["address"] == extra["address"]
    )
    name = "book-peer"
    addr = reader["address"]
    for verb, args in (
        ("add", [name, addr, "--yes"]),
        ("show", [name]),
        ("list", []),
        ("remove", [name, "--yes"]),
    ):
        value = local("addresses " + verb, "owner", ["addresses", verb, *args])
        if verb == "show":
            assert value == addr
        elif verb == "remove":
            assert name not in value and name not in cli("owner", "addresses", "list")
        else:
            assert value[name] == addr
    assert (
        local("config set", "owner", ["config", "set", "wallet", "owner", "--yes"])[
            "wallet"
        ]
        == "owner"
    )
    assert local("config get", "owner", ["config", "get", "wallet"]) == "owner"
    assert "wallet" not in local(
        "config unset", "owner", ["config", "unset", "wallet", "--yes"]
    )
    assert "wallet" not in cli("owner", "config", "get")

    recipient = list(bytes.fromhex(cli("reader", "wallet", "show")["account"]))
    funding = tx(
        "fund-reader",
        "owner",
        ["transfer", "0.5", addr],
        lambda h, b: query({"Account": {"account": recipient}}, b),
    )
    assert funding["free"] == 500_000_000
    seats = tx(
        "register-reader",
        "reader",
        ["tx", "burned_register", *net],
        lambda h, b: query({"Neurons": base}, b),
    )
    tx(
        "identity",
        "owner",
        [
            "sudo",
            "set-identity",
            *net,
            "--name",
            "ParityRead",
            "--description",
            "private",
        ],
        lambda h, b: query({"SubnetIdentity": {"netuid": n}}, b),
    )
    for group in ("sudo", "hparams", "query"):
        for v in (
            ("subnet-identity", "subnet_identity")
            if group == "query"
            else ("get-identity", "get_identity")
        ):
            info = local(
                group + " " + v,
                "owner",
                [group, v, *(net if group == "query" else [str(n)])],
                "read",
            )
            assert (
                info["identity"]["subnet_name"] == "ParityRead"
                and info["identity"]["description"] == "private"
            )

    def grant(h, b):
        return query(
            {
                "MechWeightDelegate": dict(
                    base, mechanism=0, hotkey=list(bytes.fromhex(hot["account"]))
                )
            },
            b,
        )

    for verb in ("set", "revoke"):
        args = ["--delegate", default["address"]] if verb == "set" else []
        value = tx(
            "delegate-" + verb,
            "owner",
            ["weights", "delegate", verb, *net, "-H", "default", *args],
            grant,
        )
        assert value == (
            list(bytes.fromhex(default["account"])) if verb == "set" else None
        )
    value = tx(
        "serving-limit",
        "owner",
        ["hparams", "set", *net, "--name", "serving_rate_limit", "--value", "0"],
        lambda h, b: query({"SubnetServingRateLimit": base}, b),
    )
    assert value == 0
    for words in (["tx", "reset-axon"], ["tx", "reset_axon"], ["axon", "reset"]):
        value = tx(
            " ".join(words),
            "owner",
            [*words, *net, "-H", "default"],
            lambda h, b: query(
                {"Serving": dict(base, hotkey=list(bytes.fromhex(hot["account"])))}, b
            ),
        )
        assert value["axon"] is None or value["axon"][1]["port"] in (0, 1)

    def seat(wallet):
        public = list(bytes.fromhex(wallet["account"]))
        return next(s["account"] for s in seats if s["hotkey"] == public)

    parent, child = seat(hot), seat(default)
    for label, allocations in (
        ("quarter", [default["address"] + "=25"]),
        ("repeat-quarter", [default["address"] + "=25"]),
        ("clear-children", []),
        ("repeat-clear", []),
    ):
        value = tx(
            label,
            "owner",
            ["subnet", "set-children", "PARITY", hot["address"], *allocations],
            lambda h, b: query({"ChildKeys": dict(base, operator=parent)}, b),
        )
        expected = [[(2**64 - 1) // 4, child]] if allocations else []
        assert (value["pending"] or value["active"])["children"] == expected

    def commission(height, block):
        page = query({"SubnetValidators": dict(base, after=None, limit=16)}, block)
        return next(
            {"take": val["take"], "lastChange": val["last_take_change"]}
            for key, val in page["entries"]
            if key == child
        )

    for percent in (5, 4, 3):
        words = ["subnet", "hotkey-commission", "PARITY", address(child), str(percent)]
        applied = tx("set-take-" + str(percent), "reader", words, commission)
        repeated = tx("repeat-take-" + str(percent), "reader", words, commission)
        assert (
            abs(applied["take"] / 65535 - percent / 100) <= 1 / 65535
            and repeated == applied
        )
