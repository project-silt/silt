"""Capture only the pinned RPC responses used by the v22 wallet acceptance check."""
from sdk_market_capacity import ASSET, TICKER
from sdk_wallet import local, require


def capture_wallet_pages(chain, case):
    block, owner = case["priority"]["block"], case["maker"]
    wire = {}

    def capture(query):
        encoded = local(chain.wallet, "query-encode", data=query)
        raw = chain.call("state_call", "SiltApi_holder_query", encoded, block)
        wire[encoded] = raw
        answer = local(chain.wallet, "query-decode", data=raw)
        require("Error" not in answer, "wallet page capture failed")
        return next(iter(answer.values()))

    first_bid = {"BookPage": {"asset": ASSET, "side": "Buy", "after": None, "limit": 16}}
    own = {"OwnOrdersPage": {"asset": ASSET, "account": owner, "after": None, "limit": 16}}
    for query in ("Supply", {"Account": {"account": owner}}, {"Subnet": {"asset": ASSET}},
                  {"Holding": {"asset": ASSET, "account": owner}},
                  {"BookPage": {"asset": ASSET, "side": "Sell", "after": None, "limit": 16}}):
        capture(query)
    bid_cursor = capture(first_bid)["next"]
    own_cursor = capture(own)["next"]
    require(bid_cursor and own_cursor, "expected more than one page")
    capture({"BookPage": dict(first_bid["BookPage"], after=bid_cursor)})
    capture({"OwnOrdersPage": dict(own["OwnOrdersPage"], after=own_cursor)})
    capture({"OwnOrdersPage": dict(own["OwnOrdersPage"], after=1023, limit=1)})
    return dict(ticker=TICKER, maker=owner, genesis=chain.genesis, block=block, wire=wire,
                header=chain.call("chain_getHeader", block), version=chain.call("state_getRuntimeVersion", block),
                consensus=chain.call("state_call", "SiltApi_consensus_state", "0x", block))
