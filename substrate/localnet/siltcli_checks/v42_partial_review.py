"""Build the follow-up index from private v42 receipts and the original dispatch inventory."""

import json
from pathlib import Path

BASE = Path(__file__).resolve().parents[1] / "parity_catalog"


def read(name):
    return json.loads((BASE / name).read_text())


def verify_final_controls(silt, stock):
    for label in (
        "trim-yuma",
        "first-null-batch",
        "second-null-batch",
        "set-minimum",
        "lower-global-to-one",
        "start-delay",
    ):
        assert stock[label]["success"] and "Ok" in stock[label]["inner"]
    for label in (
        "min-equals-population",
        "below-floor",
        "batch-in-yuma",
        "oversized-direct-null",
        "max-zero",
        "max-seventeen",
        "above-new-limit",
    ):
        assert "Err" in stock[label]["inner"]
    for label in (
        "foreign-minimum",
        "foreign-trim",
        "foreign-null-trim",
        "foreign-max-mechanisms",
        "foreign-start-delay",
    ):
        assert not stock[label]["success"] and stock[label]["reason"]["name"] == "BadOrigin"
    for label in (
        "occupied-shrink",
        "null-occupied-shrink",
        "full-roster",
        "zero-capacity",
        "foreign-capacity",
        "nine-mechanisms",
        "foreign-mechanisms",
        "retired-lane-grade",
        "foreign-start",
        "duplicate-start",
    ):
        assert silt[label]["before"] == silt[label]["after"] and silt[label]["reason"]
    trimmed = stock["trim-yuma"]
    removed = [
        w
        for w, old in trimmed["before"]["uids"].items()
        if old is not None and trimmed["after"]["uids"][w] is None
    ]
    assert len(removed) == 1 and trimmed["after"]["uids"]["owner"] == 0
    assert trimmed["after"]["stake"][removed[0]] >= trimmed["before"]["stake"][removed[0]] > 0
    assert [u for b in stock["enroll-null-fixture"]["batches"] for u in b["uids"]] == list(range(2, 67))
    for label, old, new, target in (
        ("first-null-batch", 67, 3, 2),
        ("second-null-batch", 3, 2, None),
        ("finished-null-batch", 2, 2, None),
    ):
        row = stock[label]
        evt = next(e["fields"] for e in row["events"] if e["name"] == "NullUidsPruningProgress")
        assert (
            row["before"]["count"],
            row["after"]["count"],
            row["after"]["target"],
        ) == (old, new, target)
        assert (evt["removed"], evt["remaining"], evt["target"]) == (old - new, new, 2)
    assert stock["set-minimum"]["after"]["minimum"] == 2
    assert stock["max-sixteen"]["after"]["maximum"] == 16
    assert stock["lower-global-to-one"]["after"] == dict(maximum=1, count=2, split=[32768, 32767])
    assert stock["retire-second"]["after"] == dict(maximum=1, count=1, split=None)
    retired = silt["voluntary-retirement"]["state"]
    assert [r["uid"] for r in retired["before"]["roster"]["seats"]] == [0, 1]
    assert retired["after"]["roster"]["seats"] == retired["before"]["roster"]["seats"][:1]
    initial = silt["stake-on-miner"]["state"]["after"]
    assert int(initial["shares"]) > 0
    for state in (
        retired["before"],
        retired["after"],
        silt["vacant-shrink"]["state"]["after"],
    ):
        assert all(state["stake"][k] == initial[k] for k in ("shares", "deposited", "withdrawn"))
    assert silt["switch-null"]["state"]["mode"] == "Null"
    assert silt["vacant-shrink"]["state"]["after"]["roster"]["policy"]["capacity"] == 1
    assert len(silt["eight-mechanisms"]["state"]["effective"]["split"]) == 8
    assert silt["retire-seven-mechanisms"]["state"]["effective"]["split"] == [65535]
    assert silt["retired-lane-grade"]["after"] is None
    boundary = stock["activation-boundary"]
    assert [r["height"] - boundary["eligible"] for r in boundary["owner"]] == [-1, 0, 1]
    assert [r["apply"] == "0x0000" for r in boundary["owner"]] == [False, True, True]
    assert boundary["foreign"]["apply"] != "0x0000"
    assert (stock["start-delay"]["before"], stock["start-delay"]["after"]) == (0, 36)
    assert stock["owner-start"]["after"]["first"] == stock["owner-start"]["height"] + 1
    active = silt["owner-start"]
    assert active["state"]["atRegistration"]["earliest_start_block"] == silt["create"]["height"]
    assert active["state"]["after"]["first_emission_block"] == active["height"] + 1


