"""Exercise stock Bittensor previews and frozen signed orders on a private runtime.

Use the Python environment containing the pinned Bittensor SDK. Pass --btcli and
--output to start, test and remove a disposable reference automatically.
"""

import argparse
import hashlib
import json
import secrets
import subprocess
import tempfile
from contextlib import contextmanager
from importlib.metadata import version
from pathlib import Path

from bittensor_delegated_payout import Reference
from bittensor_market_grade_edges import signed_events, submit
from bittensor_payout import position
from bittensor_reference import IMAGE, command


@contextmanager
def comparison_node(home):
    """Run the pinned devnet's three validators on one dedicated bridge."""
    name = "silt-bt-preview-" + secrets.token_hex(5)
    flag = "    --validator\n"
    launcher = command(
        "docker",
        "run",
        "--rm",
        "--network",
        "none",
        "--entrypoint",
        "cat",
        IMAGE,
        "/scripts/localnet.sh",
    )
    if launcher.count(flag) != 3:
        raise RuntimeError("Unexpected validator layout in pinned image")
    script = home / "localnet.sh"
    script.write_text(
        launcher.replace(
            flag,
            flag
            + "    --no-telemetry\n    --db-cache 24\n    --trie-cache-size 4194304\n    --max-runtime-instances 2\n    --runtime-cache-size 1\n",
        )
        + "\n"
    )
    bridge = command("docker", "network", "create", name)
    try:
        node = command(
            "docker",
            "run",
            "--rm",
            "-d",
            "--network",
            bridge,
            "--name",
            name,
            "--mount",
            f"type=bind,src={script},dst=/scripts/localnet.sh,readonly",
            "--entrypoint",
            "bash",
            "-p",
            "127.0.0.1::9945",
            IMAGE,
            "/scripts/localnet.sh",
            "True",
        )
        try:
            yield int(command("docker", "port", node, "9945/tcp").rsplit(":", 1)[1])
        finally:
            stopped = subprocess.run(
                ["docker", "stop", node], capture_output=True, text=True, timeout=120
            )
            if stopped.returncode and "No such container" not in stopped.stderr:
                raise RuntimeError(stopped.stderr)
    finally:
        command("docker", "network", "rm", bridge)


def setup(ref):
    ref.n = ref.once("create", lambda: ref.command("owner", "subnet", "create"))[
        "data"
    ]["netuid"]
    ref.config("unfreeze", "sudo_set_admin_freeze_window", window=0)
    ref.config(
        "trading", "sudo_set_subtoken_enabled", netuid=ref.n, subtoken_enabled=True
    )
    for who in ("first", "second"):
        ref.once(
            "fund-" + who,
            lambda: ref.command(
                "owner",
                "wallet",
                "transfer",
                "--dest",
                ref.keys[who][0].ss58_address,
                "--amount",
                "1500",
            ),
        )

        def seed():
            tx = submit(
                ref,
                who,
                "SubtensorModule.add_stake",
                dict(netuid=ref.n, hotkey=ref.hot("owner"), amount_staked=150 * 10**9),
            )
            assert tx["success"], tx
            return dict(tx=tx, height=ref.on_chain(tx))

        ref.once("seed-" + who, seed)


