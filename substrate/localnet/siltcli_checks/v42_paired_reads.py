"""Compare specific observed CLI results. Every spelling must have its own literal receipt."""

import json
from decimal import Decimal
from pathlib import Path

BASE = Path(__file__).resolve().parents[1] / "parity_catalog"


def compare_repeated_settings(put):
    silt_file = "silt42-shared-outcomes-siltcli.json"
    stock_file = "silt42-workflow-policy-btcli.json"
    silt = json.loads((BASE / silt_file).read_bytes())["commands"]
    reference = json.loads((BASE / stock_file).read_bytes())["commands"]
    for path, stock in reference.items():
        words = stock["command"]
        assert words[: len(path.split())] == path.split()
        if "--children" in words and stock.get("success") is False:
            label = "repeat-quarter"
            assert json.loads(words[-1])[0][0] == 0.25
            assert (
                stock["before"] == stock["after"]
                and "TxRateLimitExceeded" in stock["reason"]
            )
            assert silt[label]["state"] == silt["quarter"]["state"]
            topic = "repeating the quarter allocation preserves it; Silt accepts the write and stock rate-limits it"
        elif "revoke" in path.split() and {"child", "children"}.intersection(
            path.split()
        ):
            label = "clear-children" if stock["success"] else "repeat-clear"
            if stock["success"]:
                assert (
                    stock["after"]["pending"][0] == []
                    and stock["after"]["pending"][1] > stock["height"]
                )
                topic = "revocation schedules an empty child list"
            else:
                assert (
                    stock["before"] == stock["after"]
                    and "TxRateLimitExceeded" in stock["reason"]
                )
                topic = "repeated revocation leaves the pending child list empty"
            state = silt[label]["state"]
            assert (state["pending"] or state["active"])["children"] == []
        elif "--take" in words and (
            "nothing to change" in str(stock.get("reason"))
            or "DelegateTakeTooLow" in str(stock.get("reason"))
        ):
            percent = int(Decimal(words[-1]) * 100)
            label = f"repeat-take-{percent}"
            state = silt[label]["state"]
            assert (
                state == silt[f"set-take-{percent}"]["state"]
                and silt[label]["feeGrains"] == 100000
            )
            stock_rate = round(float(words[-1]) * 65535)
            if "nothing to change" in str(stock.get("reason")):
                assert f"already {stock_rate}/65535" in stock["reason"]
                topic = "repeating a commission keeps the terms; Silt charges its write fee and stock reports no change"
            else:
                assert (
                    stock["success"] is False
                    and stock["before"] == stock["after"]
                    and stock["after"]["take_u16"] == stock_rate
                )
                topic = "an unchanged commission persists; the stock decrease call rejects an equal rate"
        else:
            continue
        silt_path = " ".join(silt[label]["command"][:2])
        put(
            topic,
            silt_path,
            path,
            silt_file + "#/commands/" + label,
            stock_file + "#/commands/" + path,
        )


