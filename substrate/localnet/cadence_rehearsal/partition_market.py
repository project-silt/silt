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
from sdk_wallet import extrinsic_bytes, normalize_hash
from run import image_facts
from partition_audit import audit_finalized
from partition_links import PartitionLinks, queue_continuity
from partition_trades import prepare_market
from recovery_timeline import calibrate, measured
from observer_delivery import measure_delivery
from recovery_sockets import SocketSampler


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
    def __init__(self, chain, start, wanted, *, trace=False):
        self.chain, self.height, self.wanted = chain, start, wanted
        self.trades = {}
        self.blocks = {}
        self.observed_ns = {}
        self.trace = trace
        self.polls = {}

    def collect(self, stop):
        while not stop.is_set():
            if self.trace:
                # The same two RPCs as Chain.head; time each original request.
                poll_start = time.monotonic_ns()
                tip_hash = normalize_hash(self.chain.call("chain_getFinalizedHead"))
                hash_seen = time.monotonic_ns()
                header = self.chain.call("chain_getHeader", tip_hash)
                require(header, "node lacks the requested head header")
                tip = int(header["number"], 16)
            else:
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
                if self.trace:
                    self.polls[h] = dict(start=poll_start, hash=hash_seen, header=seen,
                                         scan=time.monotonic_ns(), reportedHeight=tip)
            self.height = tip
            stop.wait(0.12)


def record_heads(nodes):
    return parallel(nodes, lambda n: n.rpc("chain_getFinalizedHead"))


def summary(rows):
    values = sorted(row["waitMs"] for row in rows)
    return dict(trades=len(values), minMs=min(values), medianMs=statistics.median(values), maxMs=max(values))


def failed_node_observation(node):
    result = dict(node=node.index)
    try:
        block = node.rpc("chain_getFinalizedHead")
        result.update(finalizedHash=block, height=int(node.rpc("chain_getHeader", block)["number"], 16),
                      connectedPeers=node.rpc("system_health")["peers"])
        result["pendingTradeHashes"] = [wire_hash(x) for x in node.rpc("author_pendingExtrinsics")]
    except Exception as error:
        result["unavailable"] = type(error).__name__
    return result