def exercise(ref):
    from decimal import Decimal
    from bittensor._transport.contract import SignedExtrinsic
    from bittensor.intents.staking import (
        AddStake,
        AddStakeLimit,
        RemoveStake,
        RemoveStakeLimit,
    )
    from bittensor.wallet import Wallet

    n = ref.n
    hot = ref.hot("owner")
    cold = ref.keys["first"][0]
    wallet = Wallet("first", path=str(ref.home / "wallets"))

    def state(h):
        b = ref.rpc("chain_getBlockHash", h)

        def balance(who):
            address = ref.keys[who][0].ss58_address
            ac = ref.st.query(("System", "Account"), [address], block=h)
            return dict(
                freeRao=ac["data"]["free"],
                nonce=ac["nonce"],
                alphaAtomic=position(ref.rpc, n, hot, address, b),
            )

        return dict(
            height=h,
            block=b,
            spot=ref.st.at(h).read("alpha_price", netuid=n)["price_rao"],
            taoReserve=ref.read("SubnetTAO", n, at=h),
            alphaReserve=ref.read("SubnetAlphaIn", n, at=h),
            wallet=balance("first"),
            competitor=balance("second"),
        )

    def runtime_quote(side, amount, b):
        f = (
            "SwapRuntimeApi_sim_swap_tao_for_alpha"
            if side == "buy"
            else "SwapRuntimeApi_sim_swap_alpha_for_tao"
        )
        data = bytes.fromhex(
            ref.rpc(
                "state_call",
                f,
                "0x" + (n.to_bytes(2, "little") + amount.to_bytes(8, "little")).hex(),
                b,
            )[2:]
        )
        assert len(data) == 48
        return dict(
            zip(
                (
                    "tao",
                    "alpha",
                    "tao_fee",
                    "alpha_fee",
                    "tao_slippage",
                    "alpha_slippage",
                ),
                (int.from_bytes(data[i : i + 8], "little") for i in range(0, 48, 8)),
            )
        )

    def cli_atomic(v):
        import re

        m = re.search(r"[0-9]+(?:\.[0-9]+)?", v.replace(",", ""))
        assert m, v
        return int(Decimal(m[0]) * 10**9)

    def verify_outcome(events, before, after, side, fee, who, success):
        fills = [
            e["fields"] for e in events if e["name"] in ("StakeAdded", "StakeRemoved")
        ]
        b, a = before[who], after[who]
        delta = a["freeRao"] - b["freeRao"]
        assert a["nonce"] == b["nonce"] + 1
        if not success:
            assert not fills and delta == -fee and a["alphaAtomic"] == b["alphaAtomic"]
            return None
        (w,) = fills
        _, _, tao, alpha, _, swap_fee = w
        assert delta == (-tao if side == "buy" else tao) - fee
        assert (a["alphaAtomic"] > b["alphaAtomic"]) == (side == "buy")
        return dict(
            input=tao if side == "buy" else alpha + swap_fee,
            output=alpha if side == "buy" else tao,
            tao=tao,
            alpha=alpha,
            swapFee=swap_fee,
            swapFeeAsset="rao" if side == "buy" else "atomic alpha",
        )

    def single(side, mode):
        label = side + "-" + mode
        buy = side == "buy"
        partial = mode in ("partialAdverse", "partialBeyondLimit")
        protect = mode != "unprotectedAdverse"

        def prepare():
            start = state(ref.height())
            reserve = start["taoReserve" if buy else "alphaReserve"]
            amount = reserve * 15 // 1000
            decimal = str(Decimal(amount) / 10**9)
            amount_key = "amount_tao" if buy else "amount_alpha"
            side_cmd = "add" if buy else "remove"
            displayed = ref.command(
                "first",
                "query",
                "quote-stake" if buy else "quote-unstake",
                "--netuid",
                n,
                "--" + amount_key.replace("_", "-"),
                decimal,
                sign=False,
            )
            if partial:
                op = "add-stake-limit" if buy else "remove-stake-limit"
                limit = int(start["spot"] * (1.05 if buy else 0.95))
                words = ["tx", op, "--limit-price-rao", str(limit), "--allow-partial"]
                intent = (AddStakeLimit if buy else RemoveStakeLimit)(
                    netuid=n,
                    hotkey_ss58=hot,
                    **{amount_key: decimal},
                    limit_price_rao=limit,
                    allow_partial=True,
                )
            else:
                words = ["stake", side_cmd]
                limit = (
                    int(start["spot"] * (1.05 if buy else 0.95)) if protect else None
                )
                if not protect:
                    words += ["--no-slippage-protection"]
                intent = (AddStake if buy else RemoveStake)(
                    netuid=n,
                    hotkey_ss58=hot,
                    **{amount_key: decimal},
                    slippage_protection=protect,
                )
            args = [
                *words,
                "--netuid",
                n,
                "--hotkey",
                hot,
                "--" + amount_key.replace("_", "-"),
                decimal,
                "--no-mev-shield",
                "--dry-run",
            ]
            plan = ref.command("first", *args, sign=False)
            assert (
                plan["ok"]
                and plan["signer_address"] == cold.ss58_address
                and not plan["shielded"]
            )
            signed_at = state(ref.height())
            assert (
                start["spot"] == signed_at["spot"]
                and start["wallet"] == signed_at["wallet"]
            )
            q = runtime_quote(side, amount, signed_at["block"])
            assert q == {k: cli_atomic(v) for k, v in displayed.items()}, (q, displayed)
            substrate = ref.st._client._substrate
            raw = substrate.raw
            call = ref.st._call(intent.build(substrate, wallet))
            name = ("add_stake" if buy else "remove_stake") + (
                "_limit" if protect else ""
            )
            parameters = dict(
                netuid=n,
                hotkey=hot,
                **{"amount_staked" if buy else "amount_unstaked": amount},
            )
            if protect:
                parameters.update(limit_price=limit, allow_partial=partial)
            expected = ref.st._call(
                raw.compose_call("SubtensorModule", name, parameters)
            )
            assert expected.data == call.data
            # Use a recent finalized block that already has its hash in runtime storage.
            era = {"current": signed_at["height"] - 2, "period": 256}
            nonce = signed_at["wallet"]["nonce"]
            signed = ref.st._call(
                raw.sign_without_nonce_tracking(call, cold, nonce=nonce, era=era)
            )
            assert (
                signed.extrinsic_hash
                == "0x" + hashlib.blake2b(signed.data, digest_size=32).hexdigest()
            )
            sim = ref.rpc(
                "state_call",
                "BlockBuilder_apply_extrinsic",
                signed.data_hex,
                signed_at["block"],
            )
            assert sim == "0x0000", (sim, parameters)
            return dict(
                quoteAt=start,
                signedAt=signed_at,
                quoteCommand="quote-stake" if buy else "quote-unstake",
                walletQuote=displayed,
                quoteAtomic=q,
                plan=plan,
                pallet="SubtensorModule",
                callName=name,
                callParameters=parameters,
                callHex="0x" + call.data.hex(),
                input=amount,
                era=era,
                nonce=nonce,
                encoded=signed.data_hex,
                hash=signed.extrinsic_hash,
                readyBeforeMove=sim,
            )

        preview = ref.once(label + "-preview", prepare)

        def move():
            rival_side = (
                ("sell" if buy else "buy") if mode == "strictFavorable" else side
            )
            factor = (
                4
                if mode in ("strictFavorable", "strictAdverseWithin")
                else 30
                if mode in ("unprotectedAdverse", "partialBeyondLimit")
                else 15
            )
            # Protocol-reserve proportions make the normally sized wallet trade
            # executable when quoted. The unrelated account's completed trade is the only intervening pool mutation.
            s = state(ref.height())
            assert s["spot"] == preview["signedAt"]["spot"]
            rival_buy = rival_side == "buy"
            qty = s["taoReserve" if rival_buy else "alphaReserve"] * factor // 1000
            name = "SubtensorModule." + ("add_stake" if rival_buy else "remove_stake")
            args = dict(
                netuid=n,
                hotkey=hot,
                **{"amount_staked" if rival_buy else "amount_unstaked": qty},
            )
            tx = submit(ref, "second", name, args)
            assert tx["success"], tx
            at, events, fee = signed_events(ref, tx)
            before, after = state(at - 1), state(at)
            fill = verify_outcome(
                events, before, after, rival_side, fee, "competitor", True
            )
            assert (
                before["spot"] == s["spot"]
                and after["wallet"] == before["wallet"]
                and fill["input"] == qty
            )
            return dict(
                height=at,
                tx=tx,
                side=rival_side,
                amount=qty,
                before=before,
                after=after,
                events=events,
                feeRao=fee,
                fill=fill,
            )

        competitor = ref.once(label + "-competitor", move)

        def include():
            s = state(ref.height())
            assert (
                s["spot"] == competitor["after"]["spot"]
                and s["wallet"]["nonce"] == preview["nonce"]
            )
            encoded = bytes.fromhex(preview["encoded"][2:])
            xt = SignedExtrinsic(
                encoded,
                preview["hash"],
                signer_address=cold.ss58_address,
                nonce=preview["nonce"],
            )
            raw = ref.st._client._substrate.raw
            admission = ref.rpc(
                "state_call", "BlockBuilder_apply_extrinsic", xt.data_hex, s["block"]
            )
            result = ref.st._call(raw.submit_extrinsic(xt, wait_for_finalization=True))
            at = result.block_number
            idx = result.extrinsic_idx
            assert result.finalized
            block = ref.rpc("chain_getBlock", result.block_hash)["block"]
            confirmed = block["extrinsics"][idx]
            assert (
                confirmed == preview["encoded"]
                and result.extrinsic_hash == preview["hash"]
            )
            tx = dict(
                block_hash=result.block_hash,
                extrinsic_id=f"{at}-{idx:04d}",
                success=result.is_success,
                fee_tao=str(Decimal(result.total_fee_amount) / 10**9),
                error=result.error_message,
            )
            h, events, fee = signed_events(ref, tx)
            before, after = state(h - 1), state(h)
            assert (
                preview["signedAt"]["height"] < competitor["height"] <= s["height"] < h
            )
            assert before["spot"] == s["spot"]
            reprice = runtime_quote(side, preview["input"], before["block"])
            fill = verify_outcome(
                events, before, after, side, fee, "wallet", tx["success"]
            )
            assert (admission == "0x0000") == tx["success"] and before["wallet"][
                "nonce"
            ] == preview["nonce"]
            return dict(
                tx=tx,
                height=h,
                index=idx,
                admissionAfterMove=admission,
                feeRao=fee,
                events=events,
                fill=fill,
                before=before,
                after=after,
                preInclusionQuoteAtomic=reprice,
                confirmedHash=result.extrinsic_hash,
                confirmedByteLength=len(encoded),
                byteForByteConfirmed=True,
            )

        inclusion = ref.once(label + "-inclusion", include)
        q = preview["quoteAtomic"]["alpha" if buy else "tao"]
        updated = inclusion["preInclusionQuoteAtomic"]["alpha" if buy else "tao"]
        fill = inclusion["fill"]
        if mode == "strictAdverse":
            assert not fill and inclusion["tx"]["error"]["name"] in (
                "SlippageTooHigh",
                "PriceLimitExceeded",
            ), inclusion["tx"]
        elif mode == "partialBeyondLimit":
            assert (
                not fill and inclusion["tx"]["error"]["name"] == "PriceLimitExceeded"
            ), inclusion["tx"]
        elif partial:
            assert (
                fill and 0 < fill["input"] < preview["input"] and fill["output"] < q
            ), (label, fill, preview["input"])
        else:
            assert (
                fill and fill["input"] == preview["input"] and fill["output"] == updated
            ), (label, fill, updated)
            assert (updated > q) == (mode == "strictFavorable"), (label, q, updated)

        if protect and fill:
            limit = preview["callParameters"]["limit_price"]
            if buy:
                assert fill["input"] * 10**9 <= limit * fill["output"]
            else:
                assert fill["output"] * 10**9 >= limit * fill["input"]
        if mode == "unprotectedAdverse":
            hypothetical = int(preview["signedAt"]["spot"] * (1.05 if buy else 0.95))
            assert (
                inclusion["before"]["spot"] > hypothetical
                if buy
                else inclusion["before"]["spot"] < hypothetical
            )

        def confirmed_payload():
            b = ref.rpc("chain_getBlock", inclusion["tx"]["block_hash"])
            return b["block"]["extrinsics"][inclusion["index"]]

        confirmed = ref.once(label + "-confirmedEncoding", confirmed_payload)
        assert (
            confirmed == preview["encoded"]
            and "0x"
            + hashlib.blake2b(bytes.fromhex(confirmed[2:]), digest_size=32).hexdigest()
            == inclusion["confirmedHash"]
        )
        return dict(
            preview={k: v for k, v in preview.items() if k != "encoded"},
            competitor=competitor,
            inclusion={**inclusion, "confirmedExtrinsicHex": confirmed},
        )

    cases = {}
    for side in ("buy", "sell"):
        for mode in (
            "strictAdverse",
            "partialAdverse",
            "strictFavorable",
            "strictAdverseWithin",
            "unprotectedAdverse",
        ):
            cases[side + "-" + mode] = single(side, mode)
    for side in ("buy", "sell"):
        cases[side + "-partialBeyondLimit"] = single(side, "partialBeyondLimit")
    return {
        **{
            k: ref.report[k]
            for k in ("image", "spec", "runtimeCodeHash", "genesis", "cli", "accounts")
        },
        "netuid": n,
        "sdkVersion": version("bittensor"),
        "fixture": "Native stock btcli quotes and dry-run plans. Native stock SDK intent and local development coldkey sign the transaction. Direct submissions are unshielded. The separate account finalizes its trade before the frozen wallet bytes are submitted. Trading enabled before subnet emissions.",
        "units": "TAO and subnet alpha in atomic 10^-9 units. Limits are rao per whole alpha.",
        "cases": cases,
    }


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--btcli", type=Path, required=True)
    p.add_argument("--port", type=int)
    p.add_argument("--home", type=Path)
    p.add_argument("--output", type=Path)
    p.add_argument("--setup-only", action="store_true")
    a = p.parse_args()
    if not __debug__:
        p.error("Python assertions must be enabled")
    if not a.output and not a.setup_only:
        p.error("--output is required for finalized evidence")
    if bool(a.home) != bool(a.port) or (a.setup_only and not a.port):
        p.error("existing local rehearsal requires --port and --home together")

    def run(port, home):
        ref = Reference(port, home, a.btcli)
        setup(ref)
        if not a.setup_only:
            a.output.write_text(json.dumps(exercise(ref), indent=2) + "\n")

    if a.port:
        a.home.mkdir(mode=0o700, parents=True, exist_ok=True)
        run(a.port, a.home)
    else:
        with (
            tempfile.TemporaryDirectory(prefix="silt-bt-preview-") as home,
            comparison_node(Path(home)) as port,
        ):
            run(port, Path(home))
