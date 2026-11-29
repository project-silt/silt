"""Prepare SDK wallet JSON for a reviewed subnet and a one-grain service."""
import argparse
import hashlib
import json
import sys
from pathlib import Path

from sdk_wallet import Chain, local, require


def digest(path):
    h = hashlib.sha384()
    with Path(path).open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return list(h.digest())


def object_id(chain, receipt, kind):
    public = json.loads(Path(receipt).read_bytes())
    require(public["finalized"] is True and public["receipt"]["error"] is None,
            "expected a successful finalized receipt")
    p = public["preflight"]
    require(p["account"] == public["receipt"]["account"] and
            p["nonce"] == public["receipt"]["nonce"], "receipt and preflight disagree")
    value = local(chain.wallet, "service-id", chain.genesis, bytes(p["account"]).hex(),
                  str(p["nonce"]), kind)
    return list(bytes.fromhex(value))


def paid(call, fee="Native"):
    return {"Paid": {"call": call, "fee": fee}}


def book_fee(asset, fee, height):
    # These examples register 1,000-grain lots and bid 1,000 SILT grains per lot.
    return {"Book": {"asset": asset, "min_price": 1000, "max_tokens": fee,
                     "max_change": 0, "valid_until": height + 40}}


def prepare(c, args):
    asset = list(args.ticker.encode("ascii"))
    cmd = args.command
    height, block = c.head()
    supply = c.query("Supply", block)
    fee = supply["fee"]
    if cmd == "status":
        return c.query({"Subnet": {"asset": asset}}, block)
    if cmd == "fund":
        require(args.amount > 0, "expected positive SILT grains")
        return paid({"Transfer": {"to": c.account(args.to), "amount": args.amount}})
    if cmd == "register":
        price = supply["next_registration"]
        require(price is not None and price <= args.max_burn, "registration unavailable or above burn cap")
        rules = {"policy": {"Review": {"rules": list(Path(args.rules).read_bytes()),
                                       "reviewers": [c.account(args.reviewer)], "threshold": 1}},
                 "admission": "Open", "split": {"miner": 5000, "reviewers": 5000, "owner": 0}}
        return paid({"Subnet": {"Register": {"id": asset, "lot_size": 1000, "max_burn": args.max_burn,
                     "fixed": args.fixed, "bootstrap_miner": None, "rules": rules}}})
    if cmd == "open":
        state = c.query({"Subnet": {"asset": asset}}, block)
        require(0 < args.submit_blocks < args.review_blocks <= 4096,
                "require 0 < submit blocks < review blocks <= 4096")
        return paid({"Subnet": {"OpenRound": {"id": asset, "version": state["subnet"]["version"],
                    "submit_until": height + args.submit_blocks, "review_until": height + args.review_blocks,
                    "jobs": [[c.account(args.worker), {"Review": {"brief": digest(args.brief)}}]]}}})
    if cmd == "bid":
        net = c.query({"Subnet": {"asset": asset}}, block)["subnet"]
        require(net["lot_size"] == 1000 and fee % 1000 == 0,
                "walkthrough bid requires 1,000-grain lots and an integral number of lots")
        return paid({"Market": {"Place": {"asset": asset, "side": "Buy", "quantity": fee, "price": 1000}}})
    if cmd == "publish":
        return paid({"Service": {"Publish": {"asset": asset, "price": 1, "window": 120,
                    "terms": digest(args.terms), "endpoint": list(args.origin.encode()), "sponsorship": 2 * fee}}})
    if cmd == "buy":
        offer_id = object_id(c, args.offer, "offer")
        offer = c.query({"Offer": {"id": offer_id}}, block)
        require(offer and offer["provider"] == c.account(args.provider) and offer["asset"] == asset
                and offer["price"] == 1 and offer["terms"] == digest(args.terms)
                and bytes(offer["endpoint"]).decode() == args.origin and offer["window"] == 120,
                "live offer differs from the agreed provider, asset or terms")
        payment = book_fee(asset, fee, height)
        buyer = c.account(args.buyer)
        require(buyer != offer["provider"], "buyer must differ from provider")
        held = c.query({"Holding": {"asset": asset, "account": buyer}}, block)["balance"]
        sold = 0
        if args.fee == "sponsored":
            require(offer["sponsorship"] >= 2 * fee, "offer cannot sponsor purchase and refund")
            payment = "Service"
        else:
            quote = c.query({"FeeQuote": {"asset": asset, "payer": buyer, "min_price": 1000}}, block)
            sold = quote["tokens_sold"]
            require(sold <= fee and quote["native_change"] == 0, "fee sale outside signed limits")
        require(held >= sold + offer["price"], "insufficient grains for both the invoice and the fee")
        return paid({"Service": {"Buy": {"offer": offer_id, "request": digest(args.request),
                    "max_price": 1, "valid_until": height + 40}}}, payment)

    order = object_id(c, args.order, "order")
    p = c.query({"Purchase": {"id": order}}, block)
    require(p and p["asset"] == asset and p["price"] == 1, "no matching one-grain purchase")
    if cmd == "refund":
        require(p["buyer"] == c.account(args.buyer) and height > p["deadline"], "refund unavailable")
        payment = "Service" if p["refund_fee"] else book_fee(asset, fee, height)
        return paid({"Service": {"Refund": {"order": order}}}, payment)
    require(p["provider"] == c.account(args.provider) and height < p["deadline"],
            "provider mismatch or delivery window expired")
    result = digest(args.result)
    if cmd == "accept":
        require(p["buyer"] == c.account(args.buyer) and p["offer"] == object_id(c, args.offer, "offer")
                and p["request"] == digest(args.request), "buyer, offer or request differs")
        return {"genesis": c.genesis, "order": bytes(order).hex(), "result": bytes(result).hex()}
    return paid({"Service": {"Deliver": {"order": order, "result": result,
                "buyer_acceptance": json.loads(Path(args.acceptance).read_bytes())}}})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rpc", default="http://127.0.0.1:9944")
    parser.add_argument("--genesis", required=True)
    parser.add_argument("--wallet", default="silt-wallet")
    parser.add_argument("--ticker", required=True)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("status")
    q = commands.add_parser("fund")
    q.add_argument("--to", required=True)
    q.add_argument("--amount", required=True, type=int, help="SILT grains")
    q = commands.add_parser("register", help="one reviewer, open admission, 50/50 worker/reviewer")
    q.add_argument("--rules", required=True)
    q.add_argument("--reviewer", required=True)
    q.add_argument("--max-burn", required=True, type=int, help="maximum SILT grains to burn")
    q.add_argument("--fixed", action="store_true", help="permanently fix the published rules")
    q = commands.add_parser("open")
    q.add_argument("--worker", required=True)
    q.add_argument("--brief", required=True)
    q.add_argument("--submit-blocks", type=int, default=120)
    q.add_argument("--review-blocks", type=int, default=240)
    commands.add_parser("bid", help="fund one fee at the walkthrough price")
    for name in ("publish", "buy"):
        q = commands.add_parser(name)
        q.add_argument("--terms", required=True)
        q.add_argument("--origin", required=True)
        if name == "buy":
            q.add_argument("--offer", required=True, help="public offer receipt")
            q.add_argument("--provider", required=True)
            q.add_argument("--buyer", required=True)
            q.add_argument("--request", required=True)
            q.add_argument("--fee", choices=["book", "sponsored"], required=True)
    for name in ("accept", "deliver", "refund"):
        q = commands.add_parser(name)
        q.add_argument("--order", required=True, help="public purchase receipt")
        if name in ("accept", "refund"):
            q.add_argument("--buyer", required=True)
        if name in ("accept", "deliver"):
            q.add_argument("--provider", required=True)
            q.add_argument("--result", required=True, help="delivered bytes")
        if name == "accept":
            q.add_argument("--offer", required=True)
            q.add_argument("--request", required=True)
        if name == "deliver":
            q.add_argument("--acceptance", required=True)
    args = parser.parse_args()
    c = Chain(args.wallet, args.rpc, args.genesis)
    print(json.dumps(prepare(c, args), indent=2))


if __name__ == "__main__":
    try:
        main()
    except (KeyError, TypeError, ValueError, OSError) as error:
        sys.exit(str(error))
