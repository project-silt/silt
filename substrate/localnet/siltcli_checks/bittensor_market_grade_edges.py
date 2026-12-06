"""Exercise AMM execution and pending grades on the pinned disposable Subtensor runtime.

Run with the Python that has the pinned bittensor package installed. Select
market or grading and supply --btcli and --output. Each invocation starts and
removes its own local node unless a loopback port and checkpoint home are given.
"""

import argparse
import hashlib
import json
import secrets
import tempfile
import time
from decimal import Decimal
from pathlib import Path

from bittensor_delegated_payout import Reference
from bittensor_payout import account, position
from bittensor_reference import official_node, wait_until


def setup(ref):
    ref.n = ref.once("create", lambda: ref.command("owner", "subnet", "create"))[
        "data"
    ]["netuid"]
    n = ref.n
    ref.config("noFreeze", "sudo_set_admin_freeze_window", window=0)
    for label, method, params in (
        ("minSeats", "sudo_set_min_allowed_uids", dict(netuid=n, min_allowed_uids=0)),
        (
            "permitCap",
            "sudo_set_max_allowed_validators",
            dict(netuid=n, max_allowed_validators=1),
        ),
        ("twoSeats", "sudo_set_max_allowed_uids", dict(netuid=n, max_allowed_uids=2)),
        ("minFree", "sudo_set_min_non_immune_uids", dict(netuid=n, min=0)),
        ("noImmunity", "sudo_set_immunity_period", dict(netuid=n, immunity_period=0)),
        (
            "rate",
            "sudo_set_weights_set_rate_limit",
            dict(netuid=n, weights_set_rate_limit=0),
        ),
        (
            "enableCommit",
            "sudo_set_commit_reveal_weights_enabled",
            dict(netuid=n, enabled=True),
        ),
    ):
        ref.config(label, method, **params)
    for who, amt in [("first", "300"), ("miner", "100"), ("validator", "100")]:
        ref.once(
            "coldFunds-" + who,
            lambda: ref.command(
                "owner",
                "wallet",
                "transfer",
                "--dest",
                ref.keys[who][0].ss58_address,
                "--amount",
                amt,
            ),
        )
    for who in ("first", "miner", "validator", "second"):
        ref.once(
            "hotFunds-" + who,
            lambda: ref.command(
                "owner", "wallet", "transfer", "--dest", ref.hot(who), "--amount", "2"
            ),
        )
    ref.once("register-validator", lambda: ref.ensure_uid("validator", 1))


def submit(ref, who, module_call, args, hot=False):
    for _ in range(12):
        tx = ref.command(
            who,
            "call",
            module_call,
            "--args",
            json.dumps(args),
            "--signer",
            "hotkey" if hot else "coldkey",
            "--no-mev-shield",
            ok=None,
        )
        err = tx.get("error") or {}
        if (
            tx.get("block_hash")
            or not isinstance(err, dict)
            or err.get("name") not in ("BadProof", "AncientBirthBlock")
        ):
            return tx
        time.sleep(0.4)
    raise RuntimeError((module_call, tx))


def signed_events(ref, tx):
    at = ref.on_chain(tx)
    idx = int(tx["extrinsic_id"].split("-")[1])
    events = [
        dict(module=e["module_id"], name=e["event_id"], fields=e["attributes"])
        for e in ref.st.query(("System", "Events"), block=at)
        if e["extrinsic_idx"] == idx
    ]
    fee = sum(
        e["fields"]["actual_fee"] for e in events if e["name"] == "TransactionFeePaid"
    )
    assert fee == int(Decimal(str(tx.get("fee_tao") or 0)) * 10**9)
    assert any(
        e["name"] == ("ExtrinsicSuccess" if tx["success"] else "ExtrinsicFailed")
        for e in events
    )
    return at, events, fee


def overview(ref, key):
    return {
        **{
            k: ref.report[k]
            for k in ("spec", "genesis", "image", "runtimeCodeHash", "cli", "accounts")
        },
        "netuid": ref.n,
        "scope": key,
        "operations": {
            k: v for k, v in ref.report["operations"].items() if k.startswith(key + "-")
        },
    }


