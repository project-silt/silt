"""Submit and verify funded orders to a fresh v21 market on the disposable SDK network."""
import argparse
import hashlib
import json
from pathlib import Path
import sys
import time
from threading import Event, Thread

from sdk_wallet import Chain, local, require

TICKER = "DEPTH"
ASSET = list(TICKER.encode())
LOT = 1000
PRICE = 3


def paid(family, name, fields):
    return {"Paid": {"fee": "Native", "call": {family: {name: fields}}}}


def check_book(chain, block, actor, previous_escrow, count):
    require(chain.call("state_getRuntimeVersion", block)["specVersion"] in (21, 22), "expected a capacity-qualified runtime")
    book = chain.query({"Book": {"asset": ASSET}}, block)
    require(not book["asks"] and len(book["bids"]) == count and book["last_id"] == count,
            "the funded side did not exceed the old per-side capacity")
    expected = [{"id": n, "owner": actor, "price": PRICE, "remaining": LOT} for n in range(1, count + 1)]
    require(book["bids"] == expected, "order ownership, collateral or FIFO differs")
    escrow = chain.query("Supply", block)["bids"]
    require(escrow == previous_escrow + count * PRICE, "unexpected SILT escrow")
    return {"count": count, "firstId": 1, "lastId": count, "lockedSiltGrains": count * PRICE,
            "bookSha256": hashlib.sha256(json.dumps(book, sort_keys=True).encode()).hexdigest()}


def exercise(chain, key, count):
    owner = local(chain.wallet, "address", key)
    actor = list(bytes.fromhex(owner["account"]))
    supply = chain.query("Supply")
    register = paid("Subnet", "Register", {
        "id": ASSET, "lot_size": LOT, "fixed": True, "bootstrap_miner": None,
        "rules": {"policy": "Dot", "admission": "Open", "split": {"miner": 10000, "reviewers": 0, "owner": 0}},
        "max_burn": supply["next_registration"]})
    registration = chain.send(key, register)
    action = paid("Market", "Place", {"asset": ASSET, "side": "Buy", "quantity": LOT, "price": PRICE})
    # Submit consecutive nonces in bounded groups. Every offer goes through the
    # normal node transaction pool and each group waits for a finalized receipt.
    last = registration
    initial = chain.prepare(key, action, snapshot=(last["height"], last["block"]), identity=owner)
    free = chain.query({"Account": {"account": actor}}, last["block"])["free"]
    require(initial["nonce"] == registration["receipt"]["nonce"] + 1 and free >= count * (supply["fee"] + PRICE),
            "the disposable maker cannot fund all orders and fees")
    tx_ids = []
    batches = []
    observations = []
    stop = Event()
    def observe():
        while not stop.is_set():
            height, _ = chain.head()
            if not observations or height != observations[-1][0]:
                observations.append((height, time.monotonic()))
            stop.wait(0.2)
    watch = Thread(target=observe, daemon=True)
    started = time.monotonic()
    watch.start()
    for start in range(0, count, 24):
        signed = None
        for offset in range(start, min(count, start + 24)):
            signed = local(chain.wallet, "sign", key, data={"genesis": chain.genesis,
                           "nonce": initial["nonce"] + offset, "action": action})
            chain.submit(signed)
            tx_ids.append(signed["tx_id"])
        last = chain.wait(signed, last["height"], parent=last["block"])
        require(last["receipt"] and last["receipt"]["error"] is None, "batch did not finalize")
        batches.append({"lastHeight": last["height"], "lastOrderId": len(tx_ids)})
    stop.set()
    watch.join(12)
    elapsed = round(time.monotonic() - started, 3)
    intervals = sorted(b[1] - a[1] for a, b in zip(observations, observations[1:]) if b[0] == a[0] + 1)
    require(intervals, "no consecutive finalized heads observed")
    cadence = {"elapsedSeconds": elapsed, "pairsObserved": len(intervals),
               "newHeadsObserved": len(observations), "meanSeconds": round(sum(intervals)/len(intervals),3),
               "p95Seconds": round(intervals[(95*len(intervals)-1)//100], 3), "maxSeconds": round(intervals[-1], 3),
               "pollSeconds": 0.2}
    depth = check_book(chain, last["block"], actor, supply["bids"], count)
    runtime = chain.call("state_getRuntimeVersion", last["block"])["specVersion"]
    if count == 1024 and runtime == 21:
        signed = local(chain.wallet, "sign", key, data={"genesis": chain.genesis,
                       "nonce": initial["nonce"] + count, "action": action})
        chain.submit(signed)
        refusal = chain.wait(signed, last["height"], parent=last["block"])
        require(bytes(refusal["receipt"]["error"]).decode() == "order book side is full", "unexpected full-side outcome")
        require(refusal["receipt"]["fee"] == supply["fee"], "failure did not account for the exact fee")
        require(check_book(chain, refusal["block"], actor, supply["bids"], count) == depth, "full-side refusal altered escrow or orders")
        cancel = chain.send(key, paid("Market", "Cancel", {"asset": ASSET, "id": 1}))
        released = chain.query("Supply", cancel["block"])["bids"]
        require(released == supply["bids"] + PRICE * (count - 1), "cancellation did not release the bid")
        reuse = chain.send(key, action)
        book = chain.query({"Book": {"asset": ASSET}}, reuse["block"])
        require([o["id"] for o in book["bids"]] == list(range(2, count+2)) and
                chain.query("Supply", reuse["block"])["bids"] == released + PRICE, "released order slot failed to reopen")
        depth.update(refused={"height": refusal["height"], "block": refusal["block"], "tx": signed["tx_id"],
                              "fee": supply["fee"], "reason": "order book side is full"},
                     cancelled={"height":cancel["height"], "tx":cancel["tx_id"], "returnedGrains": PRICE},
                     reusedSlot={"height":reuse["height"], "block":reuse["block"], "tx":reuse["tx_id"],
                                 "firstId":2, "lastId":count+1})

    return dict(runtime=runtime, ticker=TICKER, height=last["height"], block=last["block"], maker=actor,
                previousEscrow=supply["bids"], startHeight=registration["height"], registration=registration["tx_id"],
                feePerOrder=supply["fee"], transactionIdsSha256=hashlib.sha256("".join(tx_ids).encode()).hexdigest(),
                batches=batches, cadence=cadence, **depth)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rpc", required=True)
    parser.add_argument("--genesis", required=True)
    parser.add_argument("--count", type=int, choices=(257, 1024), default=257)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--maker-key", type=Path)
    mode.add_argument("--verify", action="store_true")
    args = parser.parse_args()
    chain = Chain("silt-wallet", args.rpc, args.genesis)
    if args.verify:
        existing = json.load(sys.stdin)
        require(chain.call("chain_getBlockHash", existing["height"]) == existing["block"], "observer follows a different history")
        result = check_book(chain, existing["block"], existing["maker"], existing["previousEscrow"], existing["count"])
        require(result["bookSha256"] == existing["bookSha256"], "observer saw a different order book")
        responses = {}
        for query in ({"Book": {"asset": ASSET}}, {"Subnet": {"asset": ASSET}},
                      {"Holding": {"asset": ASSET, "account": existing["maker"]}}):
            encoded = local(chain.wallet, "query-encode", data=query)
            responses[encoded] = chain.call("state_call", "SiltApi_holder_query", encoded, existing["block"])
        result["walletResponses"] = responses
    else:
        result = exercise(chain, args.maker_key, args.count)
    print(json.dumps(result))


if __name__ == "__main__":
    main()
