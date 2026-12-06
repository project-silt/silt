"""Finalized child-allocation and commission changes on the pinned local Subtensor runtime."""

import argparse
import json
import secrets
import tempfile
from pathlib import Path
from decimal import Decimal

from bittensor._transport.errors import ExtrinsicSubmissionRejected
from bittensor_delegated_payout import Reference
from bittensor_market_grade_edges import submit
from bittensor_reference import official_node, wait_until
from bittensor_v42_partials import observe, receipt

# Measured on the digest-pinned fast localnet. The boundary probe checks it independently.
LOCAL_LIST_INTERVAL = 15


def setup(ref):
    n = ref.once("create", lambda: ref.command("owner", "subnet", "create"))["data"]["netuid"]
    ref.n = n
    for name, method, params in (
        ("unfreeze", "admin_freeze_window", dict(window=0)),
        ("threshold", "stake_threshold", dict(min_stake=0)),
        ("subtoken", "subtoken_enabled", dict(netuid=n, subtoken_enabled=True)),
        ("tempo", "tempo", dict(netuid=n, tempo=15)),
    ):
        ref.on_chain(ref.config(name, "sudo_set_" + method, **params))
    for who in ("miner", "validator"):

        def enroll():
            tx = submit(
                ref,
                who,
                "SubtensorModule.register_limit",
                dict(netuid=n, hotkey=ref.hot(who), limit_price=100 * 10**9),
            )
            assert tx.get("success"), (who, tx)
            ref.on_chain(tx)
            assert ref.read("Uids", n, ref.hot(who), at=ref.height()) is not None
            return tx

        ref.once("register-" + who, enroll)
    ref.on_chain(ref.once("start", lambda: ref.net("owner", "sudo", "start")))
    return n