def compare_reads(put, stock):
    def read(stem):
        return json.loads((BASE / ("silt42-" + stem + ".json")).read_bytes())

    silt = read("command-sweep-siltcli")
    captures = {
        name: read(name)
        for name in (
            "read-sweep-btcli",
            "account-routes-btcli",
            "write-aliases-btcli",
            "outcome-reads-btcli",
        )
    }
    assert silt["runtime"] == 42 and silt["verifiedBySdkNodes"] == 4
    assert all(c["spec"] == 499 for c in captures.values())

    def compare(sp, stock_path, topic, check, captures_to_use, silt_aliases=()):
        handler = stock[stock_path]["handler"]
        for path, definition in stock.items():
            if definition["handler"] != handler:
                continue
            for source in captures_to_use:
                capture = captures[source]
                row = capture["commands"].get(path, {})
                if "result" not in row and "state" not in row:
                    continue
                argv = row.get("argv", row.get("command"))
                assert argv[: len(path.split())] == path.split()
                assert row.get("success", True) and not row.get("error")
                value = row.get("result", row.get("state"))
                for s in (sp, *silt_aliases):
                    observed = silt["commands"]["cli " + s]
                    assert observed["command"][: len(s.split())] == s.split()
                    assert check(observed["result"], value, capture), (
                        s,
                        path,
                        source,
                        value,
                    )
                    put(
                        topic,
                        s,
                        path,
                        "silt42-command-sweep-siltcli.json#/commands/cli " + s,
                        "silt42-" + source + ".json#/commands/" + path,
                    )
                break

    R, A, W = "read-sweep-btcli", "account-routes-btcli", "write-aliases-btcli"
    detailed = "outcome-reads-btcli"
    compare(
        "market book",
        "subnet price",
        "Silt has no executable bid in its empty book; stock reports its pool spot price",
        lambda s, b, c: (
            s["orders"] == []
            and s["total"] == 0
            and b["netuid"] == c["netuid"]
            and Decimal(str(b["tao_per_alpha"])) * 10**9 == b["price_rao"] > 0
        ),
        [W],
    )

    def epoch_result(s, b, c):
        return (
            s["config"]["tempo"] == 3
            and s["through"] > 400000
            and b["netuid"] == c["netuid"]
            and b["tempo"] == 10
            and b["next_epoch_start_block"] - b["last_epoch_block"] == b["tempo"]
            and b["block"] - b["last_epoch_block"] == b["blocks_since_last_step"]
            and b["next_epoch_start_block"] - b["block"] == b["blocks_remaining"]
        )

    compare(
        "subnet epoch",
        "query epoch-status",
        "last settlement and next epoch are expressed in blocks at the configured tempo",
        epoch_result,
        [detailed],
        ("subnets epoch",),
    )
    compare(
        "subnet metagraph",
        "query blocks-since-last-update",
        "registered UID zero has a recorded update preceding the observation",
        lambda s, b, c: (
            s["neurons"][0]["uid"] == 0
            and 0 < s["neurons"][0]["last_update"] < s["block"]
            and c["firstFinalized"]
            <= c["commands"]["query neurons"]["result"][0]["last_update"] + b
            <= c["lastFinalized"]
        ),
        [detailed],
    )
    compare(
        "subnet roster-policy",
        "query immunity-period",
        "the untouched Silt subnet has no configured replacement policy; stock has a 5000-block immunity period",
        lambda s, b, c: s["replacement"] is None and b == 5000,
        [detailed],
        ("subnets roster-policy",),
    )
    compare(
        "subnet children",
        "query parents",
        "the fresh one-member subnet has no child-parent links",
        lambda s, b, c: (
            s["active"]["children"] == []
            and s["pending"] is None
            and b == []
            and silt["commands"]["cli subnet metagraph"]["result"]["size"]
            == len(c["commands"]["query neurons"]["result"])
            == 1
        ),
        [detailed],
    )
    owner = silt["commands"]["cli wallet show"]["result"]["address"]
    full = ["outcome-reads-btcli"]

    def member(s):
        return (
            s["size"] == len(s["neurons"]) == 1
            and s["neurons"][0]["uid"] == 0
            and s["neurons"][0]["coldkey"] == owner
        )

    compare(
        "subnet list",
        "subnet list",
        "created subnet is present with its assigned ID and symbol",
        lambda s, b, c: (
            any(r["netuid"] == 1 and r["symbol"] == "PARITY" for r in s["subnets"])
            and any(
                r["netuid"] == c["netuid"] and r["name"] == "ParityRead" and r["symbol"]
                for r in b
            )
        ),
        full,
        ("subnets list",),
    )
    compare(
        "subnet show",
        "subnet show",
        "created subnet contains one member and names its owner",
        lambda s, b, c: (
            member(s)
            and b["netuid"] == c["netuid"]
            and b["neurons"] == 1
            and b["owner_coldkey"] == c["owner"]
        ),
        full,
        ("subnets show",),
    )
    for path in ("subnet metagraph", "query metagraph"):
        compare(
            "subnet metagraph",
            path,
            "metagraph identifies the sole registered member and its custody key",
            lambda s, b, c: (
                member(s)
                and b["netuid"] == c["netuid"]
                and b["num_uids"] == 1
                and b["hotkeys"] == [c["hot"]]
                and b["coldkeys"] == [c["owner"]]
            ),
            full,
            ("subnets metagraph",),
        )
    compare(
        "subnet metagraph",
        "query neurons",
        "UID zero belongs to the registered hotkey and custody key",
        lambda s, b, c: (
            member(s)
            and len(b) == 1
            and b[0]["uid"] == 0
            and b[0]["hotkey"] == c["hot"]
            and b[0]["coldkey"] == c["owner"]
        ),
        full,
    )
    compare(
        "subnet metagraph",
        "wallet registrations",
        "owner's hotkey is registered at UID zero",
        lambda s, b, c: (
            member(s)
            and any(
                w["coldkey"] == c["owner"]
                and any(
                    h["hotkey"] == c["hot"]
                    and {"netuid": c["netuid"], "uid": 0} in h["registrations"]
                    for h in w["hotkeys"]
                )
                for w in b
            )
        ),
        full,
    )
    compare(
        "subnet epoch",
        "query weights",
        "the fresh subnet has no published grade edges",
        lambda s, b, c: (
            len(s["members"]) == 1 and s["members"][0]["weights"] == [] and b == {}
        ),
        full,
    )
    compare(
        "hparams get",
        "query subnet-hyperparameters",
        "both grading configurations use the same kappa and normalized cap",
        lambda s, b, c: (
            s["parameters"]["kappa"] == b["kappa"] == 32767
            and s["parameters"]["max_weights_limit"] == b["max_weights_limit"] == 65535
        ),
        full,
        ("sudo get",),
    )

    def stake_position(s):
        return any(
            v["registered"] and v["coldkey"] == owner and v["stakeGrains"] > 0
            for v in s["positions"]
        )

    def stock_position(rows, c):
        return any(
            v["is_registered"]
            and v["netuid"] == c["netuid"]
            and v["coldkey"] == c["owner"]
            and v["hotkey"] == c["hot"]
            and Decimal(v["stake"].split("α")[0]) > 0
            for v in rows
        )

    for path in ("query stake-for-coldkey", "query stake-for-coldkeys"):
        compare(
            "stake list",
            path,
            "funded coldkey owns positive stake in its registered hotkey",
            lambda s, b, c: (
                stake_position(s)
                and stock_position(b[c["owner"]] if isinstance(b, dict) else b, c)
            ),
            full,
        )
    compare(
        "stake list",
        "query staking-hotkeys",
        "registered hotkey is listed among the owner's staking positions",
        lambda s, b, c: stake_position(s) and c["hot"] in b,
        full,
    )
    compare(
        "stake list",
        "query netuids-for-hotkey",
        "registered hotkey appears in its funded subnet",
        lambda s, b, c: stake_position(s) and c["netuid"] in b,
        full,
    )
    compare(
        "stake list",
        "stake show",
        "a funded position is denominated in the token of the indicated subnet",
        lambda s, b, c: (
            stake_position(s)
            and b["netuid"] == c["netuid"]
            and b["stake_amount"] > 0
            and b["stake_unit"] == f"alpha (netuid {c['netuid']})"
        ),
        ["write-aliases-btcli"],
    )
    compare(
        "stake list",
        "query stake",
        "positive subnet stake for the specified key pair",
        lambda s, b, c: stake_position(s) and Decimal(b.split("α")[0]) > 0,
        full,
    )
    compare(
        "stake list",
        "wallet inspect",
        "wallet inspection includes liquid native funds and a stake position",
        lambda s, b, c: (
            stake_position(s)
            and s["freeGrains"] > 0
            and b["balance"]["free_tao"] > 0
            and b["balance"]["stake_positions"] >= 1
            and b["stakes"]
        ),
        ["write-aliases-btcli"],
    )
    compare(
        "stake list",
        "wallet overview",
        "funded owner has both native funds and subnet stake",
        lambda s, b, c: (
            stake_position(s)
            and s["freeGrains"] > 0
            and any(
                row["wallet"] == "owner"
                and row["free_tao"] > 0
                and row["stake_value_tao"] > 0
                for row in b
            )
        ),
        ["account-routes-btcli"],
    )
    compare(
        "subnet children",
        "stake child get",
        "parent initially has no allocated children",
        lambda s, b, c: (
            s["active"]["children"] == b["children"] == [] and s["pending"] is None
        ),
        ["account-routes-btcli"],
        ("subnets children",),
    )
    compare(
        "subnet validators",
        "hparams get-take",
        "the reported validator commission ceiling is 11796 in 16-bit units",
        lambda s, b, c: (
            s["max_take"] == b["take_u16"] == 11796 and round(b["max"] * 65535) == 11796
        ),
        ["account-routes-btcli"],
        ("subnets validators",),
    )
    compare(
        "status",
        "query block-info",
        "read a block height and its hash on the selected chain",
        lambda s, b, c: (
            s["snapshot"]["finalized"]
            and s["best"] == s["finalized"]
            and s["snapshot"]["hash"] == s["finalized"]["hash"]
            and len(bytes.fromhex(s["snapshot"]["hash"][2:])) == 32
            and b["number"] > 0
            and len(bytes.fromhex(b["hash"][2:])) == 32
            and "SubtensorModule.register_network" in b["extrinsics"]
        ),
        full,
    )

    def funds(s):
        return s["address"] == owner and s["finalized"] and s["freeGrains"] > 0

    def tao(value):
        return Decimal(value.replace("τ", "").replace(",", "").strip())

    compare(
        "wallet balance",
        "wallet balance",
        "funded owner's free native balance",
        lambda s, b, c: (
            funds(s)
            and b["wallet"] == "owner"
            and tao(b["free"]) == Decimal(str(b["free_tao"])) > 0
        ),
        [A, R],
    )
    compare(
        "wallet balance",
        "query balance",
        "owner balance is positive in both native units",
        lambda s, b, c: funds(s) and tao(b) > 0,
        [R],
    )
    compare(
        "wallet balance",
        "query balances",
        "bulk balance includes the funded owner",
        lambda s, b, c: funds(s) and tao(b[c["owner"]]) > 0,
        [R],
    )
    compare(
        "wallet list",
        "wallet list",
        "wallet directory contains the owner's public address",
        lambda s, b, c: (
            any(w["address"] == owner and w["name"] == "owner" for w in s)
            and any(w["coldkey"] == "owner" and w["ss58"] for w in b["coldkeys"])
        ),
        [A],
        ("wallet",),
    )
    compare(
        "wallet show",
        "wallet show",
        "public wallet identity uses ML-DSA on Silt and sr25519 on stock",
        lambda s, b, c: (
            s["scheme"] == "ML-DSA-65"
            and s["address"] == owner
            and b["coldkey_signing_scheme"] == "sr25519"
            and bool(b["coldkey_ss58"])
        ),
        [W],
    )
    compare(
        "stake list",
        "stake list",
        "registered positive stake in the new subnet",
        lambda s, b, c: (
            any(
                v["registered"] and v["coldkey"] == owner and v["stakeGrains"] > 0
                for v in s["positions"]
            )
            and any(
                v["netuid"] == c["netuid"] and v["registered"] and v["stake_amount"] > 0
                for v in b
            )
        ),
        [A, R],
    )
    compare(
        "subnet create-cost",
        "subnet create-cost",
        "positive native cost to create a subnet",
        lambda s, b, c: (
            s["open"]
            and s["burn_grains"] > 0
            and tao(b["create_cost"]) == Decimal(str(b["tao"])) > 0
        ),
        [W],
        ("subnets create-cost",),
    )
    compare(
        "subnet create-cost",
        "query subnet-registration-cost",
        "subnet creation has a positive native burn",
        lambda s, b, c: s["burn_grains"] > 0 and tao(b) > 0,
        [R],
    )
    compare(
        "subnet burn-cost",
        "subnet burn-cost",
        "Silt's open admission quotes zero burn and stock quotes a positive UID burn",
        lambda s, b, c: (
            s["admission"] == "Open"
            and s["amount"] == 0
            and s["fee_grains"] > 0
            and b["tao"] > 0
        ),
        [W],
        ("subnets burn-cost",),
    )

    def schedule(s, b, c):
        return (
            s["earliest_start_block"] == s["registered_at"] > 0
            and b["current_block"]
            >= b["earliest_start_block"]
            == b["registered_at"]
            > 0
            and s["start_call_delay"] == b["start_call_delay"] == 0
        )

    compare(
        "hparams check-start",
        "hparams check-start",
        "both private schedules allow starting at registration",
        schedule,
        [R],
        ("sudo check-start",),
    )
    for path in ("hparams get", "subnet hparams"):
        compare(
            "hparams get",
            path,
            "private grading defaults agree on kappa and the maximum normalized weight",
            lambda s, b, c: (
                s["parameters"]["kappa"] == b["kappa"] == 32767
                and s["parameters"]["max_weights_limit"]
                == b["max_weights_limit"]
                == 65535
            ),
            [A, W],
            ("sudo get",),
        )
    for path in (
        "query max-weight-limit",
        "query min-allowed-weights",
        "query weights-rate-limit",
    ):
        field = (
            path.split()[1]
            .replace("-", "_")
            .replace("max_weight_limit", "max_weights_limit")
        )
        values = {
            "max_weights_limit": (65535, 65535),
            "min_allowed_weights": (0, 1),
            "weights_rate_limit": (0, 100),
        }
        compare(
            "subnet grade-policy",
            path,
            f"private defaults for {field}, Silt and stock {values[field]}",
            lambda s, b, c, field=field, expected=values[field]: (
                (s["active"][field], b) == expected
            ),
            [R],
        )
    compare(
        "subnet mechanisms",
        "query mechanism-count",
        "one default grading mechanism",
        lambda s, b, c: len(s["split"]) == b == 1,
        [R],
    )
    compare(
        "subnet mechanisms",
        "hparams mech count",
        "one default grading mechanism",
        lambda s, b, c: len(s["split"]) == b["mechanism_count"] == 1,
        [W],
    )
    for path, sources in (
        ("hparams mech emissions", [W]),
        ("query mechanism-emission-split", [R]),
    ):
        compare(
            "subnet mechanisms",
            path,
            "Silt explicitly assigns the full share and stock has no custom split",
            lambda s, b, c: (
                s["split"] == [65535]
                and (b.get("split") if isinstance(b, dict) else b) == []
            ),
            sources,
        )
    compare(
        "subnet weight-commitments",
        "query reveal-period",
        "private defaults are zero on Silt and one period on stock",
        lambda s, b, c: s["policy"]["period"] == 0 and b == 1,
        [R],
    )
    compare(
        "hparams get",
        "query commit-reveal-enabled",
        "manual commitments default off on Silt and on in stock",
        lambda s, b, c: (
            s["parameters"]["commit_reveal_weights_enabled"] is False and b is True
        ),
        [R],
    )
    compare(
        "subnet children",
        "query children",
        "new owner has no active child allocation",
        lambda s, b, c: s["active"]["children"] == b == [],
        [R],
    )
    compare(
        "subnet children",
        "query pending-children",
        "new owner has no pending child allocation",
        lambda s, b, c: (
            s["pending"] is None and b["children"] == [] and b["cooldown_block"] == 0
        ),
        [R],
    )
    compare(
        "weights delegate show",
        "weights delegate show",
        "mechanism zero begins with no delegate",
        lambda s, b, c: (
            s["mechanism"] == b["mechid"] == 0
            and s["delegate"] is b["delegate"] is None
        ),
        [R],
    )
    compare(
        "weights delegate show",
        "query mech-weight-delegate",
        "mechanism zero begins with no delegate",
        lambda s, b, c: s["mechanism"] == 0 and s["delegate"] is b is None,
        [R],
    )
    graph = ("subnets metagraph", "subnet show", "subnets show")
    compare(
        "subnet metagraph",
        "query uid",
        "owner's registered work key has UID zero",
        lambda s, b, c: any(
            n["coldkey"] == owner and n["uid"] == b == 0 for n in s["neurons"]
        ),
        [R],
        graph,
    )
    compare(
        "subnet metagraph",
        "query hotkey-owner",
        "registered work key resolves to the fixture's owner",
        lambda s, b, c: (
            any(n["coldkey"] == owner and n["hotkey"] for n in s["neurons"])
            and b == c["owner"]
        ),
        [R],
    )
    compare(
        "subnet metagraph",
        "query owned-hotkeys",
        "owner's work key is present in the returned membership",
        lambda s, b, c: (
            any(n["coldkey"] == owner and n["hotkey"] for n in s["neurons"])
            and c["hot"] in b
        ),
        [R],
    )
    compare(
        "subnet metagraph",
        "query subnet",
        "newly active subnet contains one registered neuron",
        lambda s, b, c: (
            s["size"] == len(s["neurons"]) == b["neuron_count"] == 1
            and b["state"] == "started"
        ),
        [R],
        graph,
    )
    compare(
        "subnet list",
        "query subnets",
        "created subnet appears in its own chain's directory",
        lambda s, b, c: (
            any(r["symbol"] == "PARITY" for r in s["subnets"])
            and any(r["netuid"] == c["netuid"] and r["state"] == "started" for r in b)
        ),
        [R],
        ("subnets list",),
    )
    for path in ("query subnet-state", "query subnet-states"):
        compare(
            "sudo check-start",
            path,
            "the newly created subnet has started earning",
            lambda s, b, c: (
                s["first_emission_block"] > s["registered_at"]
                and (b.get(str(c["netuid"])) if isinstance(b, dict) else b) == "started"
            ),
            [R],
        )


