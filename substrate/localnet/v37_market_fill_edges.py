"""Measure exact and partial order execution on a fresh, disposable v37 four-validator chain."""

import argparse
import hashlib
import os
import re
import struct
from decimal import Decimal
from pathlib import Path

from v37_stake_identity_edges import (
    ASSET,
    SYMBOL,
    UNIT,
    finish,
    paid,
    registered_subnet,
    require,
    save,
    wait_for,
)

SCENARIO = "Silt v37 multi-level stake trading, limits and lot dust"
EXPECTED_CODE = "0xef402870d8e93f291b1eb17d3d31512c64fd40f80075fe2bf7046fd2f3a99638"
MAKER_A, MAKER_B, TAKER = "entrant", "successor/default", "trader"
ROLES = (MAKER_A, MAKER_B, TAKER)
LOT = 1000
FEE = 1_000_000


def amount(grains):
    return format(Decimal(grains) / UNIT, "f")


def verify_evidence(fx):
    """Check stake CLI reviews against their numeric intent and orders against the raw market ledger."""
    previews = fx.report["cliPreviews"]
    quotes = {
        "buyBudgetOneBelowQuotesFewerLots": (3_999_000, 4_032_983),
        "buyTwoLevelsAtLimit": (4_000_000, 4_034_000),
        "sellTwoLevelsAtLimit": (2_000_000, 1_945_000),
        "buyOneLotWithOneGrainChange": (1_000, 1_017),
        "sellAllWholeLots": (2_001_000, 1_920_960),
    }
    for label, (alpha, native) in quotes.items():
        row = previews[label]
        quoted_silt = re.findall(r"([0-9.]+) SILT", row["effect"])
        require(
            row["state"] == "preview" and row["genesis"] == fx.chain.genesis and row["fee_grains"] == FEE,
            f"{label}: wrong fee or chain",
        )
        require(
            len(quoted_silt) == 1
            and Decimal(quoted_silt[0]) * UNIT == native
            and Decimal(row["quantity"].split()[0]) * UNIT == alpha,
            f"{label}: wrong stake quote",
        )
        if "total_grains" in row:
            require(row["total_grains"] == native + FEE, "quoted debit excludes fee")
    remainder = previews["sellAllWholeLots"]
    require(
        Decimal(remainder["remaining_alpha"].split()[0]) * UNIT == 501
        and "subnet withdraw" in remainder["in_kind_exit"],
        "missing residual and recovery instructions",
    )

    verify_escrow(fx)


def verify_escrow(fx):
    # FRAME twox_128("SiltMarket") ++ twox_128("BookState") ++ Blake2_128Concat(SCALE AssetId).
    prefix = "bda5f2c280942aee81814a31abfb6142b7f4a411fa9eb77f4cf26fccad0e0393"
    encoded = bytes([len(ASSET) << 2, *ASSET])
    key = "0x" + prefix + hashlib.blake2b(encoded, digest_size=16).hexdigest() + encoded.hex()
    blocks = {}
    for row in fx.report["cases"].values():
        if "stateBefore" not in row:
            continue
        for field, at in (("stateBefore", row["parent"]), ("stateAfter", row["block"])):
            snapshot = row[field]
            if at not in blocks:
                raw = fx.chain.call("state_getStorage", key, at)
                blocks[at] = struct.unpack("<QQQQ", bytes.fromhex(raw[2:])) if raw else (0, 0, 0, 0)
            _, bids, asks, alpha = blocks[at]
            require(
                (bids, asks, alpha)
                == (
                    len(snapshot["orders"]["bids"]),
                    len(snapshot["orders"]["asks"]),
                    snapshot["alphaInRestingAsks"],
                ),
                "raw custody ledger differs from resting orders",
            )
            snapshot["storedAskEscrowAlpha"] = alpha
    fx.report["askEscrowStorage"] = {"key": key, "finalizedStatesChecked": len(blocks)}