def exercise(ref, out, section):
    n = setup(ref)
    result = {k: ref.report[k] for k in ("genesis", "image", "spec", "runtimeCodeHash", "cli", "accounts")}
    result.update(netuid=n, cases={})
    if out.exists():
        result = json.loads(out.read_text())
        assert result["genesis"] == ref.genesis and result["netuid"] == n
    rows = result["cases"]

    def record(label, fn):
        if label not in rows:
            rows[label] = json.loads(json.dumps(fn()))
            out.write_text(json.dumps(result, indent=2) + "\n")
            print(label, flush=True)
        return rows[label]

    if section == "signed-negative":
        return signed_negatives(ref, n, record)

    if section == "all":
        flows(ref, n, record)
    if section in ("all", "auto"):
        auto_parent(ref, n, record)
    if section in ("all", "limits"):
        hot = ref.hot("validator")
        signers = [
            key.ss58_address for pair in ref.keys.values() for key in pair if key.ss58_address != hot
        ]
        for label, links, error in (
            ("self-delegation", [[1, hot]], "InvalidChild"),
            ("six-children", [[1, key] for key in signers[:6]], "TooManyChildren"),
        ):

            def attempt():
                prior = ref.height()
                call = "SubtensorModule.set_children"
                tx = submit(ref, "validator", call, dict(netuid=n, hotkey=hot, children=links))
                row = observe(ref, tx, prior, ref.keys["validator"][0].ss58_address, call)
                assert not row["success"] and tx["error"]["name"] == error, (label, tx)
                h = row["height"]
                row.update(
                    reason=error,
                    before=ref.read("ChildKeys", hot, n, at=h - 1),
                    after=ref.read("ChildKeys", hot, n, at=h),
                )
                assert row["before"] == row["after"]
                return row

            record(label, attempt)
    if section in ("all", "boundaries"):
        wait_until(
            ref.height,
            lambda h: h >= rows["replace-25"]["height"] + LOCAL_LIST_INTERVAL,
            "separate list-throttle measurement",
            180,
        )
        for anchor, who, method, args in (
            (
                "measure-list",
                "owner",
                "set_children",
                dict(netuid=n, hotkey=ref.hot("owner"), children=[[2**63 - 1, ref.hot("miner")]]),
            ),
            (
                "measure-child",
                "miner",
                "set_childkey_take",
                dict(netuid=n, hotkey=ref.hot("miner"), take=500),
            ),
            (
                "measure-delegate",
                "miner",
                "increase_take"
                if ref.read("Delegates", ref.hot("miner"), at=ref.height()) < 600
                else "decrease_take",
                dict(hotkey=ref.hot("miner"), take=600),
            ),
        ):

            def anchor_call():
                row = receipt(ref, submit(ref, who, "SubtensorModule." + method, args))
                assert row["success"], row
                return row

            record(anchor, anchor_call)
        for label, anchor, delay, who, method, args, expected in (
            (
                "list-throttle",
                "measure-list",
                None,
                "owner",
                "set_children",
                dict(netuid=n, hotkey=ref.hot("owner"), children=[[123, ref.hot("miner")]]),
                [False, True, True],
            ),
            (
                "child-take-throttle",
                "measure-child",
                100,
                "miner",
                "set_childkey_take",
                dict(netuid=n, hotkey=ref.hot("miner"), take=501),
                [False, True, True],
            ),
            (
                "delegate-throttle",
                "measure-delegate",
                90,
                "miner",
                "increase_take",
                dict(hotkey=ref.hot("miner"), take=9000),
                [False, False, True],
            ),
        ):

            def check():
                ref.st.connect()
                raw = ref.st._client._substrate.raw
                start = rows[anchor]["height"]
                wallet = ref.keys[who][0]
                call = ref.st._call(raw.compose_call("SubtensorModule", method, args))

                def sample(h):
                    b = ref.rpc("chain_getBlockHash", h)
                    nonce = ref.st.query(("System", "Account"), [wallet.ss58_address], block=h)["nonce"]
                    signed = ref.st._call(
                        raw.sign_without_nonce_tracking(
                            call, wallet, nonce=nonce, era={"current": h - 2, "period": 256}
                        )
                    )
                    result = ref.rpc("state_call", "BlockBuilder_apply_extrinsic", signed.data_hex, b)
                    return dict(height=h, hash=b, nonce=nonce, apply=result)

                if delay is None:
                    hi = wait_until(
                        ref.height,
                        lambda h: sample(h)["apply"] == "0x0000",
                        "first eligible list update",
                        180,
                    )
                    lo = start
                    while lo < hi:
                        mid = (lo + hi) // 2
                        if sample(mid)["apply"] == "0x0000":
                            hi = mid
                        else:
                            lo = mid + 1
                    boundary = lo
                    assert boundary - start == LOCAL_LIST_INTERVAL
                else:
                    boundary = start + delay
                wait_until(
                    ref.height, lambda height: height >= boundary + 1, "finalized cooldown boundary", 180
                )
                samples = [sample(h) for h in range(boundary - 1, boundary + 2)]
                assert [s["apply"] == "0x0000" for s in samples] == expected, (label, samples)
                assert all(s["apply"] == "0x0000" or s["apply"].startswith("0x00010307") for s in samples)
                return dict(
                    changedAt=start,
                    configuredBlocks=delay,
                    boundaryOffset=boundary - start,
                    samples=samples,
                )

            record(label + "-boundary", check)


def auto_parent(ref, n, record):
    owner = ref.hot("owner")
    for who, enabled in (("miner", False), ("validator", True)):
        hot = ref.hot(who)

        def state(h):
            return dict(
                rootUid=ref.read("Uids", 0, hot, at=h),
                enabled=ref.read("AutoParentDelegationEnabled", hot, at=h),
                children=ref.read("ChildKeys", hot, n, at=h),
            )

        def snapshot(name, params):
            method = "SubtensorModule." + name
            tx = submit(ref, who, method, params)
            row = receipt(ref, tx)
            assert row["success"] and any(f["call"] == method for f in row["dispatch"])
            h = row["height"]
            row.update(signer=who, before=state(h - 1), after=state(h))
            return row

        prefix = "root-opt-in" if enabled else "root-opt-out"
        opt = record(
            prefix,
            lambda: snapshot("set_auto_parent_delegation_enabled", dict(hotkey=hot, enabled=enabled)),
        )
        assert opt["after"]["enabled"] == enabled and not opt["after"]["children"]
        row = record(prefix + "-registration", lambda: snapshot("root_register", dict(hotkey=hot)))
        assert row["before"]["rootUid"] is None and row["after"]["rootUid"] is not None
        assert row["after"]["children"] == ([[2**64 - 1, owner]] if enabled else [])