def market(ref):
    ref.once(
        "market-fixtureFunds",
        lambda: ref.command(
            "owner",
            "wallet",
            "transfer",
            "--dest",
            ref.keys["miner"][0].ss58_address,
            "--amount",
            "4000",
        ),
    )
    n = ref.once(
        "market-fixtureSubnet", lambda: ref.command("miner", "subnet", "create")
    )["data"]["netuid"]
    ref.config(
        "market-tradingEnabled",
        "sudo_set_subtoken_enabled",
        netuid=n,
        subtoken_enabled=True,
    )
    cold = ref.keys["first"][0].ss58_address
    hot = ref.hot("miner")
    minimum = 2_000_000  # SubtensorInitialMinStake in pinned runtime.

    def quote(side, amount, at):
        method = (
            "SwapRuntimeApi_sim_swap_tao_for_alpha"
            if side == "buy"
            else "SwapRuntimeApi_sim_swap_alpha_for_tao"
        )
        rawbytes = bytes.fromhex(
            ref.rpc(
                "state_call",
                method,
                "0x" + (n.to_bytes(2, "little") + amount.to_bytes(8, "little")).hex(),
                at,
            )[2:]
        )
        fields = ("tao", "alpha", "taoFee", "alphaFee", "taoSlippage", "alphaSlippage")
        assert len(rawbytes) == 8 * len(fields)
        return {
            key: int.from_bytes(rawbytes[i * 8 : i * 8 + 8], "little")
            for i, key in enumerate(fields)
        }

    def snap(h):
        at = ref.rpc("chain_getBlockHash", h)
        data = ref.st.query(("System", "Account"), [cold], block=h)
        return dict(
            height=h,
            block=at,
            free=data["data"]["free"],
            nonce=data["nonce"],
            alpha=position(ref.rpc, n, hot, cold, at),
            spot=ref.st.at(h).read("alpha_price", netuid=n)["price_rao"],
            taoReserve=ref.read("SubnetTAO", n, at=h),
            alphaReserve=ref.read("SubnetAlphaIn", n, at=h),
        )

    def trade(label, side, amount, limit=None, partial=False):
        def run():
            sizing = snap(ref.height())
            value = amount(sizing) if callable(amount) else amount
            price = limit(sizing) if callable(limit) else limit
            add = side == "buy"
            call = (
                "SubtensorModule."
                + ("add_stake" if add else "remove_stake")
                + ("_limit" if price is not None else "")
            )
            args = dict(
                netuid=n,
                hotkey=hot,
                **{"amount_staked" if add else "amount_unstaked": value},
            )
            if price is not None:
                args.update(limit_price=price, allow_partial=partial)
            tx = submit(ref, "first", call, args)
            at, events, fee = signed_events(ref, tx)
            before, after = snap(at - 1), snap(at)
            q = quote(side, value, before["block"])
            assert after["nonce"] == before["nonce"] + 1
            delta = after["free"] - before["free"]
            rows = [
                e["fields"]
                for e in events
                if e["name"] in ("StakeRemoved", "StakeAdded")
            ]
            fill = None
            if tx["success"]:
                (event,) = rows
                _, _, tao, alpha, _, swapfee = event
                assert delta == (-tao if add else tao) - fee
                assert (after["alpha"] > before["alpha"]) == add
                fill = dict(
                    tao=tao,
                    alpha=alpha,
                    swapFee=swapfee,
                    swapFeeAsset="rao" if add else "alpha atomic",
                    inputExecuted=tao if add else alpha + swapfee,
                )
                assert fill["inputExecuted"] <= value, (args, fill)
            else:
                assert not rows and delta == -fee and after["alpha"] == before["alpha"]
            return dict(
                call=call,
                args=args,
                transaction=tx,
                feeRao=fee,
                events=events,
                sizing=sizing,
                before=before,
                after=after,
                quoteAtPredecessor=q,
                fill=fill,
                freeDelta=delta,
            )

        return ref.once("market-fixed-" + label, run)

    def accepted(row):
        assert row["transaction"]["success"], row

    def rejected(row):
        assert not row["transaction"]["success"], row

    threshold = ref.once(
        "market-fixedBuyMinimum",
        lambda: (
            minimum + quote("buy", minimum, ref.rpc("chain_getFinalizedHead"))["taoFee"]
        ),
    )

    # Swap rounding may deduct one more rao from the next input. Find the first
    # amount that clears the independent net-paid-in minimum as well.
    def payable_min():
        at = ref.rpc("chain_getFinalizedHead")
        amount = threshold
        while quote("buy", amount, at)["tao"] < minimum:
            amount += 1
        return amount

    exact = ref.once("market-fixedBuyExecutableMinimum", payable_min)
    rejected(trade("buyDustOne", "buy", 1))
    rejected(trade("buyMinimumMinusOne", "buy", exact - 1))
    accepted(trade("buyMinimumAt", "buy", exact))
    accepted(trade("buyMinimumPlusOne", "buy", exact + 1))
    sizes = [100_000_000, 1_000_000_000, 10_000_000_000]

    def depth():
        start = snap(ref.height())
        return dict(
            state=start, quotes={str(s): quote("buy", s, start["block"]) for s in sizes}
        )

    ladder = ref.once("market-fixedDepthAtOneBlock", depth)["quotes"]
    assert all(
        ladder[str(a)]["alpha"] * b > ladder[str(b)]["alpha"] * a
        for a, b in zip(sizes, sizes[1:])
    )
    rejected(trade("ceilingBelowSpot", "buy", sizes[-1], lambda s: s["spot"] - 1))
    rejected(trade("ceilingAtSpot", "buy", sizes[-1], lambda s: s["spot"]))
    rejected(trade("ceilingOneAboveSpot", "buy", sizes[-1], lambda s: s["spot"] + 1))

    def small_ceiling(s):
        return s["spot"] * 1005 // 1000

    rejected(trade("tightBuyAllOrNone", "buy", sizes[-1], small_ceiling))
    partial = trade("tightBuyPartial", "buy", sizes[-1], small_ceiling, True)
    accepted(partial)
    assert 0 < partial["fill"]["inputExecuted"] < sizes[-1]
    for s in sizes:
        accepted(trade("fullBuy" + str(s), "buy", s))
    sell_amount = 5_000_000_000
    rejected(trade("sellDustOne", "sell", 1))
    rejected(trade("floorAboveSpot", "sell", sell_amount, lambda s: s["spot"] + 1))
    rejected(trade("floorAtSpot", "sell", sell_amount, lambda s: s["spot"]))
    rejected(trade("floorOneBelowSpot", "sell", sell_amount, lambda s: s["spot"] - 1))

    def tight_floor(s):
        return s["spot"] * 998 // 1000

    rejected(trade("tightSellAllOrNone", "sell", sell_amount, tight_floor))
    partial = trade("tightSellPartial", "sell", sell_amount, tight_floor, True)
    accepted(partial)
    assert 0 < partial["fill"]["inputExecuted"] < sell_amount
    accepted(trade("fullSell", "sell", sell_amount))

    # Binary-search the exact full-order cap/floor using read-only execution of
    # signed orders against one finalized block. Submit each adjacent boundary
    # to consensus separately and verify the pool was unchanged before both.
    def finite(side, label, value):
        def find():
            base = snap(ref.height())
            nonce = base["nonce"]
            signer = ref.keys["first"][0]
            client = ref.st._client._substrate.raw
            checks = []

            def executable(price):
                add = side == "buy"
                args = dict(
                    netuid=n,
                    hotkey=hot,
                    limit_price=price,
                    allow_partial=False,
                    **{"amount_staked" if add else "amount_unstaked": value},
                )
                call = ref.st._call(
                    client.compose_call(
                        "SubtensorModule",
                        "add_stake_limit" if add else "remove_stake_limit",
                        args,
                    )
                )
                xt = ref.st._call(
                    client.sign_without_nonce_tracking(call, signer, nonce=nonce)
                )
                outcome = ref.rpc(
                    "state_call",
                    "BlockBuilder_apply_extrinsic",
                    "0x" + xt.data.hex(),
                    base["block"],
                )
                assert outcome.startswith("0x00"), (price, outcome)
                checks.append(dict(price=price, applyResult=outcome))
                return outcome == "0x0000"

            lo, hi = 1, base["spot"] * 2
            buy = side == "buy"
            assert executable(lo) != buy and executable(hi) == buy
            while hi - lo > 1:
                mid = (lo + hi) // 2
                if executable(mid) == buy:
                    hi = mid
                else:
                    lo = mid
            return dict(
                state=base,
                amount=value,
                accepted=hi if buy else lo,
                refused=lo if buy else hi,
                simulations=checks,
            )

        bound = ref.once("market-fixedThreshold" + label, find)
        failure = trade(label + "OneTooTight", side, value, bound["refused"])
        rejected(failure)
        filled = trade(label + "AtFiniteBoundary", side, value, bound["accepted"])
        accepted(filled)
        assert filled["fill"]["inputExecuted"] == value
        assert all(
            row["before"]["spot"] == bound["state"]["spot"] for row in (failure, filled)
        )
        assert abs(bound["accepted"] - bound["refused"]) == 1

    finite("buy", "buy", 456_789_123)
    finite("sell", "sell", 234_567_891)
    trim = trade("leaveSaleDust", "sell", lambda s: s["alpha"] - 501)
    accepted(trim)
    assert 0 < trim["after"]["alpha"] <= 502
    rejected(trade("partialResidualExit", "sell", lambda s: s["alpha"] // 2))
    sweep = trade("fullResidualExit", "sell", lambda s: s["alpha"])
    accepted(sweep)
    assert sweep["after"]["alpha"] == 0 and sweep["fill"]["tao"] < sweep["feeRao"]
    report = overview(ref, "market")
    report["netuid"] = n
    report["fixture"] = (
        "Trading enabled on a funded AMM before emission activation to hold the pool fixed between price checks."
    )

    return report


def grading(ref):
    from bittensor.sp_core import Keypair
    from bittensor.wallet import Wallet

    n = ref.n
    for who in ("freshMiner", "entrant"):
        wallet = Wallet(who, path=str(ref.home / "wallets"))
        ck, hk = (
            Keypair.create_from_uri("//LocalEdge" + who + s) for s in ("Cold", "Hot")
        )
        if not wallet.coldkey_file.exists_on_device():
            wallet.coldkey_file.set_keypair(ck, encrypt=False)
            wallet._set_coldkeypub(ck, False)
            wallet.hotkey_file.set_keypair(hk, encrypt=False)
            wallet._set_hotkeypub(hk, False)
        ref.keys[who] = (ck, hk)
    names = ("owner", "validator", "first", "second", "miner", "freshMiner", "entrant")

    def once(label, fn):
        return ref.once("grading-" + label, fn)

    def perform(who, call, args, hot=True):
        initial = ref.height()
        tx = submit(ref, who, "SubtensorModule." + call, args, hot)
        if not tx.get("block_hash"):
            end = wait_until(
                ref.height, lambda h: h >= initial + 3, "local refusal observation"
            )
            signer = ref.keys[who][1 if hot else 0].ss58_address
            accts = [
                ref.st.query(("System", "Account"), [signer], block=h)
                for h in (initial, end)
            ]
            assert [(a["nonce"], a["data"]["free"]) for a in accts][0] == [
                (a["nonce"], a["data"]["free"]) for a in accts
            ][1]
            return dict(
                tx=tx,
                events=[],
                feeRao=0,
                height=end,
                before=state(initial),
                after=state(end),
                inclusion="none observed",
                signerAccounts=accts,
            )
        h, ev, fee = signed_events(ref, tx)
        return dict(
            tx=tx, events=ev, feeRao=fee, height=h, before=state(h - 1), after=state(h)
        )

    def state(h):
        block = ref.rpc("chain_getBlockHash", h)

        def read(field, *p):
            return ref.read(field, *p, at=h)

        keys = {who: ref.hot(who) for who in names}
        custodians = {
            who: read("Owner", key) or ref.keys[who][0].ss58_address
            for who, key in keys.items()
        }
        return dict(
            height=h,
            block=block,
            epoch=read("SubnetEpochIndex", n),
            uidHotkeys=[read("Keys", n, i) for i in range(2)],
            grant={
                who: ref.st.at(h).read(
                    "mech_weight_delegate", netuid=n, mechid=0, hotkey_ss58=k
                )
                for who, k in keys.items()
            },
            pending={who: read("WeightCommits", n, k) or [] for who, k in keys.items()},
            weights=[[list(pair) for pair in read("Weights", n, i)] for i in range(2)],
            permit=read("ValidatorPermit", n),
            incentive=read("Incentive", n),
            emission=read("Emission", n),
            dividends=read("Dividends", n),
            stakeOwner=custodians,
            stake={
                who: position(ref.rpc, n, k, custodians[who], block)
                for who, k in keys.items()
            },
        )

    def grant(label, authority):
        r = once(
            label,
            lambda: perform(
                authority,
                "set_mech_weight_delegate",
                dict(netuid=n, mecid=0, delegate=ref.hot("first")),
            ),
        )
        assert r["tx"]["success"] and r["after"]["grant"][authority] == ref.hot(
            "first"
        ), r
        return r

    def ensure_stake(who, amount):
        def execute():
            tx = submit(
                ref,
                who,
                "SubtensorModule.add_stake",
                dict(netuid=n, hotkey=ref.hot(who), amount_staked=int(amount) * 10**9),
            )
            assert tx["success"], tx
            h = ref.on_chain(tx)
            return dict(tx=tx, height=h)

        return once("stake-" + who, execute)

    def ready(who, uid):
        def check():
            h = ref.height()
            if (
                ref.read("Uids", n, ref.hot(who), at=h) == uid
                and ref.read("ValidatorPermit", n, at=h)[uid]
            ):
                return h

        return once(
            "permit-" + who,
            lambda: wait_until(check, bool, "validator permit for " + who, 350),
        )

    def commit(label, who, uid):
        def send():
            salt = list(
                hashlib.blake2b((ref.genesis + label).encode(), digest_size=16).digest()
            )

            def vec(nums):
                return bytes([len(nums) << 2]) + b"".join(
                    x.to_bytes(2, "little") for x in nums
                )

            data = (
                account(ref.hot(who))
                + n.to_bytes(2, "little")
                + vec([uid])
                + vec([65535])
                + vec(salt)
                + bytes(8)
            )
            digest = "0x" + hashlib.blake2b(data, digest_size=32).hexdigest()
            r = perform(
                "first",
                "commit_mechanism_weights_for",
                dict(netuid=n, mecid=0, hotkey=ref.hot(who), commit_hash=digest),
            )
            assert r["tx"]["success"], r["tx"]
            (q,) = [x for x in r["after"]["pending"][who] if x[0] == digest]
            return dict(
                **r, hash=digest, commitEpoch=q[1], destinationUid=uid, salt=salt
            )

        return once(label, send)

    def reveal(label, who, pending, success, wait=False):
        def send():
            if wait:
                earliest = pending["commitEpoch"] + ref.read("RevealPeriodEpochs", n)
                wait_until(
                    lambda: ref.read("SubnetEpochIndex", n),
                    lambda e: e >= earliest,
                    "reveal epoch",
                    420,
                )
            args = dict(
                netuid=n,
                mecid=0,
                hotkey=ref.hot(who),
                uids=[pending["destinationUid"]],
                values=[65535],
                salt=pending["salt"],
                version_key=0,
            )
            return perform("first", "reveal_mechanism_weights_for", args)

        r = once(label, send)
        assert bool(r["tx"].get("success")) == success, (label, r["tx"])
        if success:
            uid = r["after"]["uidHotkeys"].index(ref.hot(who))
            assert r["after"]["weights"][uid] == [[pending["destinationUid"], 65535]], r
            assert all(x[0] != pending["hash"] for x in r["after"]["pending"][who])
        else:
            assert r["before"]["weights"] == r["after"]["weights"]
        return r

    def rotate(label, cold, old, new):
        def execute():
            r = perform(
                cold,
                "swap_hotkey",
                dict(hotkey=ref.hot(old), new_hotkey=ref.hot(new), netuid=None),
                False,
            )
            assert r["tx"]["success"], r["tx"]
            assert r["before"]["uidHotkeys"][1] == ref.hot(old) and r["after"][
                "uidHotkeys"
            ][1] == ref.hot(new)
            return r

        return once(label, execute)

    def recycle(label, who):
        def execute():
            before = state(ref.height())
            attempts = []
            for _ in range(8):
                height = ref.height()
                if ref.read("Uids", n, ref.hot(who), at=height) == 1:
                    break
                tx = ref.net(who, "subnet", "register", ok=None)
                attempts.append(tx)
                if (
                    not tx.get("block_hash")
                    and isinstance(tx.get("error"), dict)
                    and tx["error"].get("name") in ("BadProof", "AncientBirthBlock")
                ):
                    continue
                end = time.monotonic() + 40
                while (
                    time.monotonic() < end
                    and ref.read("Uids", n, ref.hot(who), at=ref.height()) != 1
                ):
                    time.sleep(0.35)
            else:
                assert ref.read("Uids", n, ref.hot(who), at=ref.height()) == 1, attempts
            hi = ref.height()
            lo = hi - 1
            tx = dict(inclusions=attempts, confirmedAt=hi, uid=1)
            while ref.read("Keys", n, 1, at=lo) == ref.hot(who):
                lo -= 1
            return dict(
                registration=tx,
                beforeSubmission=before,
                before=state(lo),
                after=state(lo + 1),
                height=lo + 1,
            )

        return once(label, execute)

    def settlement(label, revealed, authority, dest):
        start = revealed["height"]
        epoch = revealed["after"]["epoch"]

        def execute():
            def next_epoch():
                h = ref.height()
                return (
                    h
                    if h > start and ref.read("SubnetEpochIndex", n, at=h) > epoch
                    else None
                )

            hi = wait_until(next_epoch, bool, "epoch after reveal for " + dest, 320)
            lo = start
            while hi - lo > 1:
                mid = (hi + lo) // 2
                if ref.read("SubnetEpochIndex", n, at=mid) <= epoch:
                    lo = mid
                else:
                    hi = mid
            before, after = state(hi - 1), state(hi)
            uid = after["uidHotkeys"].index(ref.hot(dest))
            auth_uid = after["uidHotkeys"].index(ref.hot(authority))
            assert after["weights"][auth_uid] == [[uid, 65535]], (uid, after)
            return dict(
                before=before,
                after=after,
                beneficiary=dest,
                credited=after["stake"][dest] - before["stake"][dest],
                beneficiaryUid=uid,
                incentive=after["incentive"][uid],
                authorityUid=auth_uid,
            )

        return once(label, execute)

    ref.once("start", lambda: ref.net("owner", "sudo", "start"))
    for who in ("freshMiner", "entrant"):
        once(
            "fundHot-" + who,
            lambda: ref.command(
                "owner", "wallet", "transfer", "--dest", ref.hot(who), "--amount", "2"
            ),
        )
    once(
        "fundCold-entrant",
        lambda: ref.command(
            "owner",
            "wallet",
            "transfer",
            "--dest",
            ref.keys["entrant"][0].ss58_address,
            "--amount",
            "100",
        ),
    )
    ref.config(
        "grading-twoPermits",
        "sudo_set_max_allowed_validators",
        netuid=n,
        max_allowed_validators=2,
    )
    ensure_stake("validator", "30")
    ready("validator", 1)
    ref.config("grading-tempo", "sudo_set_tempo", netuid=n, tempo=80)
    ref.config(
        "grading-delay", "sudo_set_commit_reveal_weights_interval", netuid=n, interval=2
    )
    grant("originalGrant", "validator")
    first = commit("beforeAuthorityRotation", "validator", 0)
    rot = rotate("authorityRotation", "validator", "validator", "second")
    assert (
        rot["before"]["pending"]["validator"]
        and not rot["after"]["pending"]["validator"]
        and not rot["after"]["pending"]["second"]
    )
    reveal("retiredAuthorityReveal", "validator", first, False)
    reveal("newAuthorityBeforeGrant", "second", first, False)
    grant("rotatedGrant", "second")
    reveal("oldGradeAfterRegrant", "second", first, False)
    good = commit("rotatedNewCommit", "second", 0)
    shown = reveal("rotatedNewReveal", "second", good, True, True)
    settlement("rotatedRowSettlement", shown, "second", "owner")
    ref.config(
        "grading-longAuthorityEvictionWindow",
        "sudo_set_commit_reveal_weights_interval",
        netuid=n,
        interval=35,
    )
    eviction = commit("beforeAuthorityEvictionLong", "second", 0)
    evicted = recycle("authorityUidReuse", "miner")
    assert evicted["before"]["epoch"] <= eviction["commitEpoch"] + 35 and any(
        item[0] == eviction["hash"] for item in evicted["before"]["pending"]["second"]
    )
    assert evicted["before"]["uidHotkeys"][1] == ref.hot("second") and evicted["after"][
        "uidHotkeys"
    ][1] == ref.hot("miner")
    reveal("evictedAuthorityReveal", "second", eviction, False)
    reveal("incomingBeforeGrant", "miner", eviction, False)
    grant("incomingGrant", "miner")
    reveal("incomingAfterRegrantOldGrade", "miner", eviction, False)
    # Registration can require multiple shield carriers. Give the orphan probe
    # an upcoming open epoch even when the real enrollment takes several epochs.
    probe_delay = max(2, ref.read("SubnetEpochIndex", n) - eviction["commitEpoch"] + 1)
    ref.config(
        "grading-normalWindowAfterEviction",
        "sudo_set_commit_reveal_weights_interval",
        netuid=n,
        interval=probe_delay,
    )

    def orphan_reveal():
        # Check authorization with an otherwise mature hash. A too-early call
        # alone cannot distinguish an expired grant from an unopened reveal window.
        target = eviction["commitEpoch"] + ref.read("RevealPeriodEpochs", n)
        wait_until(
            lambda: ref.read("SubnetEpochIndex", n),
            lambda e: e >= target,
            "orphan reveal epoch",
            420,
        )
        start = ref.height()
        signer = ref.hot("first")
        hk = ref.hot("second")

        def balance(h):
            return ref.st.query(("System", "Account"), [signer], block=h)

        tx = submit(
            ref,
            "first",
            "SubtensorModule.reveal_mechanism_weights_for",
            dict(
                netuid=n,
                mecid=0,
                hotkey=hk,
                uids=[0],
                values=[65535],
                salt=eviction["salt"],
                version_key=0,
            ),
            True,
        )
        end, events, fee = signed_events(ref, tx)
        return dict(
            tx=tx,
            events=events,
            feeRao=fee,
            hash=eviction["hash"],
            commitEpoch=eviction["commitEpoch"],
            interval=ref.read("RevealPeriodEpochs", n, at=start),
            startEpoch=ref.read("SubnetEpochIndex", n, at=start),
            endEpoch=ref.read("SubnetEpochIndex", n, at=end),
            startBlock=ref.rpc("chain_getBlockHash", start),
            endBlock=ref.rpc("chain_getBlockHash", end),
            before=balance(start),
            after=balance(end),
            orphanQueue=ref.read("WeightCommits", n, hk, at=end),
            oldGrant=ref.st.at(end).read(
                "mech_weight_delegate", netuid=n, mechid=0, hotkey_ss58=hk
            ),
            roster=ref.read("Keys", n, 1, at=end),
        )

    orphan = once("evictedOpenWindowReveal", orphan_reveal)
    assert (
        orphan["hash"] == eviction["hash"]
        and orphan["startEpoch"]
        == orphan["endEpoch"]
        == orphan["commitEpoch"] + orphan["interval"]
    )
    assert (
        orphan["tx"]["error"]["name"] == "NotMechWeightDelegate"
        and orphan["oldGrant"] is None
    )
    assert orphan["after"]["nonce"] == orphan["before"]["nonce"] + 1
    if orphan["interval"] != 2:
        ref.config(
            "grading-restoreTwoEpochWindow",
            "sudo_set_commit_reveal_weights_interval",
            netuid=n,
            interval=2,
        )
    ensure_stake("miner", "30")
    ready("miner", 1)
    fresh = commit("incomingNewCommit", "miner", 0)
    shown = reveal("incomingNewReveal", "miner", fresh, True, True)
    settlement("incomingSettlement", shown, "miner", "owner")
    # Same two UIDs, but the protected owner now validates a grade addressed to
    # the other UID. The grantor and its delegate remain fixed during each change.
    ensure_stake("owner", "150")
    ready("owner", 0)
    grant("stableOwnerGrant", "owner")
    moving = commit("beforeDestinationRotation", "owner", 1)
    shifted = rotate("destinationRotation", "miner", "miner", "freshMiner")
    assert shifted["before"]["pending"]["owner"] == shifted["after"]["pending"]["owner"]
    assert (
        shifted["before"]["grant"]["owner"]
        == shifted["after"]["grant"]["owner"]
        == ref.hot("first")
    )
    shown = reveal("destinationRotationReveal", "owner", moving, True, True)
    paid = settlement("destinationRotationSettlement", shown, "owner", "freshMiner")
    assert paid["credited"] > 0 and paid["incentive"] > 0
    moving = commit("beforeDestinationEviction", "owner", 1)
    recycled = recycle("destinationUidReuse", "entrant")
    assert recycled["before"]["uidHotkeys"][1] == ref.hot("freshMiner") and recycled[
        "after"
    ]["uidHotkeys"][1] == ref.hot("entrant")
    assert (
        recycled["before"]["pending"]["owner"] == recycled["after"]["pending"]["owner"]
    )
    assert any(
        row[0] == moving["hash"] for row in recycled["after"]["pending"]["owner"]
    )
    assert (
        recycled["before"]["grant"]["owner"]
        == recycled["after"]["grant"]["owner"]
        == ref.hot("first")
    )
    assert (
        recycled["after"]["stake"]["entrant"] == 0
        and recycled["after"]["incentive"][1] == 0
    )
    assert not any(
        uid == 1 and weight for uid, weight in recycled["after"]["weights"][0]
    )
    shown = reveal("destinationReuseReveal", "owner", moving, True, True)
    assert not any(uid == 1 and weight for uid, weight in shown["before"]["weights"][0])
    stale_epoch = settlement("destinationReuseSettlement", shown, "owner", "entrant")
    assert stale_epoch["credited"] == stale_epoch["incentive"] == 0
    clean = commit("freshDestinationCommit", "owner", 1)
    valid = reveal("freshDestinationReveal", "owner", clean, True, True)

    def settlement_while_pending():
        # A fresh commitment updates validator activity immediately. Sample every
        # epoch boundary before its reveal, when the previous public row is still in force.
        start = clean["height"]
        end = valid["height"]
        touched = {start - 1, start, end - 1, end}
        for epoch in range(clean["after"]["epoch"] + 1, valid["after"]["epoch"] + 1):
            lo, hi = start, end
            while hi - lo > 1:
                mid = (lo + hi) // 2
                if ref.read("SubnetEpochIndex", n, at=mid) < epoch:
                    lo = mid
                else:
                    hi = mid
            touched.update((hi - 1, hi))
        target = ref.hot("entrant")
        cold = ref.keys["entrant"][0].ss58_address
        observations = []
        for h in sorted(touched):
            b = ref.rpc("chain_getBlockHash", h)
            observations.append(
                dict(
                    height=h,
                    block=b,
                    epoch=ref.read("SubnetEpochIndex", n, at=h),
                    lastUpdate=ref.read("LastUpdate", n, at=h),
                    uid1RegisteredAt=ref.read("BlockAtRegistration", n, 1, at=h),
                    row=[list(pair) for pair in ref.read("Weights", n, 0, at=h)],
                    incentive=ref.read("Incentive", n, at=h),
                    emission=ref.read("Emission", n, at=h),
                    entrantAlpha=position(ref.rpc, n, target, cold, b),
                    commits=ref.read("WeightCommits", n, ref.hot("owner"), at=h) or [],
                )
            )
        return observations

    observations = once("freshCommitToRevealTimeline", settlement_while_pending)
    initial, updated = observations[:2]
    assert (
        initial["lastUpdate"][0]
        == moving["height"]
        < updated["uid1RegisteredAt"]
        < updated["lastUpdate"][0]
        == clean["height"]
    )
    assert initial["entrantAlpha"] == updated["entrantAlpha"] == 0
    assert all(item["row"] == [[1, 65535]] for item in observations)
    receipts = [
        item
        for item in observations
        if item["commits"] and item["entrantAlpha"] > 0 and item["incentive"][1] > 0
    ]
    assert receipts and all(
        item["height"] < valid["height"]
        and any(q[0] == clean["hash"] for q in item["commits"])
        for item in receipts
    )
    control = settlement("freshDestinationSettlement", valid, "owner", "entrant")
    assert control["credited"] > 0 and control["incentive"] > 0, control
    result = overview(ref, "grading")
    result["measuredHotkeys"] = {who: ref.hot(who) for who in names}
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=["setup", "market", "grading"])
    parser.add_argument(
        "--port", type=int, help="resume a locally running pinned chain on loopback"
    )
    parser.add_argument(
        "--home", type=Path, help="private wallet and checkpoint directory for resume"
    )
    parser.add_argument("--btcli", type=Path, required=True)
    parser.add_argument("--output", type=Path)
    opts = parser.parse_args()
    if not __debug__:
        parser.error("run with Python assertions enabled")
    if opts.operation != "setup" and not opts.output:
        parser.error("--output is required to record finalized evidence")
    if bool(opts.port) != bool(opts.home) or (
        opts.operation == "setup" and not opts.port
    ):
        parser.error("an existing devnet requires both --port and --home")

    def run(port, home):
        ref = Reference(port, home, opts.btcli)
        setup(ref)
        if opts.operation != "setup":
            case = market if opts.operation == "market" else grading
            receipt = case(ref)
            opts.output.write_text(json.dumps(receipt, indent=2) + "\n")

    if opts.port:
        opts.home.mkdir(parents=True, exist_ok=True, mode=0o700)
        run(opts.port, opts.home)
    else:
        with (
            tempfile.TemporaryDirectory(prefix="bt-edge-wallets-") as home,
            official_node("silt-bt-edge-" + secrets.token_hex(5)) as port,
        ):
            run(port, Path(home))