def compare_shared_state(put, stock):
    def read(stem):
        return json.loads((BASE / ("silt42-" + stem + ".json")).read_bytes())

    fresh = "shared-outcomes-siltcli"
    sweep = "command-sweep-siltcli"
    endpoints = "plural-settings-siltcli"
    names = (
        fresh,
        sweep,
        endpoints,
        "account-routes-btcli",
        "shared-worker-btcli",
        "grade-aliases-btcli",
        "read-sweep-btcli",
        "outcome-reads-btcli",
        "shared-network-btcli",
        "workflow-policy-btcli",
        "workflow-operations-btcli",
    )
    captures = {name: read(name) for name in names}
    assert (
        captures[fresh]["verifiedBySdkNodes"] == 4 and captures[fresh]["runtime"] == 42
    )

    def match(sf, label, sp, bf, stock_name, topic, invariant):
        sr = captures[sf]["commands"][label]
        assert sr["command"][: len(sp.split())] == sp.split()
        for path, row in captures[bf]["commands"].items():
            if (
                path not in stock
                or stock[path]["handler"] != stock[stock_name]["handler"]
            ):
                continue
            words = row.get("command", row.get("argv"))
            assert words[: len(path.split())] == path.split()
            assert not row.get("error") and row.get("success", True)
            assert invariant(sr, row), (sp, path, topic)
            put(
                topic,
                sp,
                path,
                "silt42-" + sf + ".json#/commands/" + label,
                "silt42-" + bf + ".json#/commands/" + path,
            )

    A = "account-routes-btcli"
    for v in ("add", "show", "remove"):
        path = "addresses " + v

        def check(s, b, v=v):
            args = b["command"]
            result = b["result"]
            if v == "add":
                return (
                    s["result"]["book-peer"] == s["command"][3]
                    and result["entry"]["address"] == args[3]
                )
            if v == "show":
                return (
                    s["result"]
                    == captures[fresh]["commands"]["wallet create"]["result"]["address"]
                    and result["name"] == args[2]
                    and bool(result["address"])
                )
            return (
                "book-peer" not in s["result"]
                and result["existed"]
                and result["name"] == args[2]
            )

        match(fresh, path, path, A, path, "named address book entry " + v, check)
        if v == "add":
            match(
                fresh,
                path,
                path,
                A,
                "addr save",
                "save the requested address under a local name",
                check,
            )
    match(
        sweep,
        "cli addresses list",
        "addresses list",
        A,
        "addresses list",
        "empty address directory",
        lambda s, b: s["result"] == {} and b["result"]["addresses"] == [],
    )
    match(
        fresh,
        "config set",
        "config set",
        A,
        "config set",
        "persist the selected CLI option",
        lambda s, b: (
            s["result"][s["command"][2]] == s["command"][3]
            and b["result"]["value"] == b["command"][3]
        ),
    )
    match(
        fresh,
        "config unset",
        "config unset",
        A,
        "config unset",
        "remove the previously saved option",
        lambda s, b: (
            s["command"][2] not in s["result"]
            and b["result"]["existed"]
            and b["result"]["key"] == b["command"][2]
        ),
    )
    # Some stock aliases retained an empty configuration and others a readback after setting it.
    for path, b in captures[A]["commands"].items():
        if (
            path not in stock
            or stock[path]["handler"] != stock["config get"]["handler"]
        ):
            continue
        if b["result"] == {"(empty)": ""}:
            assert captures[sweep]["commands"]["cli config get"]["result"] == {}
            sf, label, topic = sweep, "cli config get", "empty CLI configuration"
        else:
            assert (
                b["result"] == captures[A]["commands"]["config set"]["result"]["value"]
            )
            assert captures[fresh]["commands"]["config get"]["result"] == "owner"
            sf, label, topic = fresh, "config get", "reading back a saved CLI setting"
        put(
            topic,
            "config get",
            path,
            "silt42-" + sf + ".json#/commands/" + label,
            "silt42-" + A + ".json#/commands/" + path,
        )
    for group in ("query", "sudo", "hparams"):
        for v in (
            ("subnet-identity", "subnet_identity")
            if group == "query"
            else ("get-identity", "get_identity")
        ):
            sp = group + " " + v
            match(
                fresh,
                sp,
                sp,
                "read-sweep-btcli",
                sp,
                "read the submitted subnet name and description",
                lambda s, b: (
                    s["result"]["identity"]["subnet_name"]
                    == b["result"]["subnet_name"]
                    == "ParityRead"
                    and s["result"]["identity"]["description"]
                    == b["result"]["description"]
                    == "private"
                ),
            )
    match(
        fresh,
        "query subnet-identity",
        "query subnet-identity",
        "outcome-reads-btcli",
        "query subnet-names",
        "created subnet reads back its assigned public name",
        lambda s, b: (
            s["result"]["identity"]["subnet_name"]
            == b["result"][str(captures["outcome-reads-btcli"]["netuid"])]
            == "ParityRead"
        ),
    )
    for verb in ("set", "revoke"):
        sp = "weights delegate " + verb

        def delegate(s, b, verb=verb):
            if verb == "revoke":
                return s["state"] is b["after"] is None
            return (
                len(s["state"]) == 32
                and b["after"] == b["command"][b["command"].index("--delegate") + 1]
            )

        match(
            fresh,
            "delegate-" + verb,
            sp,
            "grade-aliases-btcli",
            sp,
            "assign or clear the grade delegate in final state",
            delegate,
        )
        if verb == "set":
            match(
                fresh,
                "delegate-set",
                sp,
                "grade-aliases-btcli",
                "tx set-mech-weight-delegate",
                "assign the requested hotkey as the mechanism grade delegate",
                delegate,
            )
    workers = "shared-worker-btcli"
    match(
        fresh,
        "serving-limit",
        "hparams set",
        workers,
        "hparams set",
        "owner sets endpoint cooldown to zero",
        lambda s, b: (
            s["state"] == b["state"] == 0
            and int(s["command"][-1]) == int(b["command"][-1]) == 0
        ),
    )
    for path in ("axon reset", "tx reset-axon", "tx reset_axon"):
        match(
            fresh,
            path,
            path,
            workers,
            path,
            "reset disables the axon's routable address",
            lambda s, b: (
                b["state"]["ip"] == 0
                and b["state"]["port"] == 1
                and (s["state"]["axon"] is None or not any(s["state"]["axon"][1]["ip"]))
            ),
        )
    for label, path in (
        ("axon-tls-tx", "tx serve_axon_tls"),
        ("prometheus", "tx serve_prometheus"),
    ):
        match(
            endpoints,
            label,
            path,
            workers,
            path,
            "published service retains the requested port and IPv4 address",
            lambda s, b: (
                s["state"][1]["port"]
                == int(s["command"][s["command"].index("--port") + 1])
                and b["state"]["port"]
                == int(b["command"][b["command"].index("--port") + 1])
                and int.from_bytes(bytes(s["state"][1]["ip"]), "big")
                == b["state"]["ip"]
                == 3221225992
            ),
        )
    for verb, stock_source in (
        ("create", "shared-network-btcli"),
        ("new-hotkey", "workflow-policy-btcli"),
    ):
        path = "wallet " + verb
        match(
            fresh,
            path,
            path,
            stock_source,
            path,
            "created wallet exposes a public receiving or work address",
            lambda s, b, verb=verb: (
                len(s["result"]["address"])
                == len(b["publicColdkey" if verb == "create" else "publicHotkey"])
                == 48
            ),
        )