def signed_negatives(ref, n, record):
    """Submit the cases the stock CLI stopped locally, using disposable fixture keys."""
    parent, child = ref.hot("owner"), ref.hot("miner")
    for label, method, args in (
        ("delay", "SubtensorModule.set_pending_childkey_cooldown", dict(cooldown=300)),
        ("min", "AdminUtils.sudo_set_min_delegate_take", dict(take=300)),
        ("max", "AdminUtils.sudo_set_default_take", dict(default_take=9000)),
    ):

        def admin():
            row = receipt(ref, ref.raw("owner", method, args, hot=False, sudo=True))
            assert any(e["name"] == "Sudid" and "Ok" in e["fields"]["sudo_result"] for e in row["events"])
            return row

        record(label, admin)
    record(
        "pending-list",
        lambda: receipt(
            ref,
            submit(
                ref,
                "owner",
                "SubtensorModule.set_children",
                dict(netuid=n, hotkey=parent, children=[[2**63, child]]),
            ),
        ),
    )
    ref.st.connect()
    raw = ref.st._client._substrate.raw
    for label, who, method, take, why in (
        ("foreign-commission", "validator", "decrease_take", 1200, "NonAssociatedColdKey"),
        ("commission-below-min", "miner", "decrease_take", 299, "DelegateTakeTooLow"),
        ("commission-above-max", "miner", "increase_take", 9001, "DelegateTakeTooHigh"),
    ):

        def capture():
            wallet = ref.keys[who][0]

            def state(at):
                a = ref.st.query(("System", "Account"), [wallet.ss58_address], block=at)
                return dict(
                    nonce=a["nonce"],
                    free=a["data"]["free"],
                    take=ref.read("Delegates", child, at=at),
                    pending=ref.read("PendingChildKeys", n, parent, at=at),
                )

            b = ref.rpc("chain_getBlockHash")
            h = int(ref.rpc("chain_getHeader", b)["number"], 16)
            before = state(h)
            assert before["pending"][0]
            call = ref.st._call(raw.compose_call("SubtensorModule", method, dict(hotkey=child, take=take)))
            signed = ref.st._call(
                raw.sign_without_nonce_tracking(
                    call, wallet, nonce=before["nonce"], era={"current": h - 1, "period": 256}
                )
            )
            apply = ref.rpc("state_call", "BlockBuilder_apply_extrinsic", signed.data_hex, b)
            assert apply != "0x0000"
            try:
                finalized = ref.st._call(raw.submit_extrinsic(signed, wait_for_finalization=True))
            except ExtrinsicSubmissionRejected as e:
                end = wait_until(ref.height, lambda tip: tip >= h + 2, "finalized pool refusal")
                row = dict(
                    observation="node refusal",
                    reason=str(e),
                    feeRao=0,
                    height=end,
                    hash=ref.rpc("chain_getBlockHash", end),
                )
                after = state(end)
                assert before == after
            else:
                assert (
                    finalized.finalized
                    and not finalized.is_success
                    and finalized.error_message["name"] == why
                )
                end = finalized.block_number
                row = receipt(
                    ref,
                    dict(
                        block_hash=finalized.block_hash,
                        extrinsic_id=f"{end}-{finalized.extrinsic_idx:04}",
                        success=False,
                        fee_tao=str(Decimal(finalized.total_fee_amount) / 10**9),
                    ),
                )
                row.update(observation="finalized dispatch failure", reason=why)
                before, after = state(end - 1), state(end)
                assert (
                    after["nonce"] == before["nonce"] + 1
                    and before["free"] - after["free"] == row["feeRao"]
                )
            assert before["pending"] == after["pending"] and before["take"] == after["take"]
            row.update(
                before=before, after=after, signer=who, apply=apply, extrinsicHash=signed.extrinsic_hash
            )
            return row

        record(label, capture)