def build():
    baseline = [json.loads(line) for line in (BASE / "silt42-vs-local499.jsonl").read_text().splitlines()]
    silt = read("silt42-partials-siltcli.json")
    custody = read("silt42-partials-operator.json")
    reference = read("silt42-partials-btcli.json")
    sweep = read("silt42-balances-siltcli.json")
    stock_sweep = read("silt42-balances-btcli.json")
    admission = read("silt42-admission-siltcli.json")
    stock_admission = read("silt42-admission-btcli.json")
    children = read("silt42-child-controls-siltcli.json")
    stock_children = read("silt42-child-controls-btcli.json")
    stock_signed_children = read("silt42-child-controls-signed.json")
    final_controls = read("silt42-final-controls-siltcli.json")
    stock_final = read("silt42-final-controls-btcli.json")
    original = read("silt42-siltcli-receipts.json")
    for capture in (silt, custody, sweep, admission, children, final_controls):
        assert (
            capture["runtime"],
            capture["quorum"],
            capture["verifiedBySdkNodes"],
        ) == (42, "3/4", 4)
        assert capture["wasmSha256"] == original["wasmSha256"]
    stock_runs = [
        *reference.values(),
        stock_sweep,
        stock_admission,
        stock_children,
        stock_signed_children,
        stock_final,
    ]
    assert {r["spec"] for r in stock_runs} == {499}
    assert {r["runtimeCodeHash"] for r in stock_runs} == {
        read("silt42-btcli-receipts.json")["runtimeCodeHash"]
    }
    assert len({r["genesis"] for r in reference.values()}) == 1
    b = {label: row for section in reference.values() for label, row in section["cases"].items()}
    s = silt["commands"]
    c = custody["commands"]

    def checked(label):
        row = c[label]
        return row.get("state", row.get("after"))

    assert (
        checked("operator-activate-work-key")["active"]["uid"] == checked("operator-offer")["active"]["uid"]
    )
    assert (
        checked("operator-activate-work-key")["active"]["account"]
        == checked("operator-offer")["active"]["account"]
    )
    assert (
        checked("operator-activate-work-key")["active"]["hotkey"]
        != checked("operator-offer")["active"]["hotkey"]
    )
    assert checked("operator-accept")["active"] is None
    assert b["swap-complete"]["after"]["oldFree"] == 0
    assert b["swap-complete"]["before"]["subnetOwner"] != b["swap-complete"]["after"]["subnetOwner"]
    completed = b["swap-complete"]
    prev, final = completed["before"], completed["after"]
    assert prev["oldFree"] + prev["newFree"] - completed["feeRao"] == final["newFree"]
    assert prev["hotkeyOwner"] == prev["subnetOwner"] and final["hotkeyOwner"] == final["subnetOwner"]
    for label, code in (
        ("execute-too-early", "0x42000000"),
        ("wrong-destination", "0x44000000"),
    ):
        row = b[label]
        assert row["feeRao"] > 0 and not row["success"]
        assert any(
            e["name"] == "ExtrinsicFailed"
            and e["fields"]["dispatch_error"] == {"Module": {"index": 7, "error": code}}
            for e in row["events"]
        )
        assert all(
            row["before"][k] == row["after"][k]
            for k in (
                "announcement",
                "reserved",
                "subnetOwner",
                "hotkeyOwner",
                "newFree",
            )
        )
    for label, success_event in (
        ("set-mixed", "WeightsSet"),
        ("commit-mixed", "WeightsCommitted"),
    ):
        events = [event["name"] for event in b[label]["events"]]
        assert events.count(success_event) == 2 and events.count("BatchWeightItemFailed") == 1
    for label in ("set-length-mismatch-runtime", "reveal-bad-second-runtime"):
        row = b[label]
        assert row["before"] == row["after"] and row["nonceDelta"] == 0 and row["feeRao"] == 0
    assert len(b["reveal-bad-second-runtime"]["after"]["commits"]) == 2
    assert b["reveal-corrected"]["after"]["commits"] == []
    assert len(s["reveal-bad-second"]["after"]) == 1 and s["reveal-corrected"]["state"] == []
    for label in (
        "wrong-successor",
        "accept-after-cancel",
        "accept-stale-offer",
        "duplicate-accept",
    ):
        assert s[label]["before"] == s[label]["after"] and "reason" in s[label]
    rules = {}

    observations = dict(
        stock=b,
        operator=c,
        silt=s,
        stockBalances=stock_sweep["cases"],
        siltBalances=sweep["commands"],
        stockAdmission=stock_admission["cases"],
        siltAdmission=admission["commands"],
        stockChildren=stock_children["cases"],
        stockChildSignatures=stock_signed_children["cases"],
        siltChildren=children["commands"],
        stockFinal=stock_final["cases"],
        siltFinal=final_controls["commands"],
    )

    def add(
        call,
        source,
        stock,
        private,
        explanation,
        status="tested difference",
        reference_source="stock",
    ):
        for section, names in ((reference_source, stock), (source, private)):
            assert all(name in observations[section] for name in names), (
                call,
                section,
                names,
            )
        stock_rows = observations[reference_source]
        assert any(
            call == frame["call"] for label in stock for frame in stock_rows[label].get("dispatch", [])
        ), call
        rules[call] = dict(
            status=status,
            **{reference_source: stock, source: private},
            outcome=explanation,
        )

    verify_final_controls(final_controls["commands"], stock_final["cases"])
    for method, upstream, private, why in (
        (
            "trim_to_max_allowed_uids",
            ["trim-yuma", "below-floor", "oversized-direct-null", "foreign-trim"],
            ["occupied-shrink", "voluntary-retirement", "vacant-shrink"],
            "Stock can evict occupied UIDs while preserving the removed participant's stake. Silt lowers its ceiling only after every occupied UID fits.",
        ),
        (
            "trim_null_uids_batch",
            [
                "batch-in-yuma",
                "first-null-batch",
                "second-null-batch",
                "finished-null-batch",
                "foreign-null-trim",
            ],
            [
                "switch-null",
                "null-occupied-shrink",
                "voluntary-retirement",
                "vacant-shrink",
            ],
            "Stock Null pruned 64 UIDs and then one to the same target. Silt refused to evict its occupied UID in Null mode.",
        ),
        (
            "set_min_allowed_uids",
            ["min-equals-population", "set-minimum", "below-floor", "foreign-minimum"],
            [
                "capacity-two",
                "occupied-shrink",
                "full-roster",
                "foreign-capacity",
                "zero-capacity",
                "vacant-shrink",
            ],
            "Stock root can set a per-subnet floor below population. Silt has an owner-set ceiling, a positive lower bound and a rule protecting occupied UIDs.",
        ),
        (
            "set_max_mechanism_count",
            [
                "max-zero",
                "max-sixteen",
                "max-seventeen",
                "lower-global-to-one",
                "above-new-limit",
                "retire-second",
                "foreign-max-mechanisms",
            ],
            [
                "eight-mechanisms",
                "nine-mechanisms",
                "foreign-mechanisms",
                "eighth-lane-settled",
                "retire-seven-mechanisms",
                "retired-lane-grade",
            ],
            "Lowering the stock global maximum preserved the existing two lanes until a subnet change. Silt has a fixed maximum of eight and schedules per-subnet changes at settlement.",
        ),
        (
            "set_start_call_delay",
            [
                "start-delay",
                "activation-boundary",
                "owner-start",
                "duplicate-start",
                "foreign-start-delay",
            ],
            ["create", "owner-start", "foreign-start", "duplicate-start"],
            "Stock root changed the global delay from zero to 36 blocks. Silt v42 has a fixed zero-block delay. Both owners started emissions for the next block.",
        ),
    ):
        add(
            "AdminUtils.sudo_" + method,
            "siltFinal",
            upstream,
            private,
            why,
            reference_source="stockFinal",
        )

    sc, bc = children["commands"], stock_children["cases"]
    first, replacement, effective = (bc[k] for k in ("allocate-60", "replace-25", "allocation-effective"))
    assert (
        first["after"]["pending"]
        == replacement["before"]["pending"]
        == bc["shorten-pending-delay"]["after"]["pending"]
    )
    assert bc["early-replace"]["reason"] == "TxRateLimitExceeded"
    assert (
        replacement["after"]["pending"][0] == effective["after"]["active"]
        and not effective["before"]["active"]
    )
    assert (
        effective["height"] > replacement["height"] + 30
        and effective["height"] < first["after"]["pending"][1]
    )
    assert bc["root-opt-out-registration"]["after"]["children"] == []
    assert bc["root-opt-in-registration"]["after"]["children"] == [
        [2**64 - 1, stock_children["accounts"]["owner"]["hot"]]
    ]
    assert bc["foreign-subnet-floor"]["reason"] == bc["foreign-network-control"]["reason"] == "BadOrigin"
    for label, allowed in (
        ("list-throttle", [False, True, True]),
        ("child-take-throttle", [False, True, True]),
        ("delegate-throttle", [False, False, True]),
    ):
        clock = bc[label + "-boundary"]
        assert [s["apply"] == "0x0000" for s in clock["samples"]] == allowed
        assert [s["height"] - clock["changedAt"] - clock["boundaryOffset"] for s in clock["samples"]] == [
            -1,
            0,
            1,
        ]
    for key in (
        "early-child-increase",
        "early-commission-increase",
        "foreign-child-take",
    ):
        assert bc[key]["before"] == bc[key]["after"] and bc[key]["feeRao"] > 0 and not bc[key]["success"]
    for key in ("foreign-commission", "commission-below-min", "commission-above-max"):
        direct = stock_signed_children["cases"][key]
        assert (
            bc[key]["observation"] == "stock client refusal without nonce consumption"
            and bc[key]["feeRao"] == 0
        )
        assert direct["apply"] != "0x0000" and direct["before"]["pending"] == direct["after"]["pending"]
        assert direct["before"]["take"] == direct["after"]["take"]
    for label in (
        "foreign-allocation",
        "duplicate-allocation",
        "overallocated",
        "six-children",
        "self-delegation",
        "foreign-child-take",
        "foreign-commission",
        "high-commission",
        "early-commission-increase",
    ):
        assert sc[label]["before"] == sc[label]["after"] and sc[label]["reason"]
    sf = sc["allocation-effective"]
    assert sf["after"]["commission"]["take"] == 0
    assert sf["cliRead"]["active"] == sf["after"]["parent"]["active"]
    assert (
        sf["after"]["parent"]["active"]["children"]
        == sc["replace-25"]["state"]["after"]["parent"]["pending"]["children"]
    )
    assert sf["after"]["parent"]["active"] == sf["before"]["parent"]["pending"]
    assert sf["after"]["child"]["active"]["take"] == 6553 and sf["before"]["child"]["active"]["take"] == 0
    assert sf["before"]["parent"]["active"]["children"] == [] and sf["after"]["parent"]["pending"] is None
    assert sc["allocate-60"]["height"] < sc["replace-25"]["height"] < sf["height"]
    for method, upstream, silt_cases, note in (
        (
            "SubtensorModule.set_pending_childkey_cooldown",
            [
                "initial-cooldown",
                "shorten-pending-delay",
                "early-replace",
                "replace-25",
                "allocation-effective",
                "list-throttle-boundary",
            ],
            ["allocate-60", "replace-25", "allocation-effective"],
            "Stock replacement has a list throttle and a new ready height. Silt replaces the staged graph for its next settlement.",
        ),
        (
            "SubtensorModule.sudo_set_tx_childkey_take_rate_limit",
            [
                "child-take-rate",
                "early-child-increase",
                "child-increase-after-cooldown",
                "child-take-throttle-boundary",
            ],
            [
                "child-take-100",
                "child-take-decrease",
                "child-take-increase",
                "allocation-effective",
            ],
            "Stock applies a child take immediately and rate-limits increases. Silt stages multiple changes within an epoch.",
        ),
        (
            "SubtensorModule.sudo_set_min_childkey_take",
            ["child-min", "below-global-floor", "below-subnet-floor"],
            ["child-take-decrease", "foreign-child-take"],
            "Stock has a configurable global floor. Silt accepted a child take of zero.",
        ),
        (
            "SubtensorModule.sudo_set_max_childkey_take",
            ["child-max", "above-child-max", "child-at-max"],
            ["child-take-100", "child-take-decrease"],
            "Stock enforced the configured ceiling. Silt accepted the full u16 child take.",
        ),
        (
            "AdminUtils.sudo_set_min_childkey_take_per_subnet",
            [
                "subnet-floor",
                "foreign-subnet-floor",
                "below-subnet-floor",
                "child-at-floor",
            ],
            ["child-take-decrease", "foreign-child-take"],
            "The stock subnet owner can tighten the global minimum. Silt uses custody-authorized individual terms.",
        ),
        (
            "SubtensorModule.set_auto_parent_delegation_enabled",
            [
                "foreign-auto",
                "auto-off",
                "auto-on",
                "root-opt-in-registration",
                "root-opt-out-registration",
            ],
            ["register-child", "allocate-60"],
            "Stock root admission can automatically delegate to subnet owners. The Silt SCP subnet began with an empty child list and used explicit custody-signed allocation.",
        ),
        (
            "AdminUtils.sudo_set_default_take",
            ["delegate-max", "commission-above-max", "commission-at-ceiling"],
            ["high-commission", "commission-ceiling"],
            "The stock setter updated MaxDelegateTake. Silt used its fixed 11796 ceiling.",
        ),
        (
            "AdminUtils.sudo_set_min_delegate_take",
            ["delegate-min", "commission-below-min", "commission-at-floor"],
            ["commission-lowered", "foreign-commission"],
            "Stock enforced its configured minimum. A Silt custody signature lowered validator commission to zero.",
        ),
        (
            "AdminUtils.sudo_set_tx_delegate_take_rate_limit",
            [
                "delegate-rate",
                "early-commission-increase",
                "commission-at-ceiling",
                "delegate-throttle-boundary",
            ],
            ["commission-lowered", "early-commission-increase"],
            "Stock accepted a rise after its configured cooldown. Silt enforces a fixed 864000-block increase interval.",
        ),
    ):
        add(
            method,
            "siltChildren",
            upstream,
            silt_cases,
            note,
            reference_source="stockChildren",
        )

    sa, ba = admission["commands"], stock_admission["cases"]
    for label, change in (
        ("fee-price-fell", "lower-price"),
        ("fee-price-changed", "raise-price"),
        ("pow-rule-changed", "raise-work"),
    ):
        row = sa[label]
        assert row["signedHeight"] < sa[change]["height"] < row["height"]
        assert row["dispatchError"] == "current epoch subnet version required"
    for label in (
        "fee-price-fell",
        "fee-price-changed",
        "fee-over-cap",
        "pow-rule-changed",
        "wrong-pow",
        "capacity-full",
    ):
        row = sa[label]
        before, after = row["before"], row["after"]
        assert before["member"] is after["member"] is None and before["size"] == after["size"]
        assert before["payer"]["free"] - after["payer"]["free"] == row["feeGrains"] == 100_000
        assert before["owner"] == after["owner"] and before["payer"]["nonce"] + 1 == after["payer"]["nonce"]
    for label, charge in (("fee-register", 30_000_000), ("pow-register", 0)):
        row = sa[label]["state"]
        assert row["before"]["member"] is None and row["after"]["member"]["uid"] is not None
        assert row["after"]["owner"]["free"] - row["before"]["owner"]["free"] == charge
        assert row["before"]["payer"]["free"] - row["after"]["payer"]["free"] == charge + 100_000
    for label in ("price-rise", "gate-off", "cheaper", "block-cap"):
        row = ba[label]
        assert row["previewApply"] == "0x0000" and row["signedHeight"] < row["changeHeight"] < row["height"]
    assert ba["price-rise"]["reason"] == "RegistrationPriceLimitExceeded"
    assert ba["gate-off"]["reason"] == "SubNetRegistrationDisabled"
    assert 0 < ba["cheaper"]["admissionChargeRao"] <= 250_000_000 < ba["cheaper"]["signedState"]["burn"]
    assert ba["block-cap"]["success"] and ba["block-cap"]["before"]["maxPerBlock"] == 0
    for label in ("pow-zero-cap", "pow-gate-disabled", "pow-harder", "expired-proof"):
        row = ba[label]
        assert (
            row["previewApply"] == "0x0000"
            and row["observation"] == "node admission refusal"
            and row["feeRao"] == 0
        )
        assert all(row["before"][k] == row["after"][k] for k in ("uid", "size", "nonce", "free"))
        if label != "expired-proof":
            assert 0 < row["proofAgeAtRuleChange"] <= 5 and row["applyAtRuleChange"] != "0x0000"
    for label in ("stock-fee-register", "stock-pow-register"):
        assert ba[label]["before"]["uid"] is None and ba[label]["after"]["uid"] is not None
    assert ba["stock-pow-register"]["feeRao"] == ba["stock-pow-register"]["totalDebitRao"] == 0
    baseline_window = ba["decay-baseline"]
    for field in (
        "adjustment_interval",
        "adjustment_alpha",
        "target_registrations_per_interval",
    ):
        row = ba["decay-" + field]
        assert (
            row["difficulty"] == baseline_window["difficulty"]
            and row["halfLife"] == baseline_window["halfLife"]
        )
        assert [k for k in row["settings"] if row["settings"][k] != baseline_window["settings"][k]] == [
            field
        ]
    for label in ("cheaper", "stock-pow-register"):
        assert ba[label]["before"]["targetPerInterval"] == 0 and ba[label]["after"]["uid"] is not None
    for field, stock, private, note in (
        (
            "min_difficulty",
            ["min_difficulty", "pow-harder"],
            ["raise-work", "pow-rule-changed"],
            "A higher stock floor invalidated a still-fresh proof. Silt signs the version of the owner's explicit bit target.",
        ),
        (
            "max_difficulty",
            ["max_difficulty", "pow-harder"],
            ["raise-work", "pow-register"],
            "Stock stores a separate upper bound. Silt specifies one bit target per policy version.",
        ),
        (
            "difficulty",
            ["difficulty", "pow-harder", "stock-pow-register"],
            ["wrong-pow", "pow-register"],
            "Stock maintains a current numeric difficulty. Silt verifies leading zero bits under the signed policy.",
        ),
        (
            "min_burn",
            ["min_burn", "raise-fee-floor", "price-rise"],
            ["fee-price-changed", "fee-over-cap"],
            "Stock enforces the signed maximum against the new burn. A Silt fee change also requires signing the new policy version.",
        ),
        (
            "max_burn",
            ["max_burn", "reduce-fee-ceiling", "cheaper"],
            ["fee-price-fell", "fee-register"],
            "Stock used the reduced price for an existing signature. Silt required a new signature even for a reduction.",
        ),
        (
            "network_registration_allowed",
            ["fee-gate-off", "gate-off", "both-gates-off-refused"],
            ["fee-register", "pow-policy"],
            "Stock can switch paid registration off while PoW stays enabled. Silt selects one admission policy.",
        ),
        (
            "network_pow_registration_allowed",
            [
                "network_pow_registration_allowed",
                "pow-gate-disabled",
                "stock-pow-register",
            ],
            ["pow-policy", "pow-rule-changed", "pow-register"],
            "Stock has an independent PoW flag and refused to close both gates. Silt changes the subnet policy version when selecting PoW.",
        ),
        (
            "max_registrations_per_block",
            ["max_registrations_per_block", "block-cap", "pow-zero-cap"],
            ["pow-register", "capacity-full"],
            "Zero blocked stock PoW while a paid register_limit succeeded. The Silt gate bounded occupied slots across blocks.",
        ),
        (
            "adjustment_interval",
            [
                "adjustment_interval",
                "compare-adjustment_interval",
                "decay-baseline",
                "decay-adjustment_interval",
            ],
            ["fee-policy", "raise-price"],
            "Changing the stock interval from 31 to 1 reproduced the same eight-block difficulty curve. Silt's owner sets a fixed price or proof target.",
        ),
        (
            "adjustment_alpha",
            [
                "adjustment_alpha",
                "compare-adjustment_alpha",
                "decay-baseline",
                "decay-adjustment_alpha",
            ],
            ["fee-policy", "raise-work"],
            "Stock accepted maximum smoothing and reproduced the same eight-block difficulty curve. Silt admission has no matching smoothing field.",
        ),
        (
            "target_registrations_per_interval",
            [
                "target_registrations_per_interval",
                "compare-target_registrations_per_interval",
                "decay-target_registrations_per_interval",
                "cheaper",
                "stock-pow-register",
            ],
            ["pow-policy", "capacity-full"],
            "With the stock interval target at zero, both fee and PoW registration succeeded on the non-root subnet. Silt bounded occupied slots.",
        ),
    ):
        add(
            "AdminUtils.sudo_set_" + field,
            "siltAdmission",
            stock,
            private,
            note,
            reference_source="stockAdmission",
        )

    sil = sweep["commands"]
    bt = stock_sweep["cases"]
    drained = sil["drain-explicit-amount"]["state"]
    assert drained["after"]["sender"]["free"] == 0 and drained["after"]["sender"]["freeEntry"]
    assert drained["after"]["sender"]["nonce"] == drained["before"]["sender"]["nonce"] + 1
    assert (
        drained["after"]["recipient"]["free"] - drained["before"]["recipient"]["free"]
        == 10**9 - sil["drain-explicit-amount"]["feeGrains"]
    )
    failure = sil["one-over-spendable-node"]
    assert (
        failure["before"]["recipient"] == failure["after"]["recipient"] and failure["feeGrains"] == 100000
    )
    assert failure["after"]["sender"]["nonce"] == failure["before"]["sender"]["nonce"] + 1
    refused = sil["below-fee-node-refusal"]
    assert refused["before"] == refused["after"] and refused["feeGrains"] == 0
    for label, left in (
        ("wallet-default-sweep", stock_sweep["existentialDepositRao"]),
        ("allow-death-sweep", 0),
    ):
        row = bt[label]
        assert row["before"]["sender"]["free"] == 10**9 and row["after"]["sender"]["free"] == left
        assert row["after"]["sender"]["accountEntry"] == bool(left)
        assert (
            row["after"]["recipient"]["free"] - row["before"]["recipient"]["free"]
            == 10**9 - row["feeRao"] - left
        )
    assert bt["allow-death-sweep"]["after"]["sender"]["nonce"] == 0
    assert (
        sil["spend-after-refunding"]["state"]["before"]["sender"]["nonce"]
        == drained["after"]["sender"]["nonce"]
    )
    assert bt["spend-after-refunding"]["before"]["sender"]["nonce"] == 0
    for method, stock, private, why in (
        (
            "transfer_allow_death",
            [
                "explicit-leave-one-rao",
                "explicit-allow-death-boundary",
                "refund-dead-account",
                "new-recipient-below-deposit",
                "new-recipient-at-deposit",
            ],
            [
                "leave-one-grain",
                "drain-explicit-amount",
                "one-over-spendable-node",
                "below-fee-node-refusal",
                "spend-after-refunding",
            ],
            "Bittensor reaps a plain sender below its deposit and resets its nonce. Silt retains a zero balance entry and the advanced nonce.",
        ),
        (
            "transfer_all",
            [
                "wallet-default-sweep",
                "allow-death-sweep",
                "deposit-only-refused",
                "refund-after-sweep",
                "spend-after-refunding",
            ],
            ["drain-explicit-amount", "face-balance-refused", "spend-after-refunding"],
            "Stock sweeps resolve the amount at dispatch and optionally preserve the source. Silt sends an explicit amount sized against the finalized balance and fee.",
        ),
    ):
        add(
            "Balances." + method,
            "siltBalances",
            stock,
            private,
            why,
            reference_source="stockBalances",
        )

    for name, stock, private, why in (
        (
            "set",
            ["set-mixed", "set-length-mismatch", "set-length-mismatch-runtime"],
            ["set-first", "set-invalid", "set-after-failure"],
            "Mixed stock batch applies valid items in one inclusion. Silt finalizes each valid submission separately.",
        ),
        (
            "commit",
            ["commit-mixed"],
            ["commit-first", "commit-invalid", "commit-after-failure"],
            "Two commitments survive the invalid middle entry on both chains. Silt requires two successful inclusions.",
        ),
        (
            "reveal",
            ["reveal-bad-second", "reveal-bad-second-runtime", "reveal-corrected"],
            ["reveal-first", "reveal-bad-second", "reveal-corrected"],
            "Stock retains both commitments on a bad second opening. Silt has already consumed the first independently finalized opening.",
        ),
    ):
        add("SubtensorModule.batch_" + name + "_weights", "silt", stock, private, why)
    for method, label in (
        ("dispute_coldkey_swap", "dispute"),
        ("reset_coldkey_swap", "reset-unlock"),
        ("reset_coldkey_swap_keep_locked", "reset-keep-locked"),
        ("clear_coldkey_swap_announcement", "clear-announcement"),
        ("release_own_coldkey_swap_destination_reservation", "release-reservation"),
    ):
        add(
            "SubtensorModule." + method,
            "operator",
            [label, "execute-too-early", "wrong-destination", "swap-complete"],
            [
                "custody-offer",
                "custody-cancel",
                "accept-stale-offer",
                "accept-current-offer",
                "operator-offer",
                "operator-accept",
                "operator-activate-work-key",
            ],
            "Stock acts on the coldkey-wide swap and reservation. Silt's controllers can offer, cancel and accept individual roles.",
        )
    for timer in ("announcement", "reannouncement"):
        add(
            "AdminUtils.sudo_set_coldkey_swap_" + timer + "_delay",
            "silt",
            ["swap-" + timer + "-delay", "execute-too-early", "clear-announcement"],
            ["custody-offer", "accept-current-offer"],
            "Stock root sets a network-wide delay. Silt binds acceptance to the recipient, current controller and policy version.",
        )
    for name, field, note in (
        (
            "kappa",
            "kappa",
            "Stock requires root. The Silt subnet owner schedules the field.",
        ),
        (
            "activity_cutoff",
            "activity_cutoff",
            "The stock absolute setter writes legacy storage. Its epoch uses the tempo-scaled factor. Silt uses the configured block count.",
        ),
        (
            "bonds_moving_avg",
            "bonds_moving_average",
            "Both recorded the same raw parts-per-million value. Silt schedules activation at an epoch boundary.",
        ),
        (
            "bonds_penalty",
            "bonds_penalty",
            "Both recorded the same raw u16 value. Silt schedules activation at an epoch boundary.",
        ),
    ):
        assert s[name]["state"]["effective"][field] != s[name]["state"]["before"][field]
        if name != "activity_cutoff":
            assert s[name]["state"]["effective"][field] == b["setter-" + name]["after"]["stored"]
        add(
            "AdminUtils.sudo_set_" + field,
            "silt",
            ["setter-" + name],
            [name],
            note,
            "CLI setter exercised",
        )
    partial = [r for r in baseline if r["disposition"] == "partial semantics"]
    setters = [r for r in baseline if r["disposition"] == "runtime field only"]
    rows = [
        dict(
            call=r["call"],
            palletIndex=r["palletIndex"],
            index=r["index"],
            **rules.get(
                r["call"],
                dict(status="awaiting private comparison", outcome=r["detail"]),
            ),
        )
        for r in partial + setters
    ]
    assert (
        len(partial),
        len(setters),
        sum(r["call"] in rules for r in partial),
        len(rules),
    ) == (
        37,
        4,
        37,
        41,
    )
    return dict(
        originalPartial=37,
        testedPartial=sum(r["call"] in rules for r in partial),
        remainingPartial=sum(r["call"] not in rules for r in partial),
        originalMissingSetters=4,
        exercisedSetters=4,
        sources=dict(
            stock="silt42-partials-btcli.json",
            silt="silt42-partials-siltcli.json",
            operator="silt42-partials-operator.json",
            stockBalances="silt42-balances-btcli.json",
            siltBalances="silt42-balances-siltcli.json",
            stockAdmission="silt42-admission-btcli.json",
            siltAdmission="silt42-admission-siltcli.json",
            stockChildren="silt42-child-controls-btcli.json",
            stockChildSignatures="silt42-child-controls-signed.json",
            siltChildren="silt42-child-controls-siltcli.json",
            stockFinal="silt42-final-controls-btcli.json",
            siltFinal="silt42-final-controls-siltcli.json",
        ),
        rows=rows,
    )


if __name__ == "__main__":
    (BASE / "silt42-partial-review.json").write_text(json.dumps(build(), indent=2) + "\n")
