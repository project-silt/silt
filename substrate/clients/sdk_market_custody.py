"""Reconstruct v22 orders from the legacy book and price pages at one finalized block."""

from sdk_wallet import require


def paged_books(scan):
    sources, legacy_max, metadata = {}, {}, {}
    for asset, last_id, bids, asks in scan("SiltMarket.Books"):
        require(asset not in sources, "duplicate legacy market")
        sources[asset] = {"Buy": list(bids), "Sell": list(asks)}
        for side, rows in sources[asset].items():
            priority = [(-price if side == "Buy" else price, number) for _, price, number in rows]
            require(priority == sorted(priority) and all(0 < number <= last_id for _, number in priority),
                    "invalid legacy market priority or order ID")
        legacy_max[asset] = last_id
    for asset, last_id, bids, asks, collateral in scan("SiltMarket.BookState"):
        require(asset not in metadata and last_id >= legacy_max.get(asset, 0), "invalid market sequence")
        metadata[asset] = last_id, bids, asks, collateral
        sources.setdefault(asset, {"Buy": [], "Sell": []})

    # Check each secondary index against primary orders, independently of the runtime reader.
    by_id, by_owner = {}, {}
    for asset, side, price, bucket, rows in scan("SiltMarket.OrderPages"):
        require(asset in metadata and side in ("Buy", "Sell") and price > 0 and 1 <= len(rows) <= 32,
                "invalid market price page")
        prev = 0
        for number, owner, order_price, quantity in rows:
            key = asset, number
            require(order_price == price and number // 32 == bucket and prev < number <= metadata[asset][0]
                    and key not in by_id, "order does not match its price/time page")
            by_id[key] = side, price
            by_owner[asset, owner, number] = side, price
            sources[asset][side].append((quantity, price, number))
            prev = number
    for asset, number, side, price in scan("SiltMarket.ById"):
        require(by_id.pop((asset, number), None) == (side, price), "order ID index disagrees with price page")
    for asset, owner, number, side, price in scan("SiltMarket.ByOwner"):
        require(by_owner.pop((asset, owner, number), None) == (side, price), "owner index disagrees with price page")
    require(not by_id and not by_owner, "market is missing an order index")
    for asset, sides in sources.items():
        bids, asks = sides["Buy"], sides["Sell"]
        last = legacy_max.get(asset, 0)
        if asset in metadata:
            last, bid_count, ask_count, ask_escrow = metadata[asset]
            require((len(bids), len(asks), sum(q for q, _, _ in asks)) == (bid_count, ask_count, ask_escrow),
                    "market counts or alpha escrow disagree with funded orders")
        yield asset, last, sorted(bids, key=lambda b: (-b[1], b[2])), sorted(asks, key=lambda a: (a[1], a[2]))