def market_state(fx):
    owners = {bytes(fx.identity(role)).hex(): role for role in ROLES}

    def state(at):
        book = fx.query("Book", at)
        orders = {
            side: [
                {
                    "id": o["id"],
                    "maker": owners[bytes(o["owner"]).hex()],
                    "price": o["price"],
                    "alpha": o["remaining"],
                }
                for o in book[side]
            ]
            for side in ("bids", "asks")
        }
        escrow = fx.chain.query("Supply", at)["bids"]
        require(
            escrow == sum(o["alpha"] // LOT * o["price"] for o in orders["bids"]),
            "native escrow differs from funded bids",
        )
        holders = {
            role: {
                "free": fx.native(role, at)["free"],
                "liquid": fx.query("Holding", at, account=fx.identity(role))["balance"],
            }
            for role in ROLES
        }
        stake = fx.query("SubnetPosition", at, holder=fx.identity(TAKER), validator=fx.operator)["stake"]
        return {
            "holders": holders,
            "stake": stake,
            "orders": orders,
            "nativeBidEscrow": escrow,
            "alphaInRestingAsks": sum(o["alpha"] for o in orders["asks"]),
        }

    return state


def check_balances(row, *, free=None, liquid=None, stake=0, asks=0, bids=0):
    before, after = row["stateBefore"], row["stateAfter"]
    require(
        row["fee"] == FEE and row["after"]["nonce"] == row["before"]["nonce"] + 1,
        "unexpected transaction fee or nonce",
    )
    for role in ROLES:
        for field, deltas in (("free", free or {}), ("liquid", liquid or {})):
            expected = deltas.get(role, 0) - (FEE if field == "free" and row["signer"] == role else 0)
            actual = after["holders"][role][field] - before["holders"][role][field]
            require(actual == expected, f"{role} {field}: expected {expected}, observed {actual}")
    require(after["stake"] - before["stake"] == stake, "unexpected stake change")
    require(after["nativeBidEscrow"] - before["nativeBidEscrow"] == bids, "wrong bid escrow change")
    require(after["alphaInRestingAsks"] - before["alphaInRestingAsks"] == asks, "wrong ask collateral change")


def run(network, home, wallet, cli):
    fx = registered_subnet(network, home, wallet, cli, SCENARIO)
    require(fx.report["runtimeCode"] == EXPECTED_CODE, "unexpected v37 runtime hash")
    fx.report["parameters"] = {
        "alphaLotGrains": LOT,
        "nativeGrainsPerSilt": UNIT,
        "makerA": MAKER_A,
        "makerB": MAKER_B,
        "taker": TAKER,
        "operator": fx.stable,
    }
    state = market_state(fx)
    reference = ["--netuid", fx.uid, "--hotkey", fx.address("miner/default")]

    check = check_balances

    def submit(label, role, action):
        row = fx.signed(label, role, action, state)
        require(row["error"] is None, f"{label}: {row['error']}")
        return row

    def fail(label, action, reason):
        row = fx.signed(label, TAKER, action, state)
        require(
            row["error"] == reason and row["stateBefore"]["orders"] == row["stateAfter"]["orders"],
            f"{label}: unexpected success or changed resting orders",
        )
        check(row)

    def place(label, role, side, lots, price):
        quantity = lots * LOT
        row = submit(
            label, role, paid("Market", "Passive" + side, asset=ASSET, quantity=quantity, price=price)
        )
        value = lots * price
        if side == "Sell":
            check(row, asks=quantity, liquid={role: -quantity})
        else:
            check(row, bids=value, free={role: -value})

    def buy(quantity, price, budget):
        return paid(
            "Delegation",
            "BuyAndStake",
            asset=ASSET,
            validator=fx.operator,
            amount=quantity,
            max_price=price,
            max_spend=budget,
        )

    def sell(quantity, price):
        return paid(
            "Delegation",
            "WithdrawAndSell",
            asset=ASSET,
            validator=fx.operator,
            amount=quantity,
            min_price=price,
        )

    def ioc(side, qty, price, minimum):
        return paid(
            "Market", "Immediate", asset=ASSET, side=side, quantity=qty, price=price, min_fill=minimum
        )

    def trade(verb, requested, price):
        flag = "--max-price" if verb == "add" else "--min-price"
        size = ["--all"] if requested is None else ["--amount", amount(requested)]
        return ["stake", verb, *reference, *size, flag, price]

    def preflight(label, args, expected):
        row = fx.refuse(label, TAKER, *args)
        require(expected in row["error"] and row["before"] == row["after"], f"{label}: {row['error']}")

    def preview(label, args):
        evidence = fx.report.setdefault("cliPreviews", {})
        if label not in evidence:
            reviewed = fx.cli(TAKER, *args, "--dry-run")
            evidence[label] = reviewed
            save(fx.checkpoint, fx.report)
        return evidence[label]

    def exact(label, args):
        preview(label, args)
        return fx.command(label, TAKER, *args, observe=state)

    def book(row, side, orders):
        actual = [(o["maker"], o["price"], o["alpha"]) for o in row["stateAfter"]["orders"][side]]
        require(actual == orders, f"{side}: expected {orders}, observed {actual}")

    # Only unregistered makers provide liquidity. Their wallet balances have no subnet emissions.
    wait_for(
        lambda: fx.query("Holding", account=fx.identity("owner"))["balance"],
        lambda v: v >= 22_000_000,
        "bootstrap alpha",
    )
    for label, role, qty in (
        ("fundMakerA", MAKER_A, 10_000_000),
        ("fundMakerB", MAKER_B, 10_000_000),
        ("fundTakerDust", TAKER, 2501),
    ):
        row = fx.command(
            label,
            "owner",
            "subnet",
            "transfer-alpha",
            SYMBOL,
            amount(qty),
            "--to",
            fx.address(role),
            observe=state,
        )
        check(row, liquid={role: qty})
    place("askA", MAKER_A, "Sell", 2000, 1000)
    place("askB", MAKER_B, "Sell", 3000, 1017)
    preflight("buyPriceOneBelowCLI", trade("add", 4_034_000, 1016), "insufficient funded orders")
    unavailable_asks = "insufficient funded asks within purchase limits"
    unavailable_fill = "immediate order minimum fill unavailable"
    fail("buyPriceOneBelowChain", buy(4_000_000, 1016, 4_034_000), unavailable_asks)
    fail("buyBudgetOneBelowExactQuantity", buy(4_000_000, 1017, 4_033_999), unavailable_asks)
    preview("buyBudgetOneBelowQuotesFewerLots", trade("add", 4_033_999, 1017))
    bought = exact("buyTwoLevelsAtLimit", trade("add", 4_034_000, 1017))
    check(
        bought,
        free={TAKER: -4_034_000, MAKER_A: 2_000_000, MAKER_B: 2_034_000},
        stake=4_000_000,
        asks=-4_000_000,
    )
    book(bought, "asks", [(MAKER_B, 1017, 1_000_000)])

    place("bidA", MAKER_A, "Buy", 1000, 980)
    place("bidB", MAKER_B, "Buy", 2000, 965)
    preflight("sellPriceOneAboveCLI", trade("remove", 2_000_000, 966), "insufficient funded orders")
    fail("sellPriceOneAboveChain", sell(2_000_000, 966), unavailable_fill)
    sold = exact("sellTwoLevelsAtLimit", trade("remove", 2_000_000, 965))
    check(
        sold,
        free={TAKER: 1_945_000},
        liquid={MAKER_A: 1_000_000, MAKER_B: 1_000_000},
        stake=-2_000_000,
        bids=-1_945_000,
    )
    book(sold, "bids", [(MAKER_B, 965, 1_000_000)])

    # Same remaining makers and requested amounts. Only the minimum fill changes.
    fail("iocBuyRequiresAll", ioc("Buy", 1_001_000, 1017, 1_001_000), unavailable_fill)
    partial = submit("iocBuyAcceptsPartial", TAKER, ioc("Buy", 1_001_000, 1017, 1_000_000))
    check(partial, free={TAKER: -1_017_000, MAKER_B: 1_017_000}, liquid={TAKER: 1_000_000}, asks=-1_000_000)
    book(partial, "asks", [])
    fail("iocSellRequiresAll", ioc("Sell", 1_001_000, 965, 1_001_000), unavailable_fill)
    partial = submit("iocSellAcceptsPartial", TAKER, ioc("Sell", 1_001_000, 965, 1_000_000))
    check(partial, free={TAKER: 965_000}, liquid={TAKER: -1_000_000, MAKER_B: 1_000_000}, bids=-965_000)
    book(partial, "bids", [])

    place("dustAsk", MAKER_B, "Sell", 3, 1017)
    preflight("budgetBelowOneLotCLI", trade("add", 1016, 1017), "insufficient funded orders")
    fail("budgetBelowOneLotChain", buy(1000, 1017, 1016), unavailable_asks)
    dustbuy = exact("buyOneLotWithOneGrainChange", trade("add", 1018, 1017))
    check(dustbuy, free={TAKER: -1017, MAKER_B: 1017}, stake=1000, asks=-1000)
    book(dustbuy, "asks", [(MAKER_B, 1017, 2000)])
    liquid_stake = fx.command(
        "stakeSubLotAlphaInKind", TAKER, "subnet", "stake", SYMBOL, fx.stable, amount(501), observe=state
    )
    check(liquid_stake, liquid={TAKER: -501}, stake=501)
    place("dustBid", MAKER_A, "Buy", 2010, 960)
    preflight("sellSubLotCLI", trade("remove", 501, 960), "whole number")
    fail("sellSubLotChain", sell(501, 960), "expected positive price and whole market lots")
    dustsell = exact("sellAllWholeLots", trade("remove", None, 960))
    check(dustsell, free={TAKER: 1_920_960}, liquid={MAKER_A: 2_001_000}, stake=-2_001_000, bids=-1_920_960)
    book(dustsell, "bids", [(MAKER_A, 960, 9000)])
    require(dustsell["stateAfter"]["stake"] == 501, "unexpected unsold alpha")
    preflight("sellOnlyDustCLI", trade("remove", None, 960), "no whole market lot")
    last = fx.command(
        "withdrawLast501AlphaInKind", TAKER, "subnet", "withdraw", SYMBOL, fx.stable, "all", observe=state
    )
    pre, post = (
        fx.query("SubnetPosition", at, holder=fx.identity(TAKER), validator=fx.operator)
        for at in (last["parent"], last["block"])
    )
    earnings = int(post["earned"]) - int(pre["earned"])
    principal = pre["stake"]
    withdrawn = int(post["withdrawn"]) - int(pre["withdrawn"])
    require(
        principal == 501 and earnings >= 0 and withdrawn == principal + earnings and int(post["shares"]) == 0,
        "could not reconcile final full redemption",
    )
    check(last, liquid={TAKER: withdrawn}, stake=-principal)
    fx.report["finalRedemption"] = {
        "principalAtParent": principal,
        "earnedDuringBlock": earnings,
        "paidToLiquidAlpha": withdrawn,
        "before": pre,
        "after": post,
        "epochThroughBefore": fx.query("SubnetEpoch", last["parent"])["through"],
        "epochThroughAfter": fx.query("SubnetEpoch", last["block"])["through"],
    }
    verify_evidence(fx)
    return finish(fx, last, home)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("network", "home", "wallet", "cli", "output"):
        parser.add_argument("--" + arg, type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    save(
        args.output,
        run(args.network.resolve(), args.home.resolve(), args.wallet.resolve(), args.cli.resolve()),
    )
