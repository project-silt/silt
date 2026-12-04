"""Time signed market trades under packet impairment and a two-against-two NPoS partition."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import statistics
import sys
import tempfile
import threading
import time

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent), str(HERE.parents[1] / "clients")]
from sdk_docker import parallel, require, wait
from sdk_funded_localnet import launch_funded_localnet
from sdk_wallet import extrinsic_bytes
from run import image_facts
from partition_audit import audit_finalized
from partition_links import PartitionLinks
from partition_trades import prepare_market


def wire_hash(wire):
    return "0x" + hashlib.blake2b(extrinsic_bytes(wire), digest_size=32).hexdigest()


def launch_thread(stack, task):
    stop = threading.Event()
    worker = ThreadPoolExecutor(max_workers=1)
    future = worker.submit(task, stop)
    def finish():
        stop.set()
        worker.shutdown(wait=True)
        future.result()
    stack.callback(finish)
    return stop, future


class Arrivals:
    def __init__(self, chain, start, wanted):
        self.chain, self.height, self.wanted = chain, start, wanted
        self.trades = {}
        self.blocks = {}
        self.observed_ns = {}

    def collect(self, stop):
        while not stop.is_set():
            tip, tip_hash = self.chain.head()
            seen = time.monotonic_ns()
            for h in range(self.height + 1, tip + 1):
                block = tip_hash if h == tip else self.chain.call("chain_getBlockHash", h)
                body = self.chain.call("chain_getBlock", block)["block"]
                require(int(body["header"]["number"], 16) == h, "observer returned wrong height")
                if h - 1 in self.blocks:
                    require(body["header"]["parentHash"] == self.blocks[h - 1], "observer history changed")
                self.blocks[h] = block
                self.observed_ns[h] = seen
                for wire in body["extrinsics"]:
                    key = wire_hash(wire)
                    if key in self.wanted:
                        require(key not in self.trades, "trade executed twice")
                        self.trades[key] = (h, block, seen)
            self.height = tip
            stop.wait(0.12)


def record_heads(nodes):
    return parallel(nodes, lambda n: n.rpc("chain_getFinalizedHead"))


def summary(rows):
    values = sorted(row["waitMs"] for row in rows)
    return dict(trades=len(values), minMs=min(values), medianMs=statistics.median(values), maxMs=max(values))


def rehearse(home, image, wallet, split_seconds, *, delay_ms, jitter_ms, loss_percent, require_impaired_recovery):
    binaries = image_facts(image)
    with launch_funded_localnet(home, image, wallet, expected_version=33) as (chain, _, meta):
        market = prepare_market(chain, home, count_per_side=96)
        validators, observer = meta["validators"], meta["observer"]
        nodes = [*validators, observer]
        ingress = [validators[0], validators[2]]
        start, anchor = chain.head()
        clock = time.monotonic_ns()
        def ms(ns):
            return round((ns - clock) / 1e6, 1)
        links = PartitionLinks(validators, observer, delay_ms=delay_ms, jitter_ms=jitter_ms,
                               loss_percent=loss_percent)
        wanted = {s["extrinsic_hash"] for batch in market.signed for s in batch}
        arrivals = Arrivals(chain, start, wanted)
        rows, submitted, phases = [], [], []
        def phase(name):
            phases.append(dict(name=name, startMs=ms(time.monotonic_ns())))
            print(name, flush=True)

        def send(stop):
            def place(side, signed):
                sent = time.monotonic_ns()
                label = phases[-1]["name"]
                result = ingress[side].rpc("author_submitExtrinsic", signed["extrinsic"])
                ack = time.monotonic_ns()
                require(result == signed["extrinsic_hash"], "transaction hash differs at submission")
                return dict(side=("left", "right")[side], phase=label, hash=result, txId=signed["tx_id"],
                            nonce=signed["nonce"], sentMs=ms(sent), acceptedMs=ms(ack))
            next_pair = time.monotonic()
            with ThreadPoolExecutor(max_workers=2) as senders:
                for a, b in zip(*market.signed):
                    if stop.wait(max(0, next_pair - time.monotonic())):
                        return
                    pair = [senders.submit(place, i, s) for i, s in enumerate((a,b))]
                    rows.extend(f.result() for f in pair)
                    submitted.extend((a,b))
                    next_pair = max(next_pair + 3, time.monotonic())
                raise RuntimeError("workload ran out of funded orders")

        with ExitStack() as jobs:
            jobs.callback(links.clear)
            _, monitor = launch_thread(jobs, arrivals.collect)
            phase("healthy")
            send_stop, sending = launch_thread(jobs, send)
            def check_workers():
                for task in (monitor, sending):
                    if task.done():
                        task.result()
            def filled(label, count):
                check_workers()
                return sum(r["hash"] in arrivals.trades for r in rows if r["phase"] == label) >= count

            def hold(seconds):
                until = time.monotonic() + seconds
                while time.monotonic() < until:
                    check_workers()
                    time.sleep(min(0.25, max(0, until - time.monotonic())))

            wait("healthy trades finalized", lambda: filled("healthy", 6), 100)
            phase("applying impairment")
            impaired = links.impair()
            phase("impaired")
            # End the phase by elapsed time even if consensus is slow under loss.
            hold(24)
            phase("disconnecting")
            partition = links.split()
            require(any(dev["drops"] > 0 for devices in partition["beforeDetachCounters"].values()
                        for dev in devices), "no packet drops measured on the impaired validators")
            phase("isolated")
            frozen = record_heads(nodes)
            frozen_heights = parallel(nodes, lambda n: int(n.rpc("chain_getHeader", frozen[n.index])["number"], 16))
            samples = []
            deadline = time.monotonic() + split_seconds
            while time.monotonic() < deadline:
                check_workers()
                heads = record_heads(nodes)
                require(heads == frozen, "a node finalized a new block while two-against-two")
                samples.append(dict(atMs=ms(time.monotonic_ns()), heads=heads))
                time.sleep(min(2, max(0, deadline - time.monotonic())))
            isolated_rows = [r for r in rows if r["phase"] == "isolated"]
            require(all(sum(r["side"] == side for r in isolated_rows) >= 3 for side in ("left","right")),
                    "missing bilateral order flow during partition")
            pending = [set(wire_hash(xt) for xt in n.rpc("author_pendingExtrinsics")) for n in ingress]
            pool_proof = {}
            for side, name in enumerate(("left", "right")):
                local = {r["hash"] for r in isolated_rows if r["side"] == name}
                require(local <= pending[side] and local.isdisjoint(pending[1-side]),
                        f"isolated {name} orders did not stay exclusively in the local pool")
                pool_proof[name] = sorted(local)
            require(record_heads(nodes) == frozen, "finality moved before reconnection")
            phase("reconnecting")
            heal_start = time.monotonic_ns()
            restored = links.heal()
            phase("reconnected with impairment")
            hold(30)
            if require_impaired_recovery:
                wait("entire isolated backlog finalized while packet loss remained active",
                     lambda: all(r["hash"] in arrivals.trades for r in isolated_rows)
                     and filled("reconnected with impairment", 4), 90)
            phase("removing impairment")
            counters = links.counters()
            cleared = links.clear()
            phase("restored")
            wait("restored trades finalized", lambda: filled("restored", 6), 150)
            send_stop.set()
            sending.result(timeout=20)
            def all_arrived():
                if monitor.done():
                    monitor.result()
                return all(r["hash"] in arrivals.trades for r in rows)
            wait("every acknowledged trade finalized without resubmitting", all_arrived, 180)
            for row in rows:
                height, block, seen = arrivals.trades[row["hash"]]
                row.update(height=height, block=block, seenFinalMs=ms(seen),
                           waitMs=round(ms(seen)-row["sentMs"], 1))
                require(row["waitMs"] >= 0, "finality predates submission")
            resumed_height = max(frozen_heights) + 1
            require(resumed_height in arrivals.observed_ns, "missing arrival time for first restored block")
            resume_ms = round((arrivals.observed_ns[resumed_height] - restored["linksChangedMonotonicNs"]) / 1e6, 1)
            require(all(r["seenFinalMs"] >= ms(heal_start) for r in rows if r["phase"]=="isolated"),
                    "fully isolated trade finalized before reconnection")
            # A retry of already-finalized bytes at the opposite ingress cannot consume a second fee or fill.
            retries = []
            for side, group in enumerate(("left", "right")):
                row = next(r for r in rows if r["phase"] == "isolated" and r["side"] == group)
                tx = next(s for s in submitted if s["extrinsic_hash"] == row["hash"])
                try:
                    ingress[1-side].rpc("author_submitExtrinsic", tx["extrinsic"])
                except RuntimeError as err:
                    message = str(err).lower()
                    recently_seen = "'code': 1012" in message and "temporarily banned" in message
                    require(recently_seen or any(term in message for term in ("outdated","stale","already","duplicate")),
                            f"unexpected rejection on duplicate: {err}")
                    retries.append(dict(hash=row["hash"], result="previously included signed bytes refused",
                                        reason="temporarily banned by pool" if recently_seen else "duplicate or outdated"))
                else:
                    raise RuntimeError("finalized trade resubmission accepted")
            tip = chain.head()[0]
            end = tip + 3
            wait("three more finalized heights after duplicate checks", lambda: arrivals.height >= end)
        wait("all five nodes reached the audit endpoint", lambda: min(parallel(nodes, lambda n: n.final())) >= end)
        print("Verifying every finalized height, reward and fill on five nodes", flush=True)
        accounting = audit_finalized(chain, meta, start+1, end)
        market_audit = market.audit(chain, start+1, end, submitted)
        require(accounting["uniqueSignedTransactions"] == len(submitted) == len(market_audit["fills"]),
                "canonical transaction count differs from acknowledged trades and audited fills")
        replicas = parallel(nodes, lambda n: market.audit_replica(n, start+1, end, submitted))
        require(len({json.dumps(x, sort_keys=True) for x in replicas}) == 1, "replica market audits differ")
        by_phase = {p["name"]: summary([r for r in rows if r["phase"] == p["name"]])
                    for p in phases if any(r["phase"] == p["name"] for r in rows)}
        return dict(scope="Disposable single-host Docker network, four elected validators and an archive observer.",
                    binaries=binaries, launch=meta["launch"], firstParent=anchor, firstHeight=start+1, lastHeight=end,
                    ingressValidatorIndices=[0,2], phaseChanges=phases, submitPairIntervalMs=3000, observerPollMs=120,
                    measuredFrom="Start of local RPC submission to first observation of finalized inclusion at the archive observer.",
                    impairment=impaired, partition=partition, heal=restored, countersBeforeClear=counters, clear=cleared,
                    stableIsolationSeconds=split_seconds, requiredImpairedRecovery=require_impaired_recovery,
                    firstRestoredHeight=resumed_height,
                    firstFinalityAfterLinksReturnedMs=resume_ms, frozenHeights=frozen_heights, frozenNodeHashes=frozen,
                    frozenSamples=samples, isolatedLocalPoolTradeHashes=pool_proof, healStartedMs=ms(heal_start),
                    bySubmissionPhase=by_phase, trades=rows, duplicateResubmissions=retries,
                    blockAudit=accounting, marketAudit=market_audit, marketReplicaReadbacks=replicas)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="silt-sdk:aligned-slots-v33-r1")
    parser.add_argument("--wallet", required=True, type=Path)
    parser.add_argument("--split-seconds", default=30, type=int)
    parser.add_argument("--delay-ms", type=int, default=70)
    parser.add_argument("--jitter-ms", type=int, default=25)
    parser.add_argument("--loss-percent", type=float, default=2)
    parser.add_argument("--require-impaired-recovery", action="store_true",
                        help="require the isolated backlog to finalize before removing network impairment")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.split_seconds < 15 or args.split_seconds > 65:
        parser.error("choose a split of 15 to 65 seconds for the funded order stream")
    if not 0 < args.delay_ms <= 500 or not 0 <= args.jitter_ms < args.delay_ms or not 0 < args.loss_percent <= 10:
        parser.error("choose 1–500 ms delay, smaller nonnegative jitter and loss above 0% and at most 10%")
    if args.output.exists():
        parser.error("use a fresh report path")
    with tempfile.TemporaryDirectory(prefix="silt-partition-trades-") as tmp:
        report = rehearse(Path(tmp)/"network", args.image, args.wallet.resolve(), args.split_seconds,
                          delay_ms=args.delay_ms, jitter_ms=args.jitter_ms, loss_percent=args.loss_percent,
                          require_impaired_recovery=args.require_impaired_recovery)
    with args.output.open("x") as f:
        json.dump(report, f, indent=2)
        f.write("\n")
    print(json.dumps(report["bySubmissionPhase"]), flush=True)


if __name__ == "__main__":
    main()
