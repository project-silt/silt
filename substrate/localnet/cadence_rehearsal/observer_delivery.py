"""Measure checkpoint publication at the elected producer, observer and polling RPC client."""

from collections import defaultdict
import json

from recovery_timeline import align, ms


READ_EVENTS = """
import json,sys
first,last=map(int,sys.argv[1:])
events=[]
wanted={'local_certified','publication_sent','observer_packet','observer_verified',
        'observer_pull_handled','observer_pull_requested','observer_import_requested','database_advanced','observer_cached'}
with open('/silt/node.log', encoding='utf8', errors='replace') as f:
    for line in f:
        if 'event=' not in line or 'unix_us=' not in line: continue
        fields=dict(pair.split('=',1) for pair in line[line.index('event='):].split() if '=' in pair)
        if fields.get('event') in wanted and first<=int(fields['height'])<=last:
            events.append(fields)
print(json.dumps(events))
"""


def measure_delivery(receipt, nodes, polls, parallel):
    blocks = receipt["blockAudit"]["blocks"]
    snapshots = parallel(
        nodes,
        lambda n: json.loads(
            n.inside("python3", "-c", READ_EVENTS, str(blocks[0]["height"]), str(blocks[-1]["height"]))
        ),
    )
    origin = receipt["heal"]["linksChangedMonotonicNs"]
    samples = receipt["recoveryTimeline"]["clockSamples"]
    ids = {n.id: n.index for n in nodes}
    events = defaultdict(list)
    for n, raw in zip(nodes, snapshots):
        calibration = samples[n.index]
        for r in raw:
            at, error = align(int(r["unix_us"]) * 1000, [calibration["before"], calibration["after"]], origin)
            entry = dict(event=r["event"], node=n.index, atMs=at, alignmentMs=error)
            for src, dst in [
                ("mono_us", "monoUs"),
                ("bytes", "bytes"),
                ("view", "view"),
                ("request_mono_us", "requestMonoUs"),
            ]:
                if src in r:
                    entry[dst] = int(r[src])
            if "path" in r:
                entry["path"] = r["path"]
            if "peer" in r:
                entry["peer"] = ids.get(r["peer"])
            events[int(r["height"]), r["hash"]].append(entry)
    heights = []
    for b in blocks:
        height, block = b["height"], b["block"]
        poll = polls.get(height)
        if poll is None:
            host = {}
        else:
            host = {
                k: dict(event=k, node="rpc client", atMs=ms(v - origin), alignmentMs=0, monoUs=v // 1000)
                for k, v in poll.items()
                if k != "reportedHeight"
            }
        heights.append(summarize(height, block, events[height, block], host, poll and poll["reportedHeight"]))
    return dict(
        firstRecoveredHeight=receipt["firstRestoredHeight"],
        heights=heights,
        reference=receipt["recoveryTimeline"]["reference"],
        measurement="Each row uses the audited canonical block hash. The local certificate marker follows independent verification at the proposer. "
        "Publication send is the app enqueue boundary. Receive follows message decode and includes TCP delivery, remote queueing and decode. "
        "Database advance follows the observer’s successful finality transaction. The RPC client polls the finalized head every 120 ms after completing the previous scan. "
        "The wallet metric is sampled after reading the finalized header; scan records when the client finished checking this block’s transactions. "
        "No browser extension runs in this rehearsal. Durations on one node use its monotonic clock. Cross-node durations use calibrated clocks with error bounds.",
    )


def segment(left, right):
    if left is None or right is None:
        return None, None
    if left["node"] == right["node"] and "monoUs" in left and "monoUs" in right:
        return round((right["monoUs"] - left["monoUs"]) / 1000, 3), 0
    return round(right["atMs"] - left["atMs"], 1), round(left["alignmentMs"] + right["alignmentMs"], 2)


def summarize(height, block, raw, host, reported):
    events = sorted(raw, key=lambda r: r["atMs"])

    def first(kind, node=None):
        return next((r for r in events if r["event"] == kind and (node is None or r["node"] == node)), None)

    cert = first("local_certified")
    db = first("database_advanced", 4)
    observer = [
        e for e in events if e["node"] == 4 and (db is None or e.get("monoUs", 0) <= db.get("monoUs", 0))
    ]
    verified = next((e for e in observer if e["event"] == "observer_verified"), None)
    imported = next(
        (
            e
            for e in observer
            if e["event"] == "observer_import_requested"
            and verified
            and e.get("peer") == verified.get("peer")
            and e["atMs"] >= verified["atMs"]
        ),
        None,
    )
    # The first verified import can race another source. A verified event carries
    # the source peer. If multiple delivery paths from that peer could explain
    # this import, preserve the ambiguity rather than picking the fastest one.
    candidates = (
        []
        if verified is None
        else [
            e
            for e in observer
            if e["event"] == "observer_packet"
            and e.get("peer") == verified.get("peer")
            and e["monoUs"] <= verified["monoUs"]
        ]
    )
    # Newer traces also identify the origin at the successful verification.
    if verified and verified.get("path") in ("full", "stored", "cached_commit", "pull", "cached_pull"):
        candidates = [e for e in candidates if e.get("path") == verified["path"]]
    paths = {e["path"] for e in candidates}
    packet = candidates[0] if len(candidates) == 1 else None
    path = next(iter(paths)) if len(paths) == 1 else None
    # Several application imports may enter the SDK queue before finality.
    # We can report the first verified request, but cannot attribute the DB
    # transition to a unique peer in that case.
    imports_before_db = [e for e in observer if e["event"] == "observer_import_requested"]
    if len(imports_before_db) != 1 or db is None:
        path = None
        packet = None
    sent = None
    is_pull = path in ("pull", "cached_pull")
    if packet and not is_pull and cert and cert["node"] == packet.get("peer"):
        choices = [
            e
            for e in events
            if e["event"] == "publication_sent"
            and e["node"] == cert["node"]
            and e.get("peer") == 4
            and (e["path"] == path or (path == "full" and e["path"] == "full_fallback"))
        ]
        if len(choices) == 1:
            sent = choices[0]
    handled = None
    if packet and is_pull:
        handled = next(
            (
                e
                for e in observer
                if e["event"] == "observer_pull_handled"
                and e.get("peer") == packet["peer"]
                and e["path"] == path
                and packet["monoUs"] <= e["monoUs"] <= verified["monoUs"]
            ),
            None,
        )
    verification_start = handled if is_pull else packet
    requests = (
        []
        if not (packet and is_pull)
        else [
            e
            for e in observer
            if e["event"] == "observer_pull_requested"
            and e.get("peer") == packet["peer"]
            and e["monoUs"] == packet.get("requestMonoUs")
        ]
    )
    request = requests[0] if len(requests) == 1 else None
    cached = first("observer_cached", 4)
    request_before_cache = (request["monoUs"] < cached["monoUs"]) if request and cached else None
    segments = {
        "certificateToDispatch": (cert, sent),
        "dispatchToObserver": (sent, packet),
        "pullRequestToReply": (request, packet),
        "observerPullWait": (packet, handled),
        "observerVerify": (verification_start, verified),
        "verifiedToDatabase": (verified, db),
        "importRequestedToDatabase": (imported, db),
        "databaseToHeadRpc": (db, host.get("hash")),
        "headRpcToHeader": (host.get("hash"), host.get("header")),
        "databaseToWallet": (db, host.get("header")),
        "walletToTradeScan": (host.get("header"), host.get("scan")),
        "certificateToWallet": (cert, host.get("header")),
    }
    durations, errors = {}, {}
    for k, (a, b) in segments.items():
        durations[k], errors[k] = segment(a, b)
    return dict(
        height=height,
        hash=block,
        producer=cert and cert["node"],
        publicationPath=path,
        originalPullRequestPath=request and request.get("path"),
        winningPullStartedBeforeCache=request_before_cache,
        importsRequestedBeforeDatabase=len(imports_before_db),
        encodedBytes=packet and packet.get("bytes"),
        phasesMs=durations,
        alignmentUncertaintyMs=errors,
        rpcReportedHeight=reported,
        rpc=host,
        events=[
            e
            for e in events
            if e["node"] == 4
            or e["event"] == "local_certified"
            or (e["event"] == "publication_sent" and e.get("peer") == 4)
        ],
    )
