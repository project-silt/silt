"""Admission policies and signed-before-change registrations on the pinned private Subtensor runtime."""

import argparse
from decimal import Decimal
import json
from pathlib import Path
import secrets
import tempfile

from bittensor_delegated_payout import Reference
from bittensor_reference import official_node, wait_until
from bittensor_v42_partials import receipt
from bittensor._transport.errors import ExtrinsicSubmissionRejected

def registered_receipt(ref, n, who, prior, end):
    """Recover the registered UID and actual inner fee at the finalized event."""
    first, last = prior + 1, end
    while first < last:
        mid = (first + last) // 2
        if ref.read("Uids", n, ref.hot(who), at=mid) is None:
            first = mid + 1
        else:
            last = mid
    h = first
    events = ref.st.query(("System", "Events"), block=h)
    member = ref.read("Uids", n, ref.hot(who), at=h)
    idx = next(
        ev["extrinsic_idx"]
        for ev in events
        if ev["event_id"] == "NeuronRegistered" and list(ev["attributes"]) == [n, member, ref.hot(who)]
    )
    fee = sum(
        ev["attributes"]["actual_fee"]
        for ev in events
        if ev["extrinsic_idx"] == idx and ev["event_id"] == "TransactionFeePaid"
    )
    row = receipt(
        ref,
        dict(
            success=True,
            block_hash=ref.rpc("chain_getBlockHash", h),
            extrinsic_id=f"{h}-{idx:04}",
            fee_tao=str(Decimal(fee) / 10**9),
        ),
    )
    return h, row


# Stock spec 499 metadata, including separate bool flags which share an argument name.
CONTROLS = {
    "min_difficulty": "MinDifficulty",
    "max_difficulty": "MaxDifficulty",
    "difficulty": "Difficulty",
    "adjustment_interval": "AdjustmentInterval",
    "adjustment_alpha": "AdjustmentAlpha",
    "target_registrations_per_interval": "TargetRegistrationsPerInterval",
    "network_registration_allowed": "NetworkRegistrationAllowed",
    "network_pow_registration_allowed": "NetworkPowRegistrationAllowed",
    "min_burn": "MinBurn",
    "max_burn": "MaxBurn",
    "max_registrations_per_block": "MaxRegistrationsPerBlock",
}


def exercise(ref, out, section):
    result = {k: ref.report[k] for k in ("genesis", "runtimeCodeHash", "spec", "image", "cli")}
    result.update(
        netuid=ref.once("create", lambda: ref.command("owner", "subnet", "create"))["data"]["netuid"],
        cases={},
    )
    n = ref.n = result["netuid"]
    if out.exists():
        cached = json.loads(out.read_text())
        assert cached["genesis"] == result["genesis"] and cached["netuid"] == n
        result = cached
    rows = result["cases"]

    def run(label, fn):
        if label not in rows:
            rows[label] = fn()
            out.write_text(json.dumps(result, indent=2) + "\n")
            print(label, flush=True)
        return rows[label]

    def control(method, value, label=None, ok=True):
        call = "AdminUtils.sudo_set_" + method
        key = "registration_allowed" if method.startswith("network_") else method
        field = CONTROLS[method]

        def submit():
            tx = ref.raw("owner", call, dict(netuid=n, **{key: value}), sudo=True, hot=False, ok=None)
            # Sudo dispatch succeeds even when the enclosed administrative call fails.
            row = receipt(ref, {**tx, "success": True})
            inner = next(ev["fields"] for ev in row["events"] if ev["name"] == "Sudid")
            assert ("Ok" in str(inner)) == ok, (method, inner)
            assert call in [v["call"] for v in row["dispatch"]]
            h = row["height"]
            row.update(
                requested=value,
                inner=inner,
                storage=field,
                before=ref.read(field, n, at=h - 1),
                after=ref.read(field, n, at=h),
            )
            if ok and method != "difficulty":
                assert row["after"] == value, (method, row)
            if not ok:
                assert row["after"] == row["before"]
            return row

        return run(label or method, submit)

    init = ref.config("unfreeze", "sudo_set_admin_freeze_window", window=0)
    ref.on_chain(init)
    if section in ("setup", "all"):
        for method, value in [
            ("min_difficulty", 2),
            ("max_difficulty", 1024),
            ("difficulty", 16),
            ("max_burn", 1_000_000_000),
            ("min_burn", 1_000_000),
            ("adjustment_interval", 31),
            ("adjustment_alpha", 123456789),
            ("target_registrations_per_interval", 7),
            ("max_registrations_per_block", 6),
            ("network_pow_registration_allowed", True),
        ]:
            control(method, value)
        for who in ("first", "second"):
            ref.once(
                "fund-" + who,
                lambda who=who: ref.command(
                    "owner", "wallet", "transfer", "--dest", ref.keys[who][0].ss58_address, "--amount", "8"
                ),
            )
    if section in ("flows", "all", "proof-rules"):
        flows(ref, run, control, section, rows)