def rehearse(home, image, wallet, split_seconds, *, delay_ms, jitter_ms, loss_percent,
             require_impaired_recovery, sustain_impairment=False, split_height=None, progress=None, recovery_timeline=False,
             tcp_retry_cap_ms=None, recovery_sockets=False, continuous_loss_split=False):
    recovery_timeline = recovery_timeline or recovery_sockets
    sustain_impairment = sustain_impairment or continuous_loss_split
    partition_mode = "ingress-filter" if continuous_loss_split else "bridge-detach"
    progress = {} if progress is None else progress
    binaries = image_facts(image)
    progress.update(binaries=binaries, sustainedImpairment=sustain_impairment, partitionMode=partition_mode,
                    delayMs=delay_ms, jitterMs=jitter_ms, lossPercent=loss_percent,
                    requestedIsolationSeconds=split_seconds, requestedSplitHeight=split_height)
    with launch_funded_localnet(home, image, wallet, expected_version=33,
                               node_log="silt::recovery=debug" if recovery_timeline else None,
                               tcp_retry_cap_ms=tcp_retry_cap_ms) as (chain, _, meta), ExitStack() as cleanup:
        # Fund the entire stream up front, including the bounded wait for lossy recovery.
        market = prepare_market(chain, home, count_per_side=180 if sustain_impairment else 96)
        validators, observer = meta["validators"], meta["observer"]
        nodes = [*validators, observer]
        if tcp_retry_cap_ms is not None:
            settings = parallel(nodes, lambda n: n.inside("cat", "/proc/sys/net/ipv4/tcp_rto_max_ms",
                                                           "/proc/sys/net/ipv4/tcp_retries2").split())
            require(settings == [[str(tcp_retry_cap_ms), "255"]] * len(nodes),
                    "the nodes did not start with the requested TCP retry profile")
            progress["tcpRetryProfile"] = dict(maxRetransmitMs=tcp_retry_cap_ms, retries2=255,
                                               verifiedNodes=len(settings), scope="node containers")
        ingress = [validators[0], validators[2]]
        calibration = calibrate(nodes, parallel) if recovery_timeline else None
        start, anchor = chain.head()
        clock = time.monotonic_ns()
        def ms(ns):
            return round((ns - clock) / 1e6, 1)
        links = PartitionLinks(validators, observer, delay_ms=delay_ms, jitter_ms=jitter_ms,
                               loss_percent=loss_percent, continuous=continuous_loss_split)
        if continuous_loss_split:
            progress["networkBeforeIsolation"] = links.prepare_filters()
        wanted = {s["extrinsic_hash"] for batch in market.signed for s in batch}
        arrivals = Arrivals(chain, start, wanted, trace=recovery_timeline)
        rows, submitted, phases = [], [], []
        progress.update(firstParent=anchor, firstHeight=start+1, phaseChanges=phases)
        cleanup.callback(links.clear)
        sockets = None
        cleanup.callback(lambda: sockets.close() if sockets is not None else None)

        def capture_failure(error_type, _value, _traceback):
            if error_type is None:
                return
            progress.update(auditPassed=False, acknowledgedTradeCount=len(rows),
                            observationHeight=arrivals.height,
                            failureObservedMs=ms(time.monotonic_ns()),
                            nodesAtFailure=parallel(nodes, failed_node_observation))
            trades = []
            for row in rows:
                item = row.copy()
                arrival = arrivals.trades.get(item["hash"])
                if arrival:
                    height, block, seen = arrival
                    item.update(height=height, block=block, seenFinalMs=ms(seen))
                trades.append(item)
            progress["trades"] = trades
            if calibration and "heal" in progress and "frozenHeights" in progress:
                try:
                    h = max(progress["frozenHeights"]) + 1
                    origin = progress["heal"]["linksChangedMonotonicNs"]
                    observed = arrivals.observed_ns.get(h)
                    progress.update(firstRestoredHeight=h, firstRestoredHash=arrivals.blocks.get(h),
                                    linksReturnedRunMs=ms(origin),
                                    firstFinalityAfterLinksReturnedMs=round((observed-origin)/1e6,1) if observed else None)
                    progress["recoveryTimeline"] = measured(progress, nodes, calibration, parallel)
                except Exception as err:
                    progress["recoveryTimelineUnavailable"] = type(err).__name__
            if sockets and "heal" in progress:
                progress["socketRecovery"] = sockets.finish(progress)
            try:
                progress["countersAtFailure"] = links.counters()
            except Exception as error:
                progress["countersUnavailable"] = type(error).__name__

        cleanup.push(capture_failure)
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
                    # A bilateral send can succeed on one side before the other encounters an error.
                    for f, signed in zip(pair, (a, b)):
                        if f.exception() is None:
                            rows.append(f.result())
                            submitted.append(signed)
                    for f in pair:
                        f.result()
                    next_pair = max(next_pair + 3, time.monotonic())
                raise RuntimeError("workload ran out of funded orders")

        with ExitStack() as jobs:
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

            def await_work(label, predicate, timeout):
                progress["pendingCheck"] = label
                until = time.monotonic() + timeout
                while time.monotonic() < until:
                    check_workers()
                    if predicate():
                        progress.pop("pendingCheck", None)
                        return
                    time.sleep(0.2)
                raise TimeoutError(label)

            def hold(seconds):
                until = time.monotonic() + seconds
                while time.monotonic() < until:
                    check_workers()
                    time.sleep(min(0.25, max(0, until - time.monotonic())))

            baseline_trades = 6 if split_height is None else 4
            await_work("healthy trades finalized", lambda: filled("healthy", baseline_trades), 100)
            phase("applying impairment")
            impaired = links.impair()
            progress["impairment"] = impaired
            phase("impaired")
            if split_height is None:
                # End the phase by elapsed time even if consensus is slow under loss.
                hold(24)
            else:
                await_work("all five nodes finalized the requested split height",
                           lambda: min(parallel(nodes, lambda n: n.final())) >= split_height, 120)
            phase("disconnecting")
            partition = links.split()
            progress["partition"] = partition
            pre_split_queues = partition["queuesBeforeIsolation" if continuous_loss_split else "beforeDetachCounters"]
            require(any(dev["drops"] > 0 for devices in pre_split_queues.values()
                        for dev in devices), "no packet drops measured on the impaired validators")
            phase("isolated")
            frozen = record_heads(nodes)
            frozen_heights = parallel(nodes, lambda n: int(n.rpc("chain_getHeader", frozen[n.index])["number"], 16))
            if split_height is not None:
                require(frozen_heights == [split_height] * len(nodes), "split missed its requested finalized height")
            samples = []
            progress.update(frozenNodeHashes=frozen, frozenHeights=frozen_heights, frozenSamples=samples)
            if recovery_sockets:
                sockets = SocketSampler(links, split_seconds + 55)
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
            progress["isolatedLocalPoolTradeHashes"] = pool_proof
            phase("reconnecting")
            heal_start = time.monotonic_ns()
            restored = links.heal()
            progress["heal"] = restored
            phase("reconnected with impairment")
            hold(30)
            if sustain_impairment:
                # Wait for a fixed prefix while both buyers keep placing later orders.
                # Requiring the entire live queue to be empty would move the goalposts.
                recovery_prefix = list(rows)
                require(all(sum(r["phase"] == "reconnected with impairment" and r["side"] == side
                                for r in recovery_prefix) >= 3 for side in ("left", "right")),
                        "recovery requires fresh orders from both buyers")
                progress["recoveryPrefixTrades"] = len(recovery_prefix)
                await_work("pre-split, isolated and post-heal prefix finalized under sustained impairment",
                           lambda: all(r["hash"] in arrivals.trades for r in recovery_prefix), 120)
                phase("continuing trades after recovery")
                await_work("additional bilateral buys finalized under sustained impairment",
                           lambda: all(any(r["phase"] == "continuing trades after recovery" and r["side"] == side
                                           and r["hash"] in arrivals.trades for r in rows)
                                       for side in ("left", "right")), 45)
            elif require_impaired_recovery:
                await_work("entire isolated backlog finalized while packet loss remained active",
                     lambda: all(r["hash"] in arrivals.trades for r in isolated_rows)
                     and filled("reconnected with impairment", 4), 90)
            if not sustain_impairment:
                phase("removing impairment")
                counters = links.counters()
                cleared = links.clear()
                phase("restored")
                await_work("restored trades finalized", lambda: filled("restored", 6), 150)
            send_stop.set()
            sending.result(timeout=20)
            sending_stopped = ms(time.monotonic_ns())
            def all_arrived():
                if monitor.done():
                    monitor.result()
                return all(r["hash"] in arrivals.trades for r in rows)
            await_work("every acknowledged trade finalized without resubmitting", all_arrived, 180)
            for row in rows:
                height, block, seen = arrivals.trades[row["hash"]]
                row.update(height=height, block=block, seenFinalMs=ms(seen),
                           waitMs=round(ms(seen)-row["sentMs"], 1))
                require(row["waitMs"] >= 0, "finality predates submission")
            resumed_height = max(frozen_heights) + 1
            require(resumed_height in arrivals.observed_ns, "missing arrival time for first restored block")
            if continuous_loss_split:
                require(arrivals.observed_ns[resumed_height] >= restored["filterRemovalWindow"]["notBeforeMonotonicNs"],
                        "first post-split finality preceded the start of filter removal")
            elif sustain_impairment:
                require(arrivals.observed_ns[resumed_height] >= restored["queuesRestoredMonotonicNs"],
                        "first post-split finality preceded verification of restored packet loss")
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
            progress.update(replayCheckHeight=tip, duplicateResubmissions=retries)
            await_work("three more finalized heights after duplicate checks", lambda: arrivals.height >= end, 150)
        wait("all five nodes reached the audit endpoint", lambda: min(parallel(nodes, lambda n: n.final())) >= end)
        progress["pendingCheck"] = "all-five-node market and reward audit"
        print("Verifying every finalized height, reward and fill on five nodes", flush=True)
        accounting = audit_finalized(chain, meta, start+1, end)
        market_audit = market.audit(chain, start+1, end, submitted)
        require(accounting["uniqueSignedTransactions"] == len(submitted) == len(market_audit["fills"]),
                "canonical transaction count differs from acknowledged trades and audited fills")
        replicas = parallel(nodes, lambda n: market.audit_replica(n, start+1, end, submitted))
        require(len({json.dumps(x, sort_keys=True) for x in replicas}) == 1, "replica market audits differ")
        progress.pop("pendingCheck", None)
        audit_completed = time.monotonic_ns()
        if sustain_impairment:
            counters = links.counters()
            before = restored["queuesAfterRelease" if continuous_loss_split else "interfacesAfterReattach"]
            require(all(len(devices) == 2 for devices in counters.values()) and len(counters) == 4,
                    "missing impairment on a validator before completing the audit")
            def drops(snapshot):
                return sum(dev["drops"] for devices in snapshot.values() for dev in devices)
            require(drops(counters) > drops(before), "no further packet drops after reconnection")
            cleared = links.clear()
            require(cleared["startedMonotonicNs"] >= audit_completed, "impairment removed before the audit finished")
        by_phase = {p["name"]: summary([r for r in rows if r["phase"] == p["name"]])
                    for p in phases if any(r["phase"] == p["name"] for r in rows)}
        report = dict(scope="Disposable single-host Docker network, four elected validators and an archive observer.",
                    binaries=binaries, partitionMode=partition_mode, launch=meta["launch"], firstParent=anchor, firstHeight=start+1, lastHeight=end,
                    ingressValidatorIndices=[0,2], phaseChanges=phases, submitPairIntervalMs=3000, observerPollMs=120,
                    measuredFrom="Start of local RPC submission to first observation of finalized inclusion at the archive observer.",
                    impairment=impaired, partition=partition, heal=restored, countersBeforeClear=counters, clear=cleared,
                    stableIsolationSeconds=split_seconds, requestedSplitHeight=split_height,
                    requiredImpairedRecovery=require_impaired_recovery or sustain_impairment,
                    sustainedImpairment=sustain_impairment, sendingStoppedMs=sending_stopped, auditPassed=True,
                    auditCompletedMs=ms(audit_completed), impairmentClearingStartedMs=ms(cleared["startedMonotonicNs"]),
                    replayCheckHeight=tip,
                    firstRestoredHeight=resumed_height, linksReturnedRunMs=ms(restored["linksChangedMonotonicNs"]),
                    firstFinalityAfterLinksReturnedMs=resume_ms, frozenHeights=frozen_heights, frozenNodeHashes=frozen,
                    frozenSamples=samples, isolatedLocalPoolTradeHashes=pool_proof, healStartedMs=ms(heal_start),
                    bySubmissionPhase=by_phase, trades=rows, duplicateResubmissions=retries,
                    blockAudit=accounting, marketAudit=market_audit, marketReplicaReadbacks=replicas)
        if continuous_loss_split:
            report["networkBeforeIsolation"] = progress["networkBeforeIsolation"]
            report["queueContinuity"] = queue_continuity([
                ("impair.interfaces", impaired["interfaces"]),
                ("partition.queuesBeforeIsolation", pre_split_queues),
                ("partition.queuesAfterIsolation", partition["queuesAfterIsolation"]),
                ("heal.queuesBeforeRelease", restored["queuesBeforeRelease"]),
                ("heal.queuesAfterRelease", before),
                ("countersBeforeClear", counters),
                ("clear.interfacesBeforeClear", cleared["interfacesBeforeClear"]),
            ], links.settings)
            window = restored["filterRemovalWindow"]
            observed = arrivals.observed_ns[resumed_height]
            report["firstFinalityAfterFilterReleaseRangeMs"] = dict(
                lower=round(max(0, observed - window["notAfterMonotonicNs"]) / 1e6, 1),
                upper=round((observed - window["notBeforeMonotonicNs"]) / 1e6, 1))
        if tcp_retry_cap_ms is not None:
            report["tcpRetryProfile"] = progress["tcpRetryProfile"]
        if calibration:
            report["recoveryTimeline"] = measured(report, nodes, calibration, parallel)
            report["observerDelivery"] = measure_delivery(report, nodes, arrivals.polls, parallel)
        if sockets:
            report["socketRecovery"] = sockets.finish(report)
        return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="silt-sdk:aligned-slots-v33-r3")
    parser.add_argument("--wallet", required=True, type=Path)
    parser.add_argument("--split-seconds", default=30, type=int)
    parser.add_argument("--delay-ms", type=int, default=70)
    parser.add_argument("--jitter-ms", type=int, default=25)
    parser.add_argument("--loss-percent", type=float, default=2)
    parser.add_argument("--require-impaired-recovery", action="store_true",
                        help="require the isolated backlog to finalize before removing network impairment")
    parser.add_argument("--split-height", type=int, help="isolate the pairs at this exact finalized height")
    parser.add_argument("--continuous-loss-split", action="store_true",
                        help="partition by Ethernet ingress filters and preserve the same loss queues through the audit")
    parser.add_argument("--sustain-impairment", action="store_true",
                        help="keep packet loss active through all trades, replay checks, later blocks and five-node audits")
    parser.add_argument("--recovery-timeline", action="store_true", help="instrument checkpoint phases and include a calibrated recovery timeline")
    parser.add_argument("--recovery-sockets", action="store_true", help="sample established validator TCP sockets and enable the calibrated timeline")
    parser.add_argument("--tcp-retry-cap-ms", type=int, choices=[1000, 4000],
                        help="set a TCP retransmit ceiling in the five private Docker namespaces")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.split_seconds < 15 or args.split_seconds > 65:
        parser.error("choose a split of 15 to 65 seconds for the funded order stream")
    if not 0 < args.delay_ms <= 500 or not 0 <= args.jitter_ms < args.delay_ms or not 0 < args.loss_percent <= 10:
        parser.error("choose 1–500 ms delay, smaller nonnegative jitter and loss above 0% and at most 10%")
    if args.output.exists():
        parser.error("use a fresh report path")
    progress = {}
    try:
        with tempfile.TemporaryDirectory(prefix="silt-partition-trades-") as tmp:
            report = rehearse(Path(tmp)/"network", args.image, args.wallet.resolve(), args.split_seconds,
                              delay_ms=args.delay_ms, jitter_ms=args.jitter_ms, loss_percent=args.loss_percent,
                              require_impaired_recovery=args.require_impaired_recovery,
                              sustain_impairment=args.sustain_impairment, split_height=args.split_height, progress=progress,
                              recovery_timeline=args.recovery_timeline, tcp_retry_cap_ms=args.tcp_retry_cap_ms,
                              recovery_sockets=args.recovery_sockets, continuous_loss_split=args.continuous_loss_split)
    except Exception as error:
        # RPC errors can contain entire packets or local paths. Publish public ledger observations only.
        progress.update(status="incomplete", auditPassed=False, failureType=type(error).__name__)
        with args.output.open("x") as f:
            json.dump(progress, f, indent=2)
            f.write("\n")
        raise
    with args.output.open("x") as f:
        json.dump(report, f, indent=2)
        f.write("\n")
    print(json.dumps(report["bySubmissionPhase"]), flush=True)


if __name__ == "__main__":
    main()
