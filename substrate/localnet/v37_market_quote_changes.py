"""Hold a genuinely signed v37 wallet transaction while an independent maker changes liquidity."""

import argparse
import hashlib
import io
import json
import os
import re
import runpy
import sys
from contextlib import redirect_stdout
from decimal import Decimal
from pathlib import Path
from unittest.mock import patch

from sdk_graded_work import Chain
from sdk_wallet import extrinsic_bytes
from v37_market_fill_edges import (
    EXPECTED_CODE,
    FEE,
    LOT,
    MAKER_A,
    MAKER_B,
    TAKER,
    amount,
    check_balances,
    market_state,
    verify_escrow,
)
from v37_stake_identity_edges import (
    ASSET,
    SYMBOL,
    finish,
    paid,
    registered_subnet,
    require,
    save,
    wait_for,
)

SCENARIO = "Silt v37 market preview, signing, intervening liquidity change and inclusion"


class HeldAtSubmission(Exception):
    """The real wallet has signed. The rehearsal owns when those bytes are handed to RPC."""


def wallet_hold(fx, home, cli, wallet, arguments, immediate=None):
    """Observe standard preparations and stop the signed transaction just before Chain.submit sends to RPC."""
    recorded = []
    signed = []
    real_prepare = Chain.prepare

    def observed_prepare(chain, *args, **kwargs):
        reviewed = real_prepare(chain, *args, **kwargs)
        recorded.append({k: reviewed[k] for k in ("height", "block", "nonce", "account", "action")})
        return reviewed

    def hold(chain, envelope):
        require(
            chain.genesis == fx.chain.genesis and not signed, "unexpected signing chain or second submission"
        )
        signed.append(envelope)
        raise HeldAtSubmission

    def cli_entry(*flags):
        opts = [
            str(cli),
            "--json",
            "--home",
            str(home / "wallets"),
            "--rpc",
            fx.chain.endpoint,
            "--genesis",
            fx.chain.genesis,
            "--wallet-bin",
            str(wallet),
            "--account",
            TAKER,
            *map(str, arguments),
            *flags,
        ]
        output = io.StringIO()
        with patch.object(sys, "argv", opts), redirect_stdout(output):
            runpy.run_path(str(cli), run_name="__main__")
        return json.loads(output.getvalue())

    with patch.object(Chain, "prepare", observed_prepare), patch.object(Chain, "submit", hold):
        if immediate is None:
            public_preview = cli_entry("--dry-run")
            require(public_preview["state"] == "preview" and not signed, "dry-run signed or submitted")
            try:
                cli_entry("--yes")
            except HeldAtSubmission:
                pass
            source = "siltcli stake dry-run, followed by ordinary siltcli confirmation and native signing"
        else:
            key = home / "wallets/accounts" / TAKER / "wallet.key"
            preview = fx.chain.prepare(key, immediate)
            side = immediate["Paid"]["call"]["Market"]["Immediate"]["side"]
            public_preview = fx.cli(
                TAKER,
                "market",
                "book",
                SYMBOL,
                "--side",
                "ask" if side == "Buy" else "bid",
                "--at",
                preview["block"],
            )
            try:
                fx.chain.send(key, immediate)
            except HeldAtSubmission:
                pass
            source = "siltcli book read and native SDK prepare/sign of an explicit immediate-or-cancel call"

    require(len(signed) == 1 and len(recorded) == 2, "expected two real preparations and one signature")
    preview, signing = recorded
    require(
        all(preview[k] == signing[k] for k in ("account", "nonce", "action")),
        "confirmation changed the reviewed action",
    )
    envelope = signed[0]
    require(
        envelope["nonce"] == signing["nonce"]
        and envelope["account"].removeprefix("0x") == bytes(signing["account"]).hex(),
        "signed account/nonce differ from review",
    )
    wire = extrinsic_bytes(envelope["extrinsic"])
    require(
        envelope["extrinsic_hash"] == "0x" + hashlib.blake2b(wire, digest_size=32).hexdigest(),
        "wrong signed hash",
    )
    return {
        "source": source,
        "review": public_preview,
        "preview": preview,
        "signing": signing,
        "envelope": envelope,
        "signedWireSha256": hashlib.sha256(wire).hexdigest(),
    }