def flows(ref, run, control, section, rows):
    from bittensor._transport.contract import SignedExtrinsic

    ref.st.connect()
    raw = ref.st._client._substrate.raw
    n = ref.n

    def state(who, h):
        c = ref.keys[who][0].ss58_address
        a = ref.st.query(("System", "Account"), [c], block=h)
        return dict(
            free=a["data"]["free"],
            nonce=a["nonce"],
            uid=ref.read("Uids", n, ref.hot(who), at=h),
            size=ref.read("SubnetworkN", n, at=h),
            burn=ref.read("Burn", n, at=h),
            collateralShare=ref.read("CollateralLockShare", n, at=h),
            difficulty=ref.read("Difficulty", n, at=h),
            powAllowed=ref.read("NetworkPowRegistrationAllowed", n, at=h),
            feeAllowed=ref.read("NetworkRegistrationAllowed", n, at=h),
            maxPerBlock=ref.read("MaxRegistrationsPerBlock", n, at=h),
            targetPerInterval=ref.read("TargetRegistrationsPerInterval", n, at=h),
        )

    def ready_price(predicate):
        return wait_until(
            lambda: ref.read("Burn", n, at=ref.height()), predicate, "bounded finalized burn price", 120
        )

    def prepare(label, who, method, params, miss_difficulty=None):
        def make():
            if method == "pow_register":
                for _ in range(16):
                    intent = ref.st.mine_pow_registration(
                        n,
                        ref.hot(who),
                        ref.keys[who][0].ss58_address,
                        workers=1,
                        max_seconds=20,
                        backend="cpu",
                    )
                    proof = bytes.fromhex(intent.work_hex.removeprefix("0x"))
                    if (
                        not miss_difficulty
                        or int.from_bytes(proof, "little") > ((1 << 256) - 1) // miss_difficulty
                    ):
                        break
                else:
                    raise RuntimeError("could not isolate a proof below the proposed difficulty")
                fields = dict(
                    netuid=n,
                    work_block=intent.work_block,
                    nonce=intent.nonce,
                    work=list(bytes.fromhex(intent.work_hex.removeprefix("0x"))),
                    hotkey=ref.hot(who),
                )
                wait_until(
                    lambda: int(ref.rpc("chain_getHeader")["number"], 16),
                    lambda h: h > intent.work_block,
                    "work challenge in parent history",
                    10,
                )
            else:
                fields = dict(netuid=n, hotkey=ref.hot(who), **params)
            block = ref.rpc("chain_getBlockHash")
            h = int(ref.rpc("chain_getHeader", block)["number"], 16)
            snap = state(who, h)
            call = ref.st._call(raw.compose_call("SubtensorModule", method, fields))
            sig = ref.st._call(
                raw.sign_without_nonce_tracking(
                    call, ref.keys[who][0], nonce=snap["nonce"], era={"current": h - 1, "period": 256}
                )
            )
            pre = ref.rpc("state_call", "BlockBuilder_apply_extrinsic", sig.data_hex, block)
            assert pre == "0x0000", (label, pre, fields, snap)
            return dict(
                signedHeight=h,
                signedAt=block,
                signedState=snap,
                expectedNonce=snap["nonce"],
                encoded=sig.data_hex,
                signedHash=sig.extrinsic_hash,
                signer=who,
                call=method,
                params=fields,
                previewApply=pre,
            )

        return ref.once("held-" + label, make)

    def release(label, p, ok, changed=None, diagnostics=None):
        def send():
            who = p["signer"]
            before_send = ref.height()
            start = state(who, before_send)
            xt = SignedExtrinsic(
                bytes.fromhex(p["encoded"][2:]),
                p["signedHash"],
                signer_address=ref.keys[who][0].ss58_address,
                nonce=p["expectedNonce"],
            )
            assert start["nonce"] == p["expectedNonce"]
            try:
                outcome = ref.st._call(raw.submit_extrinsic(xt, wait_for_finalization=True))
            except ExtrinsicSubmissionRejected as e:
                assert not ok, e
                end = wait_until(
                    ref.height, lambda h: h >= before_send + 2, "admission refusal observation"
                )
                after = state(who, end)
                assert all(after[k] == start[k] for k in ("free", "nonce", "uid", "size"))
                row = dict(
                    observation="node admission refusal",
                    reason=str(e),
                    feeRao=0,
                    before=start,
                    after=after,
                    observedAt=ref.rpc("chain_getBlockHash", end),
                    observedHeight=end,
                )
            else:
                h = outcome.block_number
                tx = dict(
                    block_hash=outcome.block_hash,
                    extrinsic_id=f"{h}-{outcome.extrinsic_idx:04}",
                    success=outcome.is_success,
                    fee_tao=str(Decimal(outcome.total_fee_amount) / 10**9),
                )
                assert (
                    outcome.finalized
                    and ref.rpc("chain_getBlock", outcome.block_hash)["block"]["extrinsics"][
                        outcome.extrinsic_idx
                    ]
                    == p["encoded"]
                )
                row = receipt(ref, tx)
                row.update(
                    before=state(who, h - 1),
                    after=state(who, h),
                    reason=(outcome.error_message or {}).get("name"),
                    observation="finalized dispatch",
                )
                assert ok is None or row["success"] == ok, (label, row)
                old, new = row["before"], row["after"]
                assert new["nonce"] == old["nonce"] + 1
                debit = old["free"] - new["free"]
                if row["success"]:
                    assert old["uid"] is None and new["uid"] is not None and new["size"] == old["size"] + 1
                    assert old["collateralShare"] == 0
                    row["admissionChargeRao"] = debit - row["feeRao"]
                    assert row["admissionChargeRao"] >= 0 and any(
                        e["name"] == "NeuronRegistered" for e in row["events"]
                    )
                else:
                    assert (
                        old["uid"] is new["uid"] is None
                        and old["size"] == new["size"]
                        and debit == row["feeRao"]
                    )
            if changed:
                end = row.get("height", row.get("observedHeight"))
                assert p["signedHeight"] < changed["height"] < end, (
                    p["signedHeight"],
                    changed["height"],
                    end,
                )
                row["changeHeight"] = changed["height"]
            row.update({k: v for k, v in p.items() if k != "encoded"})
            if diagnostics:
                row.update(diagnostics)
            return row

        return run(label, send)

    def fresh_rule(label, method, arg, value, restore):
        if label in rows:
            control(method, restore, label + "-restore")
            return
        # Pre-sign the administrative transaction so the five-block proof window
        # contains the rule change. Check the same bytes at both historical states.
        admin = ref.keys["owner"][0]
        b = ref.rpc("chain_getBlockHash")
        h = int(ref.rpc("chain_getHeader", b)["number"], 16)
        nonce = ref.st.query(("System", "Account"), [admin.ss58_address], block=h)["nonce"]
        inner = ref.st._call(
            raw.compose_call("AdminUtils", "sudo_set_" + method, dict(netuid=n, **{arg: value}))
        )
        outer = ref.st._call(raw.compose_call("Sudo", "sudo", {"call": inner}))
        change = ref.st._call(
            raw.sign_without_nonce_tracking(
                outer, admin, nonce=nonce, era={"current": h - 1, "period": 256}
            )
        )
        p = prepare(
            label,
            "miner",
            "pow_register",
            {},
            miss_difficulty=value if method == "min_difficulty" else None,
        )
        change_tx = ref.st._call(raw.submit_extrinsic(change, wait_for_inclusion=True))
        gate_height = change_tx.block_number
        at = change_tx.block_hash
        age = gate_height - p["params"]["work_block"]
        assert p["signedHeight"] < gate_height and 0 < age <= 5, (
            label,
            p["signedHeight"],
            gate_height,
            age,
        )
        diagnostic = ref.rpc("state_call", "BlockBuilder_apply_extrinsic", p["encoded"], at)
        assert diagnostic != "0x0000", label
        gate = run(
            label + "-change",
            lambda: receipt(
                ref,
                dict(
                    block_hash=at,
                    extrinsic_id=f"{gate_height}-{change_tx.extrinsic_idx:04}",
                    success=True,
                    fee_tao=str(Decimal(change_tx.total_fee_amount) / 10**9),
                ),
            ),
        )
        assert any(e["name"] == "Sudid" and "Ok" in str(e["fields"]) for e in gate["events"])
        assert ref.read(CONTROLS[method], n, at=gate_height) == value
        r = release(label, p, False, gate, dict(proofAgeAtRuleChange=age, applyAtRuleChange=diagnostic))
        assert r["observation"] == "node admission refusal"
        control(method, restore, label + "-restore")

    def fresh_rules():
        fresh_rule("pow-zero-cap", "max_registrations_per_block", "max_registrations_per_block", 0, 6)
        fresh_rule(
            "pow-gate-disabled", "network_pow_registration_allowed", "registration_allowed", False, True
        )
        fresh_rule("pow-harder", "min_difficulty", "min_difficulty", 1024, 2)

    if section == "proof-rules":
        fresh_rules()
        return

    def decay_window(label):
        reset = control("difficulty", 700, label + "-reset")

        def observe():
            h = reset["height"]
            wait_until(ref.height, lambda tip: tip >= h + 8, "eight finalized blocks of difficulty decay")
            assert ref.read("SubnetworkN", n, at=h) == ref.read("SubnetworkN", n, at=h + 8)
            return dict(
                startHeight=h,
                endHeight=h + 8,
                endHash=ref.rpc("chain_getBlockHash", h + 8),
                settings={
                    k: ref.read(CONTROLS[k], n, at=h)
                    for k in (
                        "adjustment_interval",
                        "adjustment_alpha",
                        "target_registrations_per_interval",
                    )
                },
                halfLife=ref.read("BurnHalfLife", n, at=h),
                difficulty=[ref.read("Difficulty", n, at=i) for i in range(h, h + 9)],
            )

        row = run(label, observe)
        assert row["difficulty"][0] == 700 and row["difficulty"][-1] < 700
        return row["difficulty"]

    baseline = decay_window("decay-baseline")
    for field, value, reset in (
        ("adjustment_interval", 1, 31),
        ("adjustment_alpha", 2**64 - 1, 123456789),
        ("target_registrations_per_interval", 0, None),
    ):
        control(field, value, "compare-" + field)
        assert decay_window("decay-" + field) == baseline, field
        if reset is not None:
            control(field, reset, "restore-" + field)
    # Separate ceiling and floor moves keep price races deterministic despite decay.
    control("max_burn", 200_000_001, "lower-fee-ceiling")
    control("min_burn", 200_000_000, "set-fee-floor")
    if "held-price-rise" not in ref.report["operations"]:
        ready_price(lambda p: 200_000_000 <= p <= 200_000_001)
    control("max_burn", 1_000_000_000, "restore-fee-ceiling")
    strict = prepare("price-rise", "first", "register_limit", dict(limit_price=200_000_001))
    move = control("min_burn", 400_000_000, "raise-fee-floor")
    if "held-cheaper" not in ref.report["operations"]:
        ready_price(lambda p: p >= 400_000_000)
    failed = release("price-rise", strict, False, move)
    assert failed["reason"] == "RegistrationPriceLimitExceeded", failed

    pending = prepare("gate-off", "first", "register_limit", dict(limit_price=1_000_000_000))
    move = control("network_registration_allowed", False, "fee-gate-off")
    failed = release("gate-off", pending, False, move)
    assert failed["reason"] == "SubNetRegistrationDisabled", failed
    control("network_pow_registration_allowed", False, "both-gates-off-refused", ok=False)
    control("network_registration_allowed", True, "fee-gate-on")

    pending = prepare("block-cap", "validator", "register_limit", dict(limit_price=1_000_000_000))
    move = control("max_registrations_per_block", 0, "zero-block-cap")
    capped = release("block-cap", pending, None, move)
    assert capped["before"]["maxPerBlock"] == 0
    control("max_registrations_per_block", 6, "restore-block-cap")

    pending = prepare("cheaper", "first", "register_limit", dict(limit_price=1_000_000_000))
    control("min_burn", 100_000_000, "reduce-fee-floor")
    move = control("max_burn", 250_000_000, "reduce-fee-ceiling")
    ready_price(lambda p: p <= 250_000_000)
    cheaper = release("cheaper", pending, True, move)
    assert 0 < cheaper["admissionChargeRao"] <= 250_000_000 < cheaper["signedState"]["burn"]

    def stock_register(who, pow_mode):
        words = ["subnet", "register", "--netuid", str(n)]
        if pow_mode:
            words += ["--pow", "--pow-workers", "1", "--pow-backend", "cpu", "--pow-timeout", "30"]
        prior = ref.once("stock-start-" + who, ref.height)
        attempts = []
        for i in range(1 if pow_mode else 2):
            args = words + (["--no-mev-shield"] if i else [])
            tx = ref.once(f"stock-command-{who}-{i}", lambda: ref.command(who, *args, ok=None))
            if tx.get("extrinsic_id"):
                ref.on_chain(tx)
            # A shield carrier can finalize separately from its inner registration.
            # Let the short-lived carrier and inner eras expire before any direct retry.
            deadline = int(ref.rpc("chain_getHeader")["number"], 16) + 20
            end = wait_until(
                ref.height,
                lambda h: h >= deadline or ref.read("Uids", n, ref.hot(who), at=h) is not None,
                "finalized CLI outcome",
                75,
            )
            joined = ref.read("Uids", n, ref.hot(who), at=end) is not None
            attempts.append(
                dict(
                    command=args,
                    index=tx.get("extrinsic_id"),
                    reportedFeeTao=tx.get("fee_tao"),
                    error=(tx.get("error") or {}).get("name"),
                    observedHeight=end,
                    joined=joined,
                )
            )
            if joined:
                break
        assert joined, attempts
        h, row = registered_receipt(ref, n, who, prior, end)
        old, new = state(who, h - 1), state(who, h)
        row.update(command=args, before=old, after=new, attempts=attempts)
        row.update(
            cliIndex=tx.get("extrinsic_id"),
            cliReportedFeeTao=tx.get("fee_tao"),
            fromHeight=prior,
            totalDebitRao=state(who, prior)["free"] - new["free"],
        )
        assert old["uid"] is None and new["uid"] is not None and new["size"] == old["size"] + 1
        assert any(e["name"] == "NeuronRegistered" for e in row["events"])
        if pow_mode:
            assert old["free"] == new["free"] and row["feeRao"] == 0
        return row

    run("stock-fee-register", lambda: stock_register("second", False))
    stale = prepare("expired-proof", "miner", "pow_register", {})
    wait_until(ref.height, lambda h: h > stale["params"]["work_block"] + 6, "proof expires")
    expired = release("expired-proof", stale, False)
    assert expired["observation"] == "node admission refusal"
    fresh_rules()
    run("stock-pow-register", lambda: stock_register("miner", True))
    control("target_registrations_per_interval", 7, "restore-target")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--btcli", required=True, type=Path)
    p.add_argument("--output", required=True, type=Path)
    p.add_argument("--port", type=int)
    p.add_argument("--home", type=Path)
    p.add_argument("--section", choices=("setup", "flows", "all", "proof-rules"), default="all")
    a = p.parse_args()
    if a.port and a.home:
        exercise(Reference(a.port, a.home, a.btcli), a.output, a.section)
    elif a.port or a.home or a.section != "all" or a.output.exists():
        p.error(
            "use a new --output for a fresh run, or provide both --home and --port for an existing private fixture"
        )
    else:
        with (
            tempfile.TemporaryDirectory(prefix="btcli-admission-") as tmp,
            official_node("btcli-v42-admission-" + secrets.token_hex(4), cached=True) as port,
        ):
            exercise(Reference(port, Path(tmp), a.btcli), a.output, "all")
