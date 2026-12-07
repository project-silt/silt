"""Fund and verify real SILT/alpha fills on a disposable four-validator chain."""
import hashlib
import json
import struct

from sdk_docker import CLIENTS, require
from sdk_market_soak import paid
from sdk_wallet import MAX_BLOCK_ITEM_BYTES, extrinsic_bytes, local

ASSET = list(b"TIDE")
LOT = 1_000                      # alpha grains in one lot
QUANTITY = 1_000_000             # 0.001 alpha per trade
PRICE = 100                      # SILT grains per lot, i.e. 0.1 SILT per alpha
COST = QUANTITY // LOT * PRICE
EVENTS = "0x26aa394eea5630e07c48ae0c9558cef780d41e5e16056765bc8461851072c9d7"


def raw_account(account):
    return list(bytes.fromhex(account.removeprefix("0x")))


def snapshot_queries(accounts):
    return {
        **{f"account-{i}": {"Account": {"account": raw_account(account)}} for i, account in enumerate(accounts)},
        **{f"alpha-{i}": {"Holding": {"asset": ASSET, "account": raw_account(account)}} for i, account in enumerate(accounts)},
        "subnet": {"Subnet": {"asset": ASSET}}, "book": {"Book": {"asset": ASSET}}, "supply": "Supply",
    }


def snapshot_data(answers, accounts):
    return dict(accounts={account: dict(freeSilt=answers[f"account-{i}"]["free"],
                                        nonce=answers[f"account-{i}"]["nonce"],
                                        freeAlpha=answers[f"alpha-{i}"]["balance"])
                          for i, account in enumerate(accounts)},
                alphaEscrow=answers["subnet"]["asks"], nativeEscrow=answers["supply"]["bids"],
                alphaIssued=answers["subnet"]["subnet"]["issued"], book=answers["book"])


def settled_event(receipt, index):
    # SCALE EventRecord: ApplyExtrinsic(u32), SiltTransactions(2), TransactionSettled(0),
    # successful Receipt, empty topics. Verify the actual event for its exact body index.
    return (b"\x00" + struct.pack("<I", index) + b"\x02\x00" + bytes(receipt["tx"])
            + bytes(receipt["account"]) + struct.pack("<QQQQ", receipt["nonce"], receipt["fee"],
                                                       receipt["asset_sold"], receipt["native_change"])
            + b"\x00\x00")


def prepare_market(chain, home, count_per_side=32):
    require(1 <= count_per_side <= 200, "select 1–200 trade nonces per side")
    key = home / "wallets/accounts/operator/wallet.key"
    keys = [home / f"trade-buyer-{i}.key" for i in range(2)]
    maker = local(chain.wallet, "address", key)["account"]
    buyers = [local(chain.wallet, "keygen", k)["account"] for k in keys]
    require(len(set([maker, *buyers])) == 3, "market accounts must be distinct")
    supply = chain.query("Supply")
    fee = supply["fee"]
    escrow = (2 * count_per_side + 1) * QUANTITY
    setup = []

    def send(action):
        record = chain.send(key, action)
        require(record["finalized"] and record["receipt"] and record["receipt"]["error"] is None,
                f"market setup failed at {record['height']}: {record['receipt']}")
        setup.append(dict(height=record["height"], block=record["block"], txId=record["tx_id"]))
        return record["block"]

    for buyer in buyers:
        send({"Transfer": {"to": raw_account(buyer), "amount": count_per_side * (COST + fee)}})
    send(paid("Subnet", "Register", id=ASSET, lot_size=LOT, fixed=True, bootstrap_miner=None,
              max_burn=supply["next_registration"],
              rules={"policy": "Dot", "admission": "Open", "split": {"miner": 10000, "reviewers": 0, "owner": 0}}))
    for task in (1, 2):
        send(paid("Subnet", "Open", id=ASSET, version=1, worker=raw_account(maker),
                  deadline=chain.head()[0] + 32, assignment={"Dot": {"left": [2], "right": [3]}},
                  bounty=0, fee_per_vote=0))
        minted = send(paid("Subnet", "Submit", id=ASSET, task=task, output={"Integer": 6}))
        assets = chain.query({"Holding": {"asset": ASSET, "account": raw_account(maker)}}, minted)
        if assets["balance"] >= escrow:
            break
    require(assets["balance"] >= escrow, "maker did not earn enough alpha for the funded ask")
    ask = send(paid("Market", "Place", asset=ASSET, side="Sell", quantity=escrow, price=PRICE))
    market = TradeMarket(maker, buyers, fee, setup)
    start = market.snapshot(chain, ask)
    market.order = {"id": 1, "owner": raw_account(maker), "price": PRICE, "remaining": escrow}
    require(start["book"]["asks"] == [market.order] and not start["book"]["bids"]
            and start["alphaEscrow"] == escrow, "maker ask differs from escrow")
    market.initial = start
    action = paid("Market", "Immediate", asset=ASSET, side="Buy", quantity=QUANTITY, price=PRICE, min_fill=QUANTITY)
    market.signed = [[local(chain.wallet, "sign", k, data={"genesis": chain.genesis, "nonce": nonce, "action": action})
                      for nonce in range(start["accounts"][buyer]["nonce"],
                                         start["accounts"][buyer]["nonce"] + count_per_side)]
                     for buyer, k in zip(buyers, keys)]
    return market