def priced_depth(action, state):
    """Replay price priority in the two controlled maker books for the already signed terms."""
    (family,) = action["Paid"]["call"].values()
    ((variant, terms),) = family.items()
    immediate = variant == "Immediate"
    buy = terms["side"] == "Buy" if immediate else variant == "BuyAndStake"
    cap = terms["price"] if immediate else terms["max_price" if buy else "min_price"]
    wanted = terms["quantity"] if immediate else terms["amount"]
    minimum = terms["min_fill"] if immediate else wanted
    budget = terms.get("max_spend", 2**64 - 1)
    filled = native = 0
    for order in state["orders"]["asks" if buy else "bids"]:
        price = order["price"]
        if (buy and price > cap) or (not buy and price < cap):
            break
        lots = min(order["alpha"], wanted - filled) // LOT
        if buy:
            lots = min(lots, (budget - native) // price)
        filled += lots * LOT
        native += lots * price
    return {
        "requestedAlpha": wanted,
        "minimumFillAlpha": minimum,
        "fillableAlpha": filled,
        "nativeForAvailableLots": native,
        "canMeetMinimum": filled >= minimum,
    }


def verify_stake_shares(fx, row, principal):
    """Reconcile exact market input/output to pool custody and the holder's redeemable share value."""

    def snapshot(at):
        pools = fx.query("SubnetValidators", at, after=None, limit=5)["entries"]
        (pool,) = [value for account, value in pools if account == fx.operator]
        member = fx.query("SubnetPosition", at, holder=fx.identity(TAKER), validator=fx.operator)
        return {
            "poolStake": pool["stake"],
            "poolShares": pool["shares"],
            "memberShares": member["shares"],
            "deposited": member["deposited"],
            "withdrawn": member["withdrawn"],
            "redeemable": member["stake"],
            "totalCustody": fx.query("StakingCustody", at)["subnet_staked"],
        }

    before, after = snapshot(row["parent"]), snapshot(row["block"])
    require(
        after["poolStake"] - before["poolStake"]
        == after["totalCustody"] - before["totalCustody"]
        == principal,
        "market quantity differs from pool or subnet custody change",
    )
    require(
        int(after["deposited"]) - int(before["deposited"]) == max(0, principal)
        and int(after["withdrawn"]) - int(before["withdrawn"]) == max(0, -principal),
        "wrong stake principal ledger",
    )
    shares = int(before["poolShares"])
    stake = before["poolStake"]
    require(stake > 0 and shares > 0, "expected funded share pool")
    change = principal * shares // stake  # floor on entry, ceil the absolute share debit on a partial exit
    require(
        int(after["poolShares"]) - shares
        == int(after["memberShares"]) - int(before["memberShares"])
        == change,
        "wrong share mint or burn",
    )
    for snap in (before, after):
        require(
            int(snap["memberShares"]) * snap["poolStake"] // int(snap["poolShares"]) == snap["redeemable"],
            "redeemable amount differs from share ratio",
        )
    return {"principal": principal, "before": before, "after": after}


def run(network, home, wallet, cli):
    fx = registered_subnet(network, home, wallet, cli, SCENARIO)
    require(fx.report["runtimeCode"] == EXPECTED_CODE, "wrong v37 Wasm")
    states = market_state(fx)
    controls = fx.report.setdefault("heldTransactions", {})
    fx.report["parameters"] = {
        "lotAlphaGrains": LOT,
        "networkFeeGrains": FEE,
        "makerA": MAKER_A,
        "makerB": MAKER_B,
        "taker": TAKER,
        "operator": fx.stable,
    }
    wait_for(
        lambda: fx.query("Holding", account=fx.identity("owner"))["balance"],
        lambda b: b >= 12_000_000,
        "bootstrap liquidity",
    )
    # Hold emission settlement off during the short comparisons, so a concurrent dividend
    # cannot mask a market debit in the wallet or its stake account.
    fx.command("scheduleLongEpoch", "owner", "subnet", "mode", SYMBOL, "--mode", "Yuma", "--tempo", 10000)
    wait_for(
        lambda: fx.query("SubnetEpoch")["config"]["tempo"], lambda v: v == 10000, "long epoch activation"
    )
    for label, role, qty in (("fundLiquidity", MAKER_A, 8_000_000), ("fundTakerAlpha", TAKER, 4_000_000)):
        row = fx.command(
            label,
            "owner",
            "subnet",
            "transfer-alpha",
            SYMBOL,
            amount(qty),
            "--to",
            fx.address(role),
            observe=states,
        )
        check_balances(row, liquid={role: qty})

    def market(label, role, variant, **fields):
        row = fx.signed(label, role, paid("Market", variant, asset=ASSET, **fields), states)
        require(not row["error"], f"{label}: {row['error']}")
        return row

    def place(label, role, side, quantity, price, previous=None):
        if previous is None:
            row = market(label, role, "Passive" + side, quantity=quantity, price=price)
        else:
            row = market(label, role, "Replace", id=previous, side=side, quantity=quantity, price=price)
        orders = row["stateAfter"]["orders"]["asks" if side == "Sell" else "bids"]
        matches = [o["id"] for o in orders if (o["maker"], o["price"], o["alpha"]) == (role, price, quantity)]
        require(len(matches) == 1, "expected replacement price and quantity")
        prior_orders = row["stateBefore"]["orders"]["asks" if side == "Sell" else "bids"]
        prior_order = next((o for o in prior_orders if o["id"] == previous), None)
        require((prior_order is None) == (previous is None), "incorrect original order ID")
        if side == "Sell":
            reserved = quantity - (prior_order["alpha"] if prior_order else 0)
            check_balances(row, liquid={role: -reserved}, asks=reserved)
        else:
            locked = (prior_order["alpha"] // LOT * prior_order["price"]) if prior_order else 0
            reserved = quantity // LOT * price - locked
            check_balances(row, free={role: -reserved}, bids=reserved)
        return row, matches[0]

    def release(
        name, change, *, args=(), immediate=None, err=None, free=None, liquid=None, stake=0, asks=0, bids=0
    ):
        # Keep unsigned reviews and a single signed envelope in the private run directory.
        # On retry, always reuse these exact bytes; the original signer is not called again.
        hold_path = home / (name + ".json")
        if not hold_path.is_file():
            saved = wallet_hold(fx, home, cli, wallet, args, immediate)
            saved["headAtHold"] = fx.chain.head()[1]
            saved["atHold"] = states(saved["headAtHold"])
            require(
                fx.native(TAKER, saved["headAtHold"])["nonce"] == saved["envelope"]["nonce"],
                "held nonce advanced",
            )
            save(hold_path, saved)
        saved = json.loads(hold_path.read_bytes())
        wire = extrinsic_bytes(saved["envelope"]["extrinsic"])
        digest = hashlib.sha256(wire).hexdigest()
        require(digest == saved["signedWireSha256"], "held bytes changed")
        intervention = change()
        height = intervention["height"]
        before_intervention = intervention["stateBefore"]
        require(
            fx.chain.call("chain_getBlockHash", height) == intervention["block"]
            and int(fx.chain.call("chain_getHeader", saved["headAtHold"])["number"], 16) < height
            and intervention["signer"] != TAKER
            and intervention["fee"] == FEE
            and fx.native(TAKER, intervention["block"])["nonce"] == saved["envelope"]["nonce"],
            "intervention not between signing and inclusion",
        )
        require(
            saved["atHold"]["orders"] == before_intervention["orders"]
            and before_intervention["orders"] != intervention["stateAfter"]["orders"],
            "missing independent change in liquidity",
        )
        action = saved["signing"]["action"]
        initial_depth = priced_depth(action, saved["atHold"])
        changed_depth = priced_depth(action, intervention["stateAfter"])
        require(
            initial_depth["fillableAlpha"] == initial_depth["requestedAlpha"]
            and changed_depth["canMeetMinimum"] == (err is None),
            "expected depth change contradicts outcome",
        )
        if immediate is None:
            review = saved["review"]
            quoted = re.findall(r"([0-9.]+) SILT", review["effect"])
            require(
                review["fee_grains"] == FEE
                and len(quoted) == 1
                and Decimal(quoted[0]) * 10**9 == initial_depth["nativeForAvailableLots"]
                and Decimal(review["quantity"].split()[0]) * 10**9 == initial_depth["requestedAlpha"],
                "displayed stake quote differs from the funded orders at signing",
            )
        if name not in fx.report["cases"]:
            at = fx.chain.head()[1]
            if fx.native(TAKER, at)["nonce"] == saved["envelope"]["nonce"]:
                returned = fx.chain.submit(saved["envelope"])
                require(
                    returned == saved["envelope"]["extrinsic_hash"], "RPC returned wrong transaction hash"
                )
            tx = fx.chain.wait(saved["envelope"], height, parent=intervention["block"])
            fx.track(name, TAKER, tx, states)
        row = fx.report["cases"][name]
        require(
            row["height"] > height
            and row["extrinsicHash"] == saved["envelope"]["extrinsic_hash"]
            and row["before"]["nonce"] == saved["envelope"]["nonce"]
            and row["error"] == err
            and row["stateBefore"] == intervention["stateAfter"],
            f"{name}: invalid outcome or extra market activity",
        )
        if stake:
            row["stakeAccounting"] = verify_stake_shares(fx, row, stake)
            stake = (
                row["stakeAccounting"]["after"]["redeemable"] - row["stakeAccounting"]["before"]["redeemable"]
            )
        check_balances(row, free=free, liquid=liquid, stake=stake, asks=asks, bids=bids)
        if err:
            require(row["stateBefore"]["orders"] == row["stateAfter"]["orders"], "refused order moved funds")
        actual = [
            extrinsic_bytes(v) for v in fx.chain.call("chain_getBlock", row["block"])["block"]["extrinsics"]
        ]
        require(
            actual.count(wire) == 1, "the originally signed bytes do not appear exactly once in the block"
        )
        controls[name] = {
            k: saved[k]
            for k in ("source", "review", "preview", "signing", "headAtHold", "atHold", "signedWireSha256")
        }
        controls[name].update(
            fillableAtSigning=initial_depth,
            fillableAfterChange=changed_depth,
            independentChangeHash=intervention["extrinsicHash"],
            changedInBlock=intervention["block"],
            changedAt=height,
            signedTxId=saved["envelope"]["tx_id"],
            signedWireBytes=len(wire),
            releasedWireSha256=digest,
            includedWireSha256=hashlib.sha256(actual[actual.index(wire)]).hexdigest(),
            includedAt=row["height"],
            rawSignedExtrinsic=saved["envelope"]["extrinsic"],
        )
        save(fx.checkpoint, fx.report)
        return row

    ref = ("--netuid", fx.uid, "--hotkey", fx.address("miner/default"))

    def stake_trade(verb, qty, price):
        return (
            "stake",
            verb,
            *ref,
            "--amount",
            amount(qty),
            "--max-price" if verb == "add" else "--min-price",
            price,
        )

    def replacement(label, role, side, qty, old_price, new_price, prior_id):
        row, _ = place(label, role, side, qty, new_price, prior_id)
        if side == "Buy":
            delta = qty // LOT * (new_price - old_price)
            check_balances(row, free={role: -delta}, bids=delta)
        else:
            check_balances(row)
        return row

    _, ask = place("initialAsk", MAKER_A, "Sell", 2_000_000, 1000)
    release(
        "buyAfterAskMovesAboveCap",
        lambda: replacement("raiseAsk", MAKER_A, "Sell", 2_000_000, 1000, 1001, ask),
        args=stake_trade("add", 2_000_000, 1000),
        err="insufficient funded asks within purchase limits",
    )
    _, ask = place("raiseAsk", MAKER_A, "Sell", 2_000_000, 1001, ask)
    release(
        "buyAfterAskImproves",
        lambda: replacement("lowerAsk", MAKER_A, "Sell", 2_000_000, 1001, 990, ask),
        args=stake_trade("add", 2_002_000, 1001),
        free={TAKER: -1_980_000, MAKER_A: 1_980_000},
        stake=2_000_000,
        asks=-2_000_000,
    )
    _, bid = place("initialBid", MAKER_B, "Buy", 2_000_000, 950)
    release(
        "sellAfterBidMovesBelowFloor",
        lambda: replacement("lowerBid", MAKER_B, "Buy", 2_000_000, 950, 949, bid),
        args=stake_trade("remove", 1_000_000, 950),
        err="immediate order minimum fill unavailable",
    )
    _, bid = place("lowerBid", MAKER_B, "Buy", 2_000_000, 949, bid)
    improved = release(
        "sellAfterBidImproves",
        lambda: replacement("raiseBid", MAKER_B, "Buy", 2_000_000, 949, 1100, bid),
        args=stake_trade("remove", 1_000_000, 949),
        free={TAKER: 1_100_000},
        liquid={MAKER_B: 1_000_000},
        stake=-1_000_000,
        bids=-1_100_000,
    )
    remaining = improved["stateAfter"]["orders"]["bids"]
    require(len(remaining) == 1 and remaining[0]["alpha"] == 1_000_000, "improved bid residue")
    cleared = market("clearImprovedBid", MAKER_B, "Cancel", id=remaining[0]["id"])
    check_balances(cleared, free={MAKER_B: 1_100_000}, bids=-1_100_000)

    def ioc(side, price, qty, minimum):
        return paid(
            "Market", "Immediate", asset=ASSET, side=side, quantity=qty, price=price, min_fill=minimum
        )

    one = 1_000_000
    for side, price, maker, competitor in (("Buy", 990, MAKER_A, MAKER_B), ("Sell", 975, MAKER_B, MAKER_A)):
        opposite = "Sell" if side == "Buy" else "Buy"
        prior = None
        for strict in (True, False):
            tag = side + ("Strict" if strict else "Partial")
            _, prior = place("liquidity" + tag, maker, opposite, 2_000_000, price, prior)
            native = one // LOT * price

            def changed(tag=tag, side=side, competitor=competitor, price=price, native=native, maker=maker):
                row = market(
                    "competing" + tag,
                    competitor,
                    "Immediate",
                    side=side,
                    price=price,
                    quantity=one,
                    min_fill=one,
                )
                if side == "Buy":
                    check_balances(
                        row, free={competitor: -native, maker: native}, liquid={competitor: one}, asks=-one
                    )
                else:
                    check_balances(
                        row, free={competitor: native}, liquid={competitor: -one, maker: one}, bids=-native
                    )
                return row

            changes = {}
            if not strict:
                changes = (
                    {"free": {TAKER: -native, maker: native}, "liquid": {TAKER: one}, "asks": -one}
                    if side == "Buy"
                    else {"free": {TAKER: native}, "liquid": {TAKER: -one, maker: one}, "bids": -native}
                )
            last = release(
                "held" + tag,
                changed,
                immediate=ioc(side, price, 2 * one, 2 * one if strict else one),
                err="immediate order minimum fill unavailable" if strict else None,
                **changes,
            )
            rows = last["stateAfter"]["orders"]["asks" if side == "Buy" else "bids"]
            require(
                len(rows) == int(strict) and (not strict or rows[0]["alpha"] == one),
                "IOC left wrong collateral",
            )
    verify_escrow(fx)
    return finish(fx, last, home)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for field in ("network", "home", "wallet", "cli", "output"):
        p.add_argument("--" + field, type=Path, required=True)
    a = p.parse_args()
    os.umask(0o077)
    save(a.output, run(a.network.resolve(), a.home.resolve(), a.wallet.resolve(), a.cli.resolve()))
