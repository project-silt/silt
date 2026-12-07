"""Exercise funded maker orders and the literal private v42 earning and trading commands."""

from decimal import Decimal
import time


def exercise(cli, tx, query, rpc, rows, record, native, submit, genesis, base, n, owner, hot, home):
    net = ["--netuid", str(n)]
    ticker = "PARITY"

    def head():
        return rpc("chain_getFinalizedHead")

    def height(b):
        return int(rpc("chain_getHeader", b)["number"], 16)

    def key(wallet):
        return list(bytes.fromhex(wallet["account"]))

    def account(w, b):
        return query({"Account": {"account": key(w)}}, b)

    def market(label, who, w, variant, fields):
        b = head()
        nonce = account(w, b)["nonce"]
        call = {"Paid": {"fee": "Native", "call": {"Market": {variant: dict(base, **fields)}}}}
        packet = native(
            "sign",
            "/home/accounts/" + who + "/wallet.key",
            data=dict(genesis=genesis, nonce=nonce, action=call),
        )
        result = submit(packet["extrinsic"])
        assert result["result"] == packet["extrinsic_hash"]
        limit = time.monotonic() + 120
        h = height(b) + 1
        while time.monotonic() < limit:
            end = height(head())
            while h <= end:
                at = rpc("chain_getBlockHash", h)
                if packet["extrinsic"] in rpc("chain_getBlock", at)["block"]["extrinsics"]:
                    paid = query({"Receipt": {"tx": list(bytes.fromhex(packet["tx_id"]))}}, at)
                    assert paid["error"] is None and paid["account"] == key(w) and paid["nonce"] == nonce
                    rows[label] = dict(
                        sdkCall=variant,
                        fields=fields,
                        height=h,
                        hash=at,
                        feeGrains=paid["fee"],
                        txId=packet["tx_id"],
                    )
                    record()
                    return at
                h += 1
            time.sleep(0.3)
        raise TimeoutError(label)

    trader = cli("trader", "wallet", "create", "--unencrypted")
    rows["create-trader"] = dict(
        command=["wallet", "create", "--unencrypted"], kind="local", address=trader["address"]
    )
    record()
    miner = cli("trader/default", "wallet", "show")
    tx(
        "fund-trader",
        "owner",
        ["wallet", "transfer", "--dest", trader["address"], "--amount", "0.5"],
        lambda h, b: account(trader, b)["free"],
    )
    tx(
        "register-trader",
        "trader",
        ["tx", "burned-register", *net],
        lambda h, b: query({"Neurons": base}, b),
    )

    def holding(w, b):
        return query({"Holding": dict(base, account=key(w))}, b)["balance"]

    deadline = time.monotonic() + 90
    while holding(owner, head()) < 1_000_000:
        if time.monotonic() >= deadline:
            raise TimeoutError("first owner alpha for the funded book")
        time.sleep(0.35)

    def pos(b):
        return query({"SubnetPosition": dict(base, holder=key(trader), validator=key(miner))}, b)[
            "stake"
        ]

    def own_orders(b):
        return query({"OwnOrdersPage": dict(base, account=key(owner), after=None, limit=12)}, b)

    def included(label, who, words, snapshot):
        return tx(
            label,
            who,
            words,
            lambda h, b: dict(
                before=snapshot(rpc("chain_getHeader", b)["parentHash"]), after=snapshot(b)
            ),
        )

    # Both sides are backed by actual SILT or alpha. Distinct prices prevent the fixture crossing itself.
    at = market(
        "post-cancelable-ask", "owner", owner, "Place", dict(side="Sell", quantity=100_000, price=5)
    )
    orders = own_orders(at)["orders"]
    assert len(orders) == 1, orders
    side, order = orders[0]
    assert side == "Sell"
    canceled = market("cancel-funded-ask", "owner", owner, "Cancel", dict(id=order["id"]))
    assert own_orders(canceled)["orders"] == []
    rows["cancel-funded-ask"]["ordersBefore"] = orders
    rows["cancel-funded-ask"]["ordersAfter"] = []
    record()
    market("funded-asks", "owner", owner, "Place", dict(side="Sell", quantity=800_000, price=3))
    market("funded-bids", "owner", owner, "Place", dict(side="Buy", quantity=800_000, price=2))
    for group in ("subnet", "subnets"):
        bought = included(
            "buy-" + group,
            "trader",
            [
                group,
                "buy-stake",
                ticker,
                miner["address"],
                "0.0001",
                "--max-price",
                "3",
                "--max-spend",
                "0.0003",
            ],
            pos,
        )
        assert bought["after"] > bought["before"]
        sold = included(
            "sell-" + group,
            "trader",
            [group, "withdraw-sell", ticker, miner["address"], "0.00005", "--min-price", "2"],
            pos,
        )
        assert sold["after"] < sold["before"]
    bought = included(
        "stake-add",
        "trader",
        [
            "stake",
            "add",
            *net,
            "--hotkey",
            miner["address"],
            "--amount-silt",
            "0.0003",
            "--max-price",
            "3",
        ],
        pos,
    )
    assert bought["after"] > bought["before"]
    moved = included(
        "stake-move",
        "trader",
        [
            "stake",
            "move",
            "--origin-netuid",
            str(n),
            "--origin-hotkey",
            miner["address"],
            "--dest-hotkey",
            hot["address"],
            "--amount-alpha",
            "0.00004",
        ],
        pos,
    )
    assert moved["before"] > moved["after"]
    sold = included(
        "stake-remove",
        "trader",
        [
            "stake",
            "remove",
            *net,
            "--hotkey",
            miner["address"],
            "--amount-alpha",
            "0.00004",
            "--min-price",
            "2",
        ],
        pos,
    )
    assert sold["before"] > sold["after"]

    for group in ("subnet", "subnets"):
        w = cli("entrant" + group, "wallet", "create", "--unencrypted")
        who = "entrant" + group
        included(
            "fund-" + who,
            "owner",
            ["wallet", "transfer", "--dest", w["address"], "--amount", "0.1"],
            lambda b: account(w, b)["free"],
        )

        def roster(b):
            return [x["account"] for x in query({"Neurons": base}, b)]

        entered = included("enroll-" + group, who, [group, "enroll", ticker], roster)
        assert len(entered["after"]) == len(entered["before"]) + 1
        resigned = included("resign-" + group, who, [group, "resign", ticker], roster)
        assert len(resigned["after"]) == len(resigned["before"]) - 1
    for group, verb, tick in (
        ("subnets", "create", "ALIASA"),
        ("tx", "register-subnet", "ALIASB"),
        ("tx", "register_subnet", "ALIASC"),
    ):
        wallet = "buyer" + tick.lower()
        w = cli(wallet, "wallet", "create", "--unencrypted")
        quote = cli(wallet, "subnet", "create-cost")
        ceiling = Decimal(quote["burn_grains"]) / 10**9
        included(
            "fund-" + wallet,
            "funder",
            [
                "wallet",
                "transfer",
                "--dest",
                w["address"],
                "--amount",
                format(ceiling + Decimal("0.1"), "f"),
            ],
            lambda b: account(w, b)["free"],
        )
        data = tx(
            "create-" + tick,
            wallet,
            [group, verb, tick, "-H", "default", "--max-burn", format(ceiling, "f")],
            lambda h, b: query({"LastSubnetRegistration": {"owner": key(w)}}, b),
        )
        assert bytes(data["asset"]).decode() == tick
        route = {
            "ALIASA": ["hparams", "start"],
            "ALIASB": ["tx", "start-call"],
            "ALIASC": ["tx", "start_call"],
        }[tick]
        state = tx(
            "start-" + tick,
            wallet,
            [*route, "--netuid", str(data["netuid"])],
            lambda h, b: query({"SubnetStartSchedule": {"netuid": data["netuid"]}}, b),
        )
        assert state["first_emission_block"] == rows["start-" + tick]["height"] + 1