def flows(ref, n, record):
    parent, child, other = (ref.hot(w) for w in ("owner", "miner", "validator"))
    scale = 2**64 - 1

    def family(h):
        state = dict(
            active=ref.read("ChildKeys", parent, n, at=h),
            pending=ref.read("PendingChildKeys", n, parent, at=h),
            parents=ref.read("ParentKeys", child, n, at=h),
            childTake=ref.read("ChildkeyTake", child, n, at=h),
            delegateTake=ref.read("Delegates", child, at=h),
            auto=ref.read("AutoParentDelegationEnabled", parent, at=h),
        )
        return json.loads(json.dumps(state))

    def case(label, who, call, send, success=True, privileged=False, setting=None):
        def capture():
            h0 = ref.height()
            tx = send()
            row = (
                receipt(ref, {**tx, "success": True})
                if privileged
                else observe(ref, tx, h0, ref.keys[who][0].ss58_address, call)
            )
            h = row["height"]
            if privileged:
                inner = next(e["fields"]["sudo_result"] for e in row["events"] if e["name"] == "Sudid")
                row["inner"] = inner
                assert ("Ok" in inner) == success, (label, inner)
            else:
                assert row["success"] == success, (label, tx)
            row.update(
                signer=who,
                call=call,
                before=family(h - 1),
                after=family(h),
                reason=(tx.get("error") or {}).get("name", row.get("directError")),
            )
            if setting:
                name, params, value = setting
                row.update(
                    storage=name,
                    priorValue=ref.read(name, *params, at=h - 1),
                    value=ref.read(name, *params, at=h),
                )
                assert row["value"] == (value if success else row["priorValue"]), (label, row)
            if row.get("dispatch"):
                assert call in [x["call"] for x in row["dispatch"]]
            return row

        return record(label, capture)

    def admin(label, method, args, storage, value, indices=(), who="owner", sudo=True, ok=True):
        return case(
            label,
            who,
            method,
            lambda: ref.raw(who, method, args, hot=False, sudo=sudo, ok=None),
            ok,
            sudo,
            (storage, indices, value),
        )

    def direct(label, who, method, args, ok=True):
        call = "SubtensorModule." + method
        return case(label, who, call, lambda: submit(ref, who, call, args), ok)

    def allocated(label, links, who="owner", ok=True):
        call = "SubtensorModule.set_children"
        return case(
            label,
            who,
            call,
            lambda: ref.net(
                who, "stake", "child", "set", "--hotkey", parent, "--children", json.dumps(links), ok=None
            ),
            ok,
        )

    def child_take(label, value, who="miner", ok=True):
        return case(
            label,
            who,
            "SubtensorModule.set_childkey_take",
            lambda: ref.net(who, "stake", "child", "take", "--hotkey", child, "--take", value, ok=None),
            ok,
        )

    def commission(label, method, value, who="miner", ok=True):
        return direct(label, who, method, dict(hotkey=child, take=value), ok)

    sub = "SubtensorModule."
    adm = "AdminUtils."
    admin(
        "foreign-network-control",
        sub + "set_pending_childkey_cooldown",
        dict(cooldown=1),
        "PendingChildKeyCooldown",
        1,
        who="miner",
        sudo=False,
        ok=False,
    )
    admin(
        "initial-cooldown",
        sub + "set_pending_childkey_cooldown",
        dict(cooldown=2000),
        "PendingChildKeyCooldown",
        2000,
    )
    admin(
        "child-take-rate",
        sub + "sudo_set_tx_childkey_take_rate_limit",
        dict(tx_rate_limit=100),
        "TxChildkeyTakeRateLimit",
        100,
    )
    admin("child-min", sub + "sudo_set_min_childkey_take", dict(take=100), "MinChildkeyTake", 100)
    admin("child-max", sub + "sudo_set_max_childkey_take", dict(take=8000), "MaxChildkeyTake", 8000)
    admin(
        "subnet-floor",
        adm + "sudo_set_min_childkey_take_per_subnet",
        dict(netuid=n, take=500),
        "MinChildkeyTakePerSubnet",
        500,
        (n,),
        sudo=False,
    )
    admin(
        "foreign-subnet-floor",
        adm + "sudo_set_min_childkey_take_per_subnet",
        dict(netuid=n, take=501),
        "MinChildkeyTakePerSubnet",
        501,
        (n,),
        who="miner",
        sudo=False,
        ok=False,
    )
    admin(
        "below-global-floor",
        adm + "sudo_set_min_childkey_take_per_subnet",
        dict(netuid=n, take=99),
        "MinChildkeyTakePerSubnet",
        99,
        (n,),
        ok=False,
    )
    admin("delegate-max", adm + "sudo_set_default_take", dict(default_take=9000), "MaxDelegateTake", 9000)
    admin("delegate-min", adm + "sudo_set_min_delegate_take", dict(take=300), "MinDelegateTake", 300)
    admin(
        "delegate-rate",
        adm + "sudo_set_tx_delegate_take_rate_limit",
        dict(tx_rate_limit=90),
        "TxDelegateTakeRateLimit",
        90,
    )
    # Run input checks before the first valid write so the independent list throttle cannot mask them.
    direct(
        "wrong-parent", "miner", "set_children", dict(hotkey=parent, netuid=n, children=[[1, child]]), False
    )
    direct(
        "duplicate-child",
        "owner",
        "set_children",
        dict(hotkey=parent, netuid=n, children=[[1, child], [1, child]]),
        False,
    )
    direct(
        "overflow-allocation",
        "owner",
        "set_children",
        dict(hotkey=parent, netuid=n, children=[[scale, child], [1, other]]),
        False,
    )
    first = allocated("allocate-60", [[scale * 60 // 100, child]])
    start = first["height"]
    assert first["after"]["pending"][1] == start + 2000
    replacement = [[scale // 4, child]]
    early = allocated("early-replace", replacement, ok=False)
    assert early["after"]["pending"] == first["after"]["pending"]
    child_take("foreign-child-take", 2000, "validator", False)
    child_take("below-subnet-floor", 499, ok=False)
    child_take("above-child-max", 8001, ok=False)
    child_take("child-at-max", 8000)
    down = child_take("child-at-floor", 500)
    early_take = child_take("early-child-increase", 501, ok=False)
    assert down["after"]["childTake"] == early_take["after"]["childTake"] == 500
    direct(
        "foreign-auto",
        "miner",
        "set_auto_parent_delegation_enabled",
        dict(hotkey=parent, enabled=False),
        False,
    )
    for label, flag in (("auto-off", False), ("auto-on", True)):
        r = direct(label, "owner", "set_auto_parent_delegation_enabled", dict(hotkey=parent, enabled=flag))
        assert r["after"]["auto"] == flag and r["before"]["pending"] == r["after"]["pending"]
    commission("foreign-commission", "decrease_take", 900, "validator", False)
    commission("commission-below-min", "decrease_take", 299, ok=False)
    commission("commission-above-max", "increase_take", 9001, ok=False)
    down_comm = commission("commission-at-floor", "decrease_take", 300)
    commission("early-commission-increase", "increase_take", 9000, ok=False)
    updated = admin(
        "shorten-pending-delay",
        sub + "set_pending_childkey_cooldown",
        dict(cooldown=30),
        "PendingChildKeyCooldown",
        30,
    )
    assert updated["after"]["pending"] == first["after"]["pending"]
    wait_until(
        ref.height, lambda h: h >= start + LOCAL_LIST_INTERVAL, "child list resubmission interval", 180
    )
    replaced = allocated("replace-25", replacement)
    assert replaced["before"]["pending"] == first["after"]["pending"]
    ready = replaced["height"] + 30
    assert replaced["after"]["pending"] == [replacement, ready] and replaced["after"]["active"] == []

    def activated():
        end = wait_until(
            ref.height, lambda h: family(h)["active"] == replacement, "effective replacement", 180
        )
        left, right = replaced["height"], end
        while left < right:
            mid = (left + right) // 2
            if family(mid)["active"] == replacement:
                right = mid
            else:
                left = mid + 1
        h = left
        assert (
            h > ready and family(h - 1)["active"] == [] and family(h)["parents"] == [[scale // 4, parent]]
        )
        return dict(
            height=h,
            hash=ref.rpc("chain_getBlockHash", h),
            before=family(h - 1),
            after=family(h),
            cliRead=ref.net("owner", "stake", "child", "get", "--hotkey", parent, sign=False),
        )

    record("allocation-effective", activated)
    wait_until(ref.height, lambda h: h >= down["height"] + 100, "child take cooldown", 160)
    later = child_take("child-increase-after-cooldown", 5001)
    assert later["after"]["childTake"] == 5001
    wait_until(ref.height, lambda h: h > down_comm["height"] + 90, "delegate take cooldown", 150)
    later = commission("commission-at-ceiling", "increase_take", 9000)
    assert later["after"]["delegateTake"] == 9000


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--btcli", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--port", type=int)
    p.add_argument("--home", type=Path)
    p.add_argument(
        "--section",
        choices=("setup", "auto", "limits", "boundaries", "signed-negative", "all"),
        default="all",
    )
    a = p.parse_args()
    if a.port and a.home:
        exercise(Reference(a.port, a.home, a.btcli), a.output, a.section)
    elif a.port or a.home or a.output.exists() or a.section not in ("all", "signed-negative"):
        p.error("supply a fresh output, or both the local fixture port and home")
    else:
        with (
            tempfile.TemporaryDirectory() as tmp,
            official_node("bt-v42-child-" + secrets.token_hex(4), cached=True) as port,
        ):
            exercise(Reference(port, Path(tmp), a.btcli), a.output, a.section)
