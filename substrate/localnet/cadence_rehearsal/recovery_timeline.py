"""Measure the time from restored bridges to finalized orders during a partition rehearsal."""
import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import time


def ms(ns):
    return round(ns / 1_000_000, 1)


def calibrate(nodes, parallel):
    def sample(node):
        start = time.monotonic_ns()
        guest = int(node.inside("python3", "-c", "import time; print(time.time_ns())"))
        return dict(startNs=start, endNs=time.monotonic_ns(), guestWallNs=guest)
    return dict(zip((str(n.index) for n in nodes), parallel(nodes, sample)))


def align(guest_ns, samples, origin):
    def bounds(sample):
        return (sample["startNs"] - sample["guestWallNs"], sample["endNs"] - sample["guestWallNs"])
    lo = min(bounds(s)[0] for s in samples)
    hi = max(bounds(s)[1] for s in samples)
    return ms(guest_ns + (lo + hi)//2 - origin), round((hi-lo)/2e6, 2)


def restore_reference(receipt):
    if receipt.get("partitionMode","bridge-detach")=="ingress-filter":
        return "completion of removing the isolation filters"
    return "completion of both bridge reattachments"


def host_markers(receipt):
    heal = receipt["heal"]
    origin = heal["linksChangedMonotonicNs"]
    return {what:ms(heal[key + "MonotonicNs"] - origin) for what, key in
            (("crossHalfTrafficRestored", "linksChanged"), ("lossQueuesVerified", "queuesRestored"),
             ("allTcpRoutesVerified", "verified"))}


def workload_markers(receipt):
    first = receipt.get("firstRestoredHeight")
    first_latency = receipt.get("firstFinalityAfterLinksReturnedMs")
    rows = [row for row in receipt.get("trades", []) if "height" in row and "seenFinalMs" in row]
    origin = receipt.get("linksReturnedRunMs")
    if origin is None and first_latency is not None:
        first_sample = next((r for r in rows if r["height"] == first), None)
        if first_sample:
            origin = first_sample["seenFinalMs"] - first_latency
    if origin is None or first is None:
        return dict(firstFinalizedBlock=first_latency, firstFinalizedTrade=None,
                    firstIsolatedTrade=None, allIsolatedTrades=None)
    restored = [r for r in rows if r["height"] >= first]
    isolated = [r for r in restored if r["phase"] == "isolated"]
    isolated_total = sum(r["phase"] == "isolated" for r in receipt.get("trades", []))
    def when(records, pick):
        return round(pick(r["seenFinalMs"] for r in records)-origin, 1) if records else None
    return dict(firstFinalizedBlock=first_latency, firstFinalizedTrade=when(restored, min),
                firstIsolatedTrade=when(isolated, min),
                allIsolatedTrades=when(isolated, max) if len(isolated)==isolated_total else None)


def event(source, fields, ids, sides, sample, origin):
    phase = fields.get("phase")
    name = fields["event"]
    if name not in ("view_observed", "peer_accepted", "wish_reply_accepted", "wish_reply_trace_ready", "exchange_start", "quorum", "local_certified"):
        return None
    relative, error = align(int(fields["unix_us"]) * 1000, sample, origin)
    if name=="wish_reply_trace_ready":
        return dict(node=source,event=name,atMs=relative,clockAlignmentEstimateMs=error)
    result = dict(node=source, event=name, height=int(fields["height"]), view=int(fields["view"]),
                  atMs=relative, clockAlignmentEstimateMs=error)
    if "hash" in fields and phase != "promise":
        result["hash"] = fields["hash"]
    if phase:
        result["phase"] = phase
    if "elapsed_us" in fields:
        result["onNodeElapsedMs"] = round(int(fields["elapsed_us"])/1000, 2)
    if "voters" in fields:
        result["verifiedVoters"] = int(fields["voters"])
    if "peer" in fields:
        peer = ids.get(fields["peer"])
        result.update(fromNode=peer, crossesSplit=None if peer is None else sides[peer] != sides[source])
    return result


# Only return the structured event fields for the first missing height, and never copy full peer logs into a receipt.
READ = """
import json, sys
wanted = 'height=' + sys.argv[1]
out = []
with open('/silt/node.log', encoding='utf8', errors='replace') as f:
    for line in f:
        if 'event=' not in line or 'unix_us=' not in line: continue
        tokens = line[line.index('event='):].split()
        if 'event=wish_reply_trace_ready' in tokens:
            out.append({'event':'wish_reply_trace_ready','unix_us':next(t[8:] for t in tokens if t.startswith('unix_us='))})
        elif wanted in tokens:
            values = dict(t.split('=',1) for t in tokens if '=' in t)
            if values['event'] in {'view_observed','peer_accepted','wish_reply_accepted','exchange_start','quorum','local_certified'}:
                out.append(values)
print(json.dumps(out))
"""


def measured(receipt, nodes, calibration, parallel):
    origin = receipt["heal"]["linksChangedMonotonicNs"]
    height = receipt["firstRestoredHeight"]
    ids = {n.id: n.index for n in nodes}
    sides = {n.index: n.side for n in nodes}
    end_samples = calibrate(nodes, parallel)
    logs = parallel(nodes, lambda n: json.loads(n.inside("python3", "-c", READ, str(height))))
    events, alignment = [], {}
    for n, fields in zip(nodes, logs):
        samples = [calibration[str(n.index)], end_samples[str(n.index)]]
        alignment[n.index] = dict(before=samples[0], after=samples[1])
        for raw in fields:
            e = event(n.index, raw, ids, sides, samples, origin)
            if e is not None: events.append(e)
    return analyze(receipt, sorted(events, key=lambda e:e["atMs"]), alignment)


def analyze(receipt, events, alignment):
    markers = host_markers(receipt) | workload_markers(receipt)
    height = receipt["firstRestoredHeight"]
    observed = markers["firstFinalizedBlock"]
    canonical = next((b["block"] for b in receipt.get("blockAudit",{}).get("blocks",[]) if b["height"] == height),
                     receipt.get("firstRestoredHash"))
    def earliest(rows):
        return min(rows, key=lambda e:e["atMs"], default=None)
    def val(rows):
        first = earliest(rows)
        return first["atMs"] if first is not None else None
    cert = earliest(e for e in events if e["event"]=="local_certified" and e.get("hash")==canonical)
    cross = [e for e in events if e["event"] in ("peer_accepted","wish_reply_accepted") and e["crossesSplit"]
             and e["node"] in range(4) and e.get("fromNode") in range(4) and
             e["atMs"]>e["clockAlignmentEstimateMs"] and (observed is None or e["atMs"]<=observed)]
    peers = [e for e in cross if e["event"]=="peer_accepted"]
    replies = [e for e in cross if e["event"]=="wish_reply_accepted"]
    ready = {e["node"] for e in events if e["event"]=="wish_reply_trace_ready"}
    have_reply_tracing = ready.issuperset(range(4))
    contact = earliest(peers)
    markers.update(firstCrossHalfRequestAccepted=val(peers),
                   firstCrossHalfWishRequestAccepted=val(e for e in peers if e["phase"]=="wish"),
                   firstCrossHalfWishReplyAccepted=val(replies),
                   firstCrossHalfRequestOrReplyAccepted=val(cross) if have_reply_tracing else None,
                   firstCrossHalfWishRequestOrReplyAccepted=val(e for e in cross if e["phase"]=="wish") if have_reply_tracing else None)
    winning = [] if cert is None else [e for e in events if e["node"]==cert["node"] and e.get("view")==cert["view"]
                                      and (e.get("hash") is None or e["hash"]==canonical) and e["atMs"]<=cert["atMs"]]
    # A height/view may retry the same proposal. Associate phase observations to the latest
    # successful attempt using the coordinator's monotonic elapsed time to its certificate.
    if cert is not None:
        start = cert["atMs"] - cert["onNodeElapsedMs"]
        winning = [e for e in winning if e["atMs"] >= start - 1]
    else:
        start = None
    markers["winningCoordinatorRoundStarted"] = round(start,1) if start is not None else None
    markers["winningViewFirstObserved"] = val(e for e in events if cert and e["event"]=="view_observed" and e.get("view")==cert["view"])
    for label, kind, phase in (
            ("winningPromiseQuorum","quorum","promise"), ("winningProposalReady","exchange_start","prepare"),
            ("winningPrepareQuorum","quorum","prepare"), ("winningCommitQuorum","quorum","commit")):
        markers[label] = val(e for e in winning if e["event"]==kind and e.get("phase")==phase)
    markers["winningLocalCertificateVerified"] = cert["atMs"] if cert else None
    checkpoints = ["crossHalfTrafficRestored","winningCoordinatorRoundStarted","winningProposalReady","winningPrepareQuorum",
                   "winningCommitQuorum","winningLocalCertificateVerified","firstFinalizedBlock"]
    segments = []
    for left,right in zip(checkpoints,checkpoints[1:]):
        a,b = markers[left],markers[right]
        segments.append(dict(start=left,end=right,elapsedMs=None if a is None or b is None else round(b-a,1)))
    return dict(reference=f"Milliseconds from {restore_reference(receipt)}; setup and isolation excluded.",
                height=height, hash=canonical, markersMs=markers, firstCrossHalfRequest=contact,
                winningCertificate=cert, chronologicalSegments=segments,
                clockMethod="Per-node guest wall clock bracketed by host monotonic RPC times before and after the workload. "
                            "Estimates use the envelope of both offset samples, assuming no unobserved clock jump. "
                            "Observer timing uses the host monotonic clock with 120 ms polling.",
                interpretation="Peer times record successful handling of inbound validator-to-validator requests. The separate request-or-reply marker requires startup evidence of authenticated Wish reply tracing at all four voters. TCP probes establish reachability. Neither timestamps the first frame on the wire. "
                               "Missing markers are null. View observation can precede reattachment and overlapping intervals must not be summed.",
                coverage=dict(nodesWithEvents=sorted({e["node"] for e in events}),
                              crossHalfEvidence=contact is not None, wishReplyTraceReadyAtValidators=sorted(ready),
                              canonicalPhaseEvidence=all(markers[k] is not None for k in checkpoints[1:-1])),
                clockSamples=alignment, events=events)


def historical(receipt, logs):
    reference = datetime.fromisoformat(receipt["heal"]["linksChangedUtc"])
    first = receipt["firstRestoredHeight"]
    queue = []
    for p in sorted(logs.glob("node-*.log")):
        for line in p.read_text(errors="replace").splitlines():
            match = re.search(r"Queued certified height=(\d+) view=(\d+) peers=\d+ elapsed_ms=(\d+)",line)
            if not match or int(match[1]) != first: continue
            stamp = datetime.strptime(line[:23], "%Y-%m-%d %H:%M:%S.%f").replace(tzinfo=timezone.utc)
            at = round((stamp-reference).total_seconds()*1000, 1)
            queue.append(dict(node=p.stem, height=first, view=int(match[2]), queuedMs=at, roundMs=int(match[3]),
                              roundStartMs=round(at-int(match[3]),1)))
    markers = host_markers(receipt) | workload_markers(receipt)
    return dict(height=first, reference=f"Milliseconds from {restore_reference(receipt)}.",
                markersMs=markers, archivalCertifiedQueue=queue, firstAcceptedCrossHalfBallotMs=None, prepareQuorumMs=None,
                commitQuorumMs=None, clockMethod="Archived Docker logs use UTC; host–guest offsets were not sampled. "
                "Only the coordinator's round duration, observer latency and bridge/probe intervals used local monotonic clocks.")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--receipt", type=Path,required=True)
    p.add_argument("--old-logs", type=Path, help="archived node-N.log files collected without structured event tracing")
    args = p.parse_args()
    data = json.loads(args.receipt.read_text())
    print(json.dumps(historical(data,args.old_logs) if args.old_logs else data["recoveryTimeline"], indent=2))
