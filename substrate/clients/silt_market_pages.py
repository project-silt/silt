"""Read one page of funded orders at a finalized Silt block."""
from silt_subnet import SUBNET_HELP
from sdk_wallet import is_subnet_symbol, normalize_hash, require, supports_bonded_reads, supports_runtime

U64_MAX = (1 << 64) - 1


def priority(side, price, order_id):
    return (-price if side == "Buy" else price, order_id)


def stake_trade_quote(chain, asset, block, owner, requested, buying, limit=None, *, lot=None):
    """Quote a whole-lot purchase by SILT budget or an exact alpha sale."""
    if lot is None:
        lot = chain.query({"Subnet": {"asset": asset}}, block)["subnet"]["lot_size"]
    require(lot > 0 and requested > 0, "stake trade requires a positive amount and lot size")
    require(limit is None or 0 < limit <= U64_MAX, "stake price limit must be a positive u64")
    require(buying or requested % lot == 0, f"sell a whole number of {lot}-grain alpha lots")
    side = "Sell" if buying else "Buy"
    cursor = None
    quantity = native = matches = 0
    for _ in range(16):  # Runtime maximum of 1,024 inspected orders.
        page = chain.query({"BookPage": dict(asset=asset, side=side, after=cursor, limit=64)}, block)
        for order in page["orders"]:
            if order["owner"] == owner:
                continue
            price = order["price"]
            require(price > 0, "order has an invalid price")
            if limit is None:
                # Five percent from the best executable offer, rounded inward to whole grains.
                limit = min(U64_MAX, price * 105 // 100) if buying else (price * 95 + 99) // 100
            if buying and quantity and requested - native < min(price, limit):
                return dict(quantity=quantity, native=native, limit=limit)
            if (buying and price > limit) or (not buying and price < limit):
                break
            remaining_lots = (requested - native) // price if buying else (requested - quantity) // lot
            lots = min(order["remaining"] // lot, remaining_lots)
            if lots:
                matches += 1
                require(matches <= 256, "the stake trade exceeds the 256-maker limit")
                quantity += lots * lot
                native += lots * price
                require(quantity <= U64_MAX and native <= U64_MAX, "stake trade exceeds the chain balance limit")
                if (buying and requested - native < price) or (not buying and quantity == requested):
                    return dict(quantity=quantity, native=native, limit=limit)
        else:
            if page["next"] is not None:
                require(page["next"] != cursor, "order book cursor failed to advance")
                cursor = page["next"]
                continue
        break
    raise ValueError("insufficient funded orders within the price limit for this amount")


def arguments(commands, amount_grains):
    market = commands.add_parser("market", help="read a finalized alpha/SILT order book", description=SUBNET_HELP)
    pages = market.add_subparsers(dest="market_view", title="market views", metavar="VIEW")
    bid = pages.add_parser("bid", help="fund a limit bid for subnet alpha using SILT")
    bid.add_argument("ticker", help="subnet alpha ticker")
    bid.add_argument("--quantity", required=True, type=amount_grains, help="quantity of alpha tokens")
    bid.add_argument("--price-per-lot", required=True, type=amount_grains, help="maximum SILT per subnet trading lot")
    bid.add_argument("--dry-run", action="store_true", help="preview the maximum debit and fee")
    book = pages.add_parser("book", help="page through the best bids or asks for one pair")
    book.add_argument("--side", choices=("bid", "ask"), required=True)
    book.add_argument("--after", nargs=2, type=int, metavar=("PRICE", "ID"), help="exclusive raw price per lot and order ID")
    own = pages.add_parser("orders", help="page through one account's standing offers")
    own.add_argument("--address", help="public maker address (defaults to the selected wallet)")
    own.add_argument("--after", type=int, help="exclusive order ID")
    for parser in (book, own):
        parser.epilog = SUBNET_HELP
        parser.add_argument("ticker", help="alpha ticker")
        parser.add_argument("--limit", type=int, default=16, help="orders on this page (1–64)")
        parser.add_argument("--at", help="finalized block hash; reuse it when following a cursor")


def read_page(chain, args, owner=None):
    require(is_subnet_symbol(args.ticker), "invalid alpha ticker")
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
    require(supports_runtime(version) or supports_bonded_reads(version),
            "unsupported Silt runtime for order paging")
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


def alpha_portfolio(chain, account, block):
    assets = None
    while True:
        page = chain.query({"Subnets": dict(after=assets, limit=8)}, block)
        for asset in page["ids"]:
            available = chain.query({"Holding": dict(asset=asset, account=account)}, block)["balance"]
            reserved = staked = 0
            cursor = None
            while True:
                orders = chain.query({"OwnOrdersPage": dict(asset=asset, account=account, after=cursor, limit=32)}, block)
                reserved += sum(order["remaining"] for side, order in orders["orders"] if side == "Sell")
                if orders["next"] is None:
                    break
                require(orders["next"] > (cursor or 0), "order cursor did not advance")
                cursor = orders["next"]
            validator = None
            while True:
                pool = chain.query({"SubnetValidators": dict(asset=asset, after=validator, limit=16)}, block)
                for key, _ in pool["entries"]:
                    staked += chain.query({"SubnetPosition": dict(asset=asset, holder=account, validator=key)}, block)["stake"]
                if pool["next_after"] is None:
                    break
                require(pool["next_after"] != validator, "validator cursor did not advance")
                validator = pool["next_after"]
            if available or reserved or staked:
                yield dict(symbol=bytes(asset).decode("ascii"), availableGrains=str(available),
                           stakedGrains=str(staked), inSellOrdersGrains=str(reserved))
        if page["next_after"] is None:
            break
        require(page["next_after"] != assets, "subnet cursor did not advance")
        assets = page["next_after"]