class TradeMarket:
    def __init__(self, maker, buyers, fee, setup):
        self.maker = maker
        self.buyers = buyers
        self.fee = fee
        self.setup = setup
        self.accounts = [maker, *buyers]
        self.queries = snapshot_queries(self.accounts)
        self.signed = []

    def snapshot(self, chain, block):
        return snapshot_data({k: chain.query(q, block) for k, q in self.queries.items()}, self.accounts)

    def check_state(self, state, counts):
        total = sum(counts.values())
        for account in self.accounts:
            before, after = self.initial["accounts"][account], state["accounts"][account]
            n = counts.get(account, 0)
            expected = dict(freeSilt=before["freeSilt"] + (total * COST if account == self.maker else -n * (COST + self.fee)),
                            freeAlpha=before["freeAlpha"] + n * QUANTITY, nonce=before["nonce"] + n)
            require(after == expected, f"balance or nonce mismatch for {account}: {after} vs {expected}")
        remaining = self.order["remaining"] - total * QUANTITY
        require(state["book"]["asks"] == [dict(self.order, remaining=remaining)] and not state["book"]["bids"]
                and state["book"]["last_id"] == self.initial["book"]["last_id"], "resting order does not reconcile")
        require(state["alphaEscrow"] == remaining and state["nativeEscrow"] == self.initial["nativeEscrow"]
                and state["alphaIssued"] == self.initial["alphaIssued"], "unexpected market escrow or alpha issuance")

    def audit(self, chain, first_height, last_height, submitted):
        wanted = {tx["extrinsic_hash"]: tx for tx in submitted}
        require(wanted and len(wanted) == len(submitted), "duplicate submitted trade")
        require(chain.head()[0] >= last_height, "market audit requires finalized history")
        parent = chain.call("chain_getBlockHash", first_height - 1)
        require(self.snapshot(chain, parent) == self.initial, "trading started before the audit range")
        counts = {buyer: 0 for buyer in self.buyers}
        fills = []
        history = []
        seen = set()
        for height in range(first_height, last_height + 1):
            block = chain.call("chain_getBlockHash", height)
            body = chain.call("chain_getBlock", block)["block"]
            require(body["header"]["parentHash"] == parent and int(body["header"]["number"], 16) == height,
                    "market audit changed finalized chains")
            events = bytes.fromhex(chain.call("state_getStorage", EVENTS, block)[2:])
            trades = []
            for i, raw in enumerate(body["extrinsics"]):
                tag = "0x" + hashlib.blake2b(extrinsic_bytes(raw, limit=MAX_BLOCK_ITEM_BYTES), digest_size=32).hexdigest()
                tx = wanted.get(tag)
                if tx is None:
                    continue
                require(tag not in seen, "trade included more than once")
                seen.add(tag)
                receipt = chain.query({"Receipt": {"tx": raw_account(tx["tx_id"])}}, block)
                buyer = tx["account"].removeprefix("0x")
                require(buyer in counts and receipt and receipt["tx"] == raw_account(tx["tx_id"])
                        and receipt["account"] == raw_account(buyer) and receipt["nonce"] == tx["nonce"]
                        and tx["nonce"] == self.initial["accounts"][buyer]["nonce"] + counts[buyer]
                        and receipt["error"] is None and receipt["fee"] == self.fee and receipt["asset_sold"] == 0
                        and receipt["native_change"] == 0, f"incorrect trade receipt at {height}: {receipt}")
                require(events.count(settled_event(receipt, i)) == 1, f"missing or duplicate settlement event at {height}")
                counts[buyer] += 1
                trades.append(tag)
                fills.append(dict(height=height, block=block, extrinsicIndex=i, extrinsicHash=tag, txId=tx["tx_id"],
                                  buyer=buyer, nonce=tx["nonce"], alphaGrains=QUANTITY,
                                  costSiltGrains=COST, feeSiltGrains=self.fee, askId=self.order["id"]))
            if trades:
                self.check_state(self.snapshot(chain, block), counts)
            history.append([height, block, hashlib.sha256(events).hexdigest(), trades])
            parent = block
        require(seen == set(wanted), f"{len(set(wanted) - seen)} submitted trades missing")
        final = self.snapshot(chain, parent)
        self.check_state(final, counts)
        self._history, self._wanted, self._final = history, list(wanted), final
        return dict(ticker=bytes(ASSET).decode(), priceSiltGrainsPerLot=PRICE, lotAlphaGrains=LOT,
                    setup=self.setup, firstHeight=first_height, lastHeight=last_height, maker=self.maker,
                    fillCount=len(fills), countsByBuyer=counts, fills=fills,
                    paidFeesGrains=len(fills)*self.fee, siltTradedGrains=len(fills)*COST,
                    alphaTradedGrains=len(fills)*QUANTITY, before=self.initial, after=final)

    def audit_replica(self, node, first_height, last_height, submitted):
        require(first_height == self._history[0][0] and last_height == self._history[-1][0] and
                set(self._wanted) == {tx["extrinsic_hash"] for tx in submitted}, "inconsistent replica audit scope")
        script = """
import hashlib
import json
import sys

sys.path.insert(0, sys.argv[1])
from sdk_wallet import Chain, MAX_BLOCK_ITEM_BYTES, extrinsic_bytes

endpoint, genesis, history, submitted, events_key, queries = json.load(sys.stdin)
chain = Chain("silt-wallet", endpoint, genesis)
assert chain.head()[0] >= history[-1][0]
wanted = set(submitted)
for height, block, event_digest, trades in history:
    assert chain.call("chain_getBlockHash", height) == block
    body = chain.call("chain_getBlock", block)["block"]
    assert int(body["header"]["number"], 16) == height
    included = []
    for entry in body["extrinsics"]:
        wire = extrinsic_bytes(entry, limit=MAX_BLOCK_ITEM_BYTES)
        tx_hash = "0x" + hashlib.blake2b(wire, digest_size=32).hexdigest()
        if tx_hash in wanted:
            included.append(tx_hash)
    assert included == trades
    events = chain.call("state_getStorage", events_key, block)
    assert hashlib.sha256(bytes.fromhex(events[2:])).hexdigest() == event_digest
final_block = history[-1][1]
print(json.dumps({name: chain.query(query, final_block) for name, query in queries.items()}))
"""
        raw = node.inside("python3", "-c", script, CLIENTS, stdin=json.dumps(
            [node.endpoint, node.genesis, self._history, self._wanted, EVENTS, self.queries]), timeout=180)
        require(snapshot_data(json.loads(raw), self.accounts) == self._final, "replica market state differs")
        return hashlib.sha256(json.dumps([self._history, self._final], sort_keys=True,
                                         separators=(",", ":")).encode()).hexdigest()
