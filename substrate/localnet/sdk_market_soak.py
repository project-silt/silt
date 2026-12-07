"""Submit ordinary funded trades and sample a live disposable Silt market on local Docker."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import tempfile
import time

from sdk_graded_work import Chain, local, require
from sdk_wallet import MAX_BLOCK_ITEM_BYTES, extrinsic_bytes

ASSET = list(b"SOAK")
LOT = 1_000
SIZE = 4 * LOT


def paid(family, name, **fields):
    return {"Paid": {"fee": "Native", "call": {family: {name: fields}}}}


def order(op, **fields):
    return paid("Market", op, asset=ASSET, **fields)


def phase_growth(samples, start, end):
    first = next(s for s in samples if s["stage"] == start)
    last = next(s for s in samples if s["stage"] == end)
    seconds = round(last["elapsedSeconds"] - first["elapsedSeconds"], 3)
    txs = sum(last["transactions"].values()) - sum(first["transactions"].values())
    rates = {}
    for role, a in first["databases"].items():
        b = last["databases"][role]
        blocks = b["heightAfter"] - a["heightAfter"]
        require(blocks > 0 and seconds > 0, "empty observation window")
        allocated = b["allocatedBytes"] - a["allocatedBytes"]
        apparent = b["apparentBytes"] - a["apparentBytes"]
        rates[role] = dict(
            blocks=blocks,
            fromHeight=a["heightAfter"],
            throughHeight=b["heightAfter"],
            allocatedDeltaBytes=allocated,
            apparentDeltaBytes=apparent,
            allocatedBytesPerBlock=round(allocated / blocks, 1),
            allocatedMiBPerMinute=round(60 * allocated / (2**20 * seconds), 3),
        )
    return dict(seconds=seconds, transactions=txs, databases=rates)


def public(path, value):
    # A separate process can begin the upgrade as soon as the final receipt exists.
    # A hard link publishes complete bytes and also refuses to overwrite an old run.
    with tempfile.NamedTemporaryFile(mode="w", dir=path.parent) as out:
        json.dump(value, out, indent=2, allow_nan=False)
        out.write("\n")
        out.flush()
        os.fsync(out.fileno())
        os.link(out.name, path)


def book(chain, block):
    result = {}
    for side in ("Buy", "Sell"):
        orders, cursor = [], None
        while True:
            page = chain.query({"BookPage": dict(asset=ASSET, side=side, after=cursor, limit=64)}, block)
            orders.extend(page["orders"])
            cursor = page["next"]
            if cursor is None:
                break
            require(
                len(page["orders"]) == 64 and cursor == [orders[-1]["price"], orders[-1]["id"]],
                "bad book cursor",
            )
        require(len(orders) == page["total"], "book size disagrees with runtime count")
        result[side] = orders
    return result


def disk(path):
    # Map only the ParityDB path. Apparent file lengths include sparse/unallocated extents.
    # st_blocks is measured in 512-byte units on the local bind-mount backing filesystem.
    dbs = [p for p in path.glob("chains/*/paritydb") if p.is_dir()]
    require(len(dbs) == 1, "expected exactly one live ParityDB in the selected data directory")
    logical = allocated = count = 0
    for p in dbs[0].rglob("*"):
        if not p.is_file() or p.is_symlink():
            continue
        try:
            stat = p.stat()
        except FileNotFoundError:
            continue  # WAL rotation while walking a live database
        logical += stat.st_size
        allocated += stat.st_blocks * 512
        count += 1
    return dict(apparentBytes=logical, allocatedBytes=allocated, files=count)


def retention(archive, pruned_rpc, old_height):
    require(pruned_rpc, "a pruned observer endpoint is required")
    pruned = Chain(archive.wallet, pruned_rpc, archive.genesis)
    recent = min(archive.head()[0], pruned.head()[0])
    require(recent - old_height > 256, "allow the old block to fall outside the 256-block window")

    def observe(chain, height, block):
        code = None
        body = None
        errors = {}
        for name, method, args in (
            ("state", "state_getStorageHash", ["0x3a636f6465", block]),
            ("body", "chain_getBlock", [block]),
        ):
            try:
                value = chain.call(method, *args)
            except ValueError as error:
                text = str(error)
                require(
                    any(
                        word in text.lower()
                        for word in (
                            "unknownblock",
                            "unknown block",
                            "discard",
                            "prun",
                            "state unavailable",
                            "not available",
                        )
                    ),
                    "unexpected retention RPC error: " + text,
                )
                errors[name] = text
                continue
            if name == "state":
                code = value
            elif value is not None:
                require(int(value["block"]["header"]["number"], 16) == height, "unexpected block body")
                items = [
                    extrinsic_bytes(x, limit=MAX_BLOCK_ITEM_BYTES) for x in value["block"]["extrinsics"]
                ]
                body = {
                    "extrinsics": len(items),
                    "payloadsSha256": hashlib.sha256(b"".join(items)).hexdigest(),
                }
        return dict(codeHash=code, body=body, errors=errors)

    result = {}
    for label, height in (("recent", recent), ("old", old_height)):
        block = archive.call("chain_getBlockHash", height)
        a, b = observe(archive, height, block), observe(pruned, height, block)
        require(
            a["codeHash"] and a["body"] and (label == "old" or a == b),
            "failed recent or archival retention check",
        )
        if label == "old":
            require(
                b["codeHash"] is None and b["body"] is None,
                "the observer still serves the old block body or state beyond its retention horizon",
            )
        result[label] = dict(height=height, block=block, archive=a, pruned=b)
    return dict(genesis=archive.genesis, requestedRetention=256, checkpoints=result)


class Market:
    def __init__(self, args):
        self.home = args.home.resolve()
        self.meta = json.loads((self.home / "connection.json").read_text())
        self.chain = Chain(
            str(args.wallet.resolve()), self.meta["endpoint"], self.meta["genesis"], timeout=360
        )
        self.owner = self.home / "operator.key"
        self.actors = {}
        self.nonce = {}
        self.checkpoints = []
        self.clock = time.monotonic()
        self.signed_counts = {}
        self.ids = hashlib.sha256()
        self.databases = {"archiveValidator": self.home / "node"}
        self.observer_endpoint = args.observer_rpc
        if args.observer_db:
            require(args.observer_rpc, "provide the pruned observer RPC to bracket its disk readings")
            self.databases["prunedObserver"] = args.observer_db.resolve()
        self.observer = None
        self.actors[self.owner] = list(bytes.fromhex(self.meta["validator"]))
        require(
            self.chain.call("state_getRuntimeVersion", self.chain.genesis)["specName"] == "silt-sdk",
            "wrong runtime",
        )

    def account(self, key, block):
        return self.chain.query({"Account": {"account": self.actors[key]}}, block)

    def sample(self, stage):
        snapshots = {}
        for role, path in self.databases.items():
            if role == "prunedObserver" and self.observer is None:
                self.observer = Chain(self.chain.wallet, self.observer_endpoint, self.chain.genesis)
            peer = self.chain if role == "archiveValidator" else self.observer
            h1, b1 = peer.head()
            size = disk(path)
            h2, b2 = peer.head()
            snapshots[role] = dict(
                heightBefore=h1, blockBefore=b1, heightAfter=h2, blockAfter=b2, **size
            )
        self.checkpoints.append(
            dict(
                stage=stage,
                elapsedSeconds=round(time.monotonic() - self.clock, 3),
                databases=snapshots,
                transactions=dict(self.signed_counts),
            )
        )
        print(
            stage, {k: (v["heightAfter"], v["allocatedBytes"]) for k, v in snapshots.items()}, flush=True
        )

    def quiet(self, stage, blocks):
        start = self.chain.head()[0]
        next_sample = start + min(blocks, 8)
        while self.chain.head()[0] < start + blocks:
            time.sleep(0.35)
            height = self.chain.head()[0]
            if height >= next_sample and next_sample < start + blocks:
                self.sample(stage + "-interval")
                next_sample += 8
        self.sample(stage + "-end")

    def batch(self, operations, name, stride=96):
        records = []
        for off in range(0, len(operations), stride):
            start, block = self.chain.head()
            pending = {}
            for key, action in operations[off : off + stride]:
                if key not in self.nonce:
                    self.nonce[key] = self.account(key, block)["nonce"]
                nonce = self.nonce[key]
                tx = local(
                    self.chain.wallet,
                    "sign",
                    key,
                    data={"genesis": self.chain.genesis, "nonce": nonce, "action": action},
                )
                digest = self.chain.submit(tx).lower().removeprefix("0x")
                require(
                    digest == tx["extrinsic_hash"].lower().removeprefix("0x") and digest not in pending,
                    "signed extrinsic hash differs",
                )
                pending[digest] = (tx["tx_id"], self.actors[key], nonce)
                self.ids.update(bytes.fromhex(digest))
                self.nonce[key] += 1
            height, parent = start + 1, block
            deadline = time.monotonic() + 360
            while pending:
                tip, _ = self.chain.head()
                require(
                    time.monotonic() < deadline, "timed out waiting for finalized signed workload batch"
                )
                while height <= tip and pending:
                    block = self.chain.call("chain_getBlockHash", height)
                    body = self.chain.call("chain_getBlock", block)["block"]
                    require(body["header"]["parentHash"] == parent, "finalized market history diverged")
                    for raw in body["extrinsics"]:
                        digest = hashlib.blake2b(
                            extrinsic_bytes(raw, limit=MAX_BLOCK_ITEM_BYTES), digest_size=32
                        ).hexdigest()
                        match = pending.pop(digest, None)
                        if match is None:
                            continue
                        txid, account, nonce = match
                        receipt = self.chain.query({"Receipt": {"tx": list(bytes.fromhex(txid))}}, block)
                        require(
                            receipt
                            and receipt["account"] == account
                            and receipt["nonce"] == nonce
                            and receipt["error"] is None,
                            f"failed {name} transaction at {height}: {receipt and receipt.get('error')}",
                        )
                        records.append(dict(block=block, height=height, id=txid, fee=receipt["fee"]))
                    height, parent = height + 1, block
                if pending:
                    time.sleep(0.35)
            self.signed_counts[name] = self.signed_counts.get(name, 0) + len(
                operations[off : off + stride]
            )
            self.sample(name)
        return records

    def prepare(self, count):
        actors = self.home / "makers"
        actors.mkdir(mode=0o700)
        keys = [actors / f"{i}.key" for i in range(count)]
        for key in keys:
            self.actors[key] = list(bytes.fromhex(local(self.chain.wallet, "keygen", key)["account"]))
        require(
            len({bytes(a) for a in self.actors.values()}) == count + 1, "duplicate market participant"
        )
        public(
            self.home / "accounts.json",
            {
                "asset": "SOAK",
                "operator": self.actors[self.owner],
                "makers": [self.actors[k] for k in keys],
                "nominator": self.actors[keys[0]],
                "alphaValidator": self.actors[keys[1]],
                "alphaBacker": self.actors[keys[2]],
            },
        )
        self.sample("start")
        # All native funds come from mined or staked rewards on this chain.
        budget = 100_000_000
        while self.account(self.owner, self.chain.head()[1])["free"] < (count * budget + 1_200_000_000):
            time.sleep(0.5)
        self.batch(
            [(self.owner, {"Transfer": {"to": self.actors[k], "amount": budget}}) for k in keys],
            "fund-makers",
        )
        self.batch(
            [
                (keys[0], {"Nominate": {"amount": 10_000_000, "targets": [self.actors[self.owner]]}}),
                (
                    self.owner,
                    paid(
                        "Subnet",
                        "Register",
                        id=ASSET,
                        lot_size=LOT,
                        fixed=True,
                        bootstrap_miner=None,
                        max_burn=1_000_000_000,
                        rules={
                            "policy": "Dot",
                            "admission": "Open",
                            "split": {"miner": 10000, "reviewers": 0, "owner": 0},
                        },
                    ),
                ),
            ],
            "nominate-register",
        )
        self.batch(
            [
                (
                    self.owner,
                    paid(
                        "Subnet",
                        "Open",
                        id=ASSET,
                        version=1,
                        worker=self.actors[self.owner],
                        deadline=self.chain.head()[0] + 32,
                        assignment={"Dot": {"left": [2], "right": [3]}},
                        bounty=0,
                        fee_per_vote=0,
                    ),
                )
            ],
            "assign",
        )
        self.batch(
            [
                (self.owner, paid("Subnet", "Submit", id=ASSET, task=1, output={"Integer": 6})),
                (keys[1], paid("Delegation", "SetCommission", asset=ASSET, take=6553)),
            ],
            "earn-publish-commission",
        )
        alpha = 2_000_000
        self.batch(
            [
                (self.owner, paid("Subnet", "Transfer", id=ASSET, to=self.actors[k], amount=alpha))
                for k in keys
            ],
            "distribute-alpha",
        )
        self.batch(
            [
                (
                    k,
                    paid(
                        "Delegation",
                        "Stake",
                        asset=ASSET,
                        validator=self.actors[keys[1]],
                        amount=400_000,
                    ),
                )
                for k in (keys[1], keys[2])
            ],
            "alpha-stake",
        )
        return keys

    def run(self, args):
        require(
            4 <= args.accounts <= 100
            and args.accounts % 2 == 0
            and 2 <= args.per_side <= 24
            and args.equilibrium_blocks > 0,
            "select an even 4–100 maker population, 2–24 quotes per maker and side, and a positive quiet interval",
        )
        keys = self.prepare(args.accounts)
        self.sample("idle-start")
        self.quiet("idle", args.equilibrium_blocks)
        places = []
        for lap in range(args.per_side):
            for i, k in enumerate(keys):
                for side, price in [("Buy", 120 - (lap + i) % 32), ("Sell", 300 + (7 * lap + i) % 32)]:
                    places.append((k, order("Place", side=side, quantity=SIZE, price=price)))
        self.sample("placement-start")
        self.batch(places, "place")
        self.sample("placement-end")
        peak = book(self.chain, self.chain.head()[1])
        n = args.accounts * args.per_side
        require(
            all(len(peak[s]) == n for s in peak)
            and all(len({bytes(r["owner"]) for r in rows}) == args.accounts for rows in peak.values()),
            "missing peak funded orders",
        )
        owner_keys = {bytes(self.actors[k]): k for k in keys}
        edits, cancels = [], []
        for side, rows in peak.items():
            # Reprice and cancel different orders from the deep end, preserving the initial best quotes for fills.
            for r in rows[-2 * args.accounts : -args.accounts]:
                edits.append(
                    (
                        owner_keys[bytes(r["owner"])],
                        order("Replace", id=r["id"], side=side, quantity=SIZE, price=r["price"]),
                    )
                )
            for r in rows[-args.accounts :]:
                cancels.append((owner_keys[bytes(r["owner"])], order("Cancel", id=r["id"])))
        self.sample("churn-start")
        self.batch(edits, "replace")
        self.batch(cancels, "cancel")
        self.batch(
            [
                (self.owner, order("Immediate", side=side, quantity=SIZE, price=price, min_fill=SIZE))
                for _ in range(args.accounts)
                for side, price in [("Buy", 400), ("Sell", 80)]
            ],
            "take",
        )
        self.batch(places[: 4 * args.accounts], "replenish")
        self.sample("churn-end")
        final = book(self.chain, self.chain.head()[1])
        require(all(len(final[s]) == n for s in final), "churn did not restore both depths")
        # Reserve an identifiable pre-upgrade quote with a maker who earns no chain rewards.
        # This lets the buyer verify the seller's exact native proceeds after activation.
        witness = next(row for row in final["Sell"] if row["owner"] == self.actors[keys[3]])
        self.batch(
            [(keys[3], order("Replace", id=witness["id"], side="Sell", quantity=SIZE, price=250))],
            "witness-ask",
        )
        self.sample("idle-populated-start")
        self.quiet("idle-populated", args.equilibrium_blocks)
        height, b = self.chain.head()
        chosen = book(self.chain, b)
        bid = next(row for row in reversed(chosen["Buy"]) if row["owner"] != self.actors[keys[0]])
        maker = owner_keys[bytes(bid["owner"])]
        signed = local(
            self.chain.wallet,
            "sign",
            maker,
            data={
                "genesis": self.chain.genesis,
                "nonce": self.account(maker, b)["nonce"],
                "action": order("Cancel", id=bid["id"]),
            },
        )
        # Keep the signed instruction local until the state comparison has finished.
        public(self.home / "signed-cancel.json", signed)
        public(
            self.home / "before-actions.json",
            dict(
                block=b,
                height=height,
                bestAsk=chosen["Sell"][0],
                cancelBid=bid,
                signedCancelHash=signed["extrinsic_hash"],
                alphaBacker=self.actors[keys[2]],
                alphaValidator=self.actors[keys[1]],
            ),
        )
        return dict(
            genesis=self.chain.genesis,
            runtime=self.chain.call("state_getRuntimeVersion", b)["specVersion"],
            standbyBlock=b,
            participants=len(self.actors),
            makers=len(keys),
            subnet="SOAK",
            ordersPerSide=n,
            finalizedTransactions=self.signed_counts,
            extrinsicsSha256=self.ids.hexdigest(),
            samples=self.checkpoints,
            retention={
                "archiveValidator": "archive state and blocks",
                **({"prunedObserver": "256 state and blocks"} if self.observer else {}),
            },
            phases={
                name: phase_growth(self.checkpoints, start, end)
                for name, start, end in [
                    ("quietBefore", "idle-start", "idle-end"),
                    ("addOrders", "placement-start", "placement-end"),
                    ("churn", "churn-start", "churn-end"),
                    ("quietWithOrders", "idle-populated-start", "idle-populated-end"),
                ]
            },
            scope="Host filesystem file lengths and allocated blocks for node ParityDB only. Excludes wallets, images, other node files, and Docker VM image capacity. Both nodes are on one machine. Each live directory walk is bracketed by two finalized reads. Rates include ordinary consensus and database allocation or compaction over this finite run.",
        )

    def post(self):
        sealed = json.loads((self.home / "before-actions.json").read_text())
        roster = json.loads((self.home / "accounts.json").read_text())
        for i, a in enumerate(roster["makers"]):
            self.actors[self.home / "makers" / f"{i}.key"] = a
        by_id = {bytes(a): key for key, a in self.actors.items()}
        block = self.chain.head()[1]
        initial = book(self.chain, block)
        ask, bid = sealed["bestAsk"], sealed["cancelBid"]
        require(
            initial["Sell"][0] == ask and bid in initial["Buy"], "selected pre-upgrade quotes changed"
        )

        def alpha(account, at):
            return self.chain.query({"Holding": {"asset": ASSET, "account": account}}, at)["balance"]

        def free(key, at):
            return self.account(key, at)["free"]

        def latest():
            return self.chain.head()[1]

        def parent(tx):
            return self.chain.call("chain_getHeader", tx["block"])["parentHash"]

        # Claim an old bid whose owner is neither an active chain signer nor nominator, so native balance delta is exact.
        canceller = by_id[bytes(bid["owner"])]
        require(
            bid["owner"] not in (roster["nominator"], roster["operator"]),
            "old bid owner earns native rewards",
        )
        presigned = json.loads((self.home / "signed-cancel.json").read_text())
        require(
            presigned["extrinsic_hash"] == sealed["signedCancelHash"],
            "sealed signed cancellation changed",
        )
        self.chain.submit(presigned)
        result = self.chain.wait(presigned, since=sealed["height"], parent=sealed["block"])
        require(
            result["finalized"]
            and result["receipt"]["error"] is None
            and result["receipt"]["account"] == bid["owner"]
            and result["receipt"]["nonce"] == presigned["nonce"],
            "pre-signed cancellation failed after upgrade",
        )
        cancelled = dict(
            height=result["height"],
            block=result["block"],
            fee=result["receipt"]["fee"],
            id=result["tx_id"],
            extrinsicHash=presigned["extrinsic_hash"],
            signedAtHeight=sealed["height"],
        )
        before, after = parent(cancelled), cancelled["block"]
        refund = bid["price"] * (bid["remaining"] // LOT)
        require(
            free(canceller, after) - free(canceller, before) == refund - cancelled["fee"]
            and self.chain.query("Supply", before)["bids"] - self.chain.query("Supply", after)["bids"]
            == refund
            and bid["id"] not in {r["id"] for r in book(self.chain, after)["Buy"]},
            "old bid refund differs",
        )
        require(ask["owner"] != self.actors[self.owner], "post-upgrade buyer owns standing ask")
        fill = self.batch(
            [
                (
                    self.owner,
                    order(
                        "Immediate",
                        side="Buy",
                        quantity=ask["remaining"],
                        price=ask["price"],
                        min_fill=ask["remaining"],
                    ),
                )
            ],
            "post-fill",
        )[0]
        before, after = parent(fill), fill["block"]
        proceeds = ask["price"] * (ask["remaining"] // LOT)
        require(
            alpha(self.actors[self.owner], after) - alpha(self.actors[self.owner], before)
            == ask["remaining"]
            and free(by_id[bytes(ask["owner"])], after) - free(by_id[bytes(ask["owner"])], before)
            == proceeds
            and ask["id"] not in {r["id"] for r in book(self.chain, after)["Sell"]},
            "old ask settlement differs",
        )
        backer, validator = roster["alphaBacker"], roster["alphaValidator"]
        pos = {"SubnetPosition": {"asset": ASSET, "holder": backer, "validator": validator}}
        exit_tx = self.batch(
            [
                (
                    by_id[bytes(backer)],
                    paid("Delegation", "Withdraw", asset=ASSET, validator=validator, amount=None),
                )
            ],
            "post-unstake",
        )[0]
        before, after = parent(exit_tx), exit_tx["block"]
        redeemed = alpha(backer, after) - alpha(backer, before)
        require(
            redeemed == self.chain.query(pos, before)["stake"] > 0
            and self.chain.query(pos, after)["stake"] == 0,
            "old alpha stake redemption differs",
        )
        return dict(
            genesis=self.chain.genesis,
            runtime=self.chain.call("state_getRuntimeVersion", latest())["specVersion"],
            preUpgradeBlock=sealed["block"],
            fill=dict(
                **fill, oldId=ask["id"], alphaReceived=ask["remaining"], makerSiltReceived=proceeds
            ),
            cancel=dict(**cancelled, oldId=bid["id"], siltReleased=refund),
            alphaExit=dict(**exit_tx, alphaReceived=redeemed),
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("phase", choices=("run", "post", "retention"))
    parser.add_argument("--home", type=Path, required=True)
    parser.add_argument("--wallet", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--observer-db", type=Path)
    parser.add_argument("--observer-rpc")
    parser.add_argument("--old-height", type=int, default=40)
    parser.add_argument("--accounts", type=int, default=64)
    parser.add_argument("--per-side", type=int, default=16)
    parser.add_argument("--equilibrium-blocks", type=int, default=32)
    args = parser.parse_args()
    os.umask(0o077)
    require(not args.output.exists(), "choose a fresh receipt file")
    m = Market(args)
    if args.phase == "retention":
        result = retention(m.chain, args.observer_rpc, args.old_height)
    else:
        result = m.run(args) if args.phase == "run" else m.post()
    public(args.output, result)
    print("Completed " + args.phase, flush=True)
