"""Read one page of funded orders at a finalized Silt block."""
import argparse
import re
from sdk_wallet import normalize_hash, require, supports_sdk

U64_MAX = (1 << 64) - 1


def priority(side, price, order_id):
    return (-price if side == "Buy" else price, order_id)


def arguments(commands):
    market = commands.add_parser("market", help="read a finalized alpha/SILT order book")
    pages = market.add_subparsers(dest="market_view", required=True)
    book = pages.add_parser("book", help="page through the best bids or asks for one pair")
    book.add_argument("--side", choices=("bid", "ask"), required=True)
    book.add_argument("--after", nargs=2, type=int, metavar=("PRICE", "ID"), help="exclusive raw price per lot and order ID")
    own = pages.add_parser("orders", help="page through one account's standing offers")
    own.add_argument("--address", help="public maker address (defaults to the selected wallet)")
    own.add_argument("--after", type=int, help="exclusive order ID")
    for parser in (book, own):
        parser.add_argument("ticker", help="alpha ticker")
        parser.add_argument("--limit", type=int, default=16, help="orders on this page (1–64)")
        parser.add_argument("--at", help="finalized block hash; reuse it when following a cursor")
        parser.add_argument("--json", action="store_true", default=argparse.SUPPRESS)


def read_page(chain, args, owner=None):
    require(re.fullmatch(r"[A-Z][A-Z0-9]{1,11}", args.ticker) and args.ticker != "SILT", "invalid alpha ticker")
    require(1 <= args.limit <= 64, "choose a page size from 1 to 64")
    cursors = args.after if isinstance(args.after, list) else ([] if args.after is None else [args.after])
    require(all(0 < n <= U64_MAX for n in cursors), "use positive u64 cursor fields")
    require(not cursors or args.at, "pass --at with the block hash from the preceding page")
    height, block = chain.head()
    if args.at:
        chosen = normalize_hash(args.at)
        if chosen != block:
            header = chain.call("chain_getHeader", chosen)
            require(header, "unknown order page snapshot")
            old_height = int(header["number"], 16)
            require(old_height <= height and chain.call("chain_getBlockHash", old_height) == chosen,
                    "order page snapshot must be on the finalized chain")
            height, block = old_height, chosen
    asset = list(args.ticker.encode("ascii"))
    owned = args.market_view == "orders"
    side = None if owned else ("Buy" if args.side == "bid" else "Sell")
    version = chain.call("state_getRuntimeVersion", block)
    require(version.get("specName") == "silt-sdk" and supports_sdk(version.get("specVersion")),
            "order paging requires Silt SDK runtime v10 through v27")
    if version["specVersion"] >= 22:
        query = {"asset": asset, "after": args.after, "limit": args.limit}
        if owned:
            result = chain.query({"OwnOrdersPage": dict(query, account=owner)}, block)
            orders = result["orders"]
        else:
            result = chain.query({"BookPage": dict(query, side=side)}, block)
            orders = [(side, row) for row in result["orders"]]
        next_cursor = result["next"]
        total = result.get("total")
        require(len(orders) <= args.limit, "unexpected page size")
        previous = args.after if owned or args.after is None else priority(side, *args.after)
        cursor = None
        for name, row in orders:
            require(name in ("Buy", "Sell") and row["price"] > 0 and row["id"] > 0 and row["remaining"] > 0,
                    "invalid funded order")
            if owned:
                require(row["owner"] == owner, "incorrect order owner")
                key = cursor = row["id"]
            else:
                require(row["id"] <= result["last_id"], "invalid order ID")
                cursor = [row["price"], row["id"]]
                key = priority(side, *cursor)
            require(previous is None or key > previous, "invalid order priority")
            previous = key
        require(next_cursor is None or len(orders) == args.limit and next_cursor == cursor,
                "invalid order page cursor")
        if not owned:
            require(total >= len(orders) and (args.after is not None or (total > len(orders)) == (next_cursor is not None)),
                    "invalid order count")
    else:
        legacy = chain.query({"Book": {"asset": asset}}, block)
        if owned:
            rows = sorted(((name, row) for name, key in (("Buy","bids"),("Sell","asks"))
                           for row in legacy[key] if row["owner"] == owner and row["id"] > (args.after or 0)),
                          key=lambda entry: entry[1]["id"])
            total = None
        else:
            rows = [(side, row) for row in legacy["bids" if side == "Buy" else "asks"]]
            total = len(rows)
            if args.after:
                start = priority(side, *args.after)
                rows = [(name, row) for name, row in rows if priority(side, row["price"], row["id"]) > start]
        orders = rows[:args.limit]
        next_cursor = None
        if len(rows) > len(orders):
            last = orders[-1][1]
            next_cursor = last["id"] if owned else [last["price"], last["id"]]
    return {"ticker": args.ticker, "height": height, "block": block, "orders": orders, "total": total, "next": next_cursor}


def format_page(result):
    rows = [f"{result['ticker']}/SILT · finalized block {result['height']}", result["block"]]
    if result["total"] is not None:
        rows.append(f"Standing orders on this side: {result['total']}")
    rows.append("Order ID   Side   Price (SILT grains per lot)   Quantity (alpha grains)")
    rows.extend(f"{row['id']}   {side}   {row['price']}   {row['remaining']}" for side, row in result["orders"])
    if not result["orders"]:
        rows.append("No standing orders on this page.")
    cursor = result["next"]
    if cursor is not None:
        fields = cursor if isinstance(cursor, list) else [cursor]
        rows.append(f"Next page: --at {result['block']} --after " + " ".join(map(str, fields)))
    return "\n".join(rows)
