"""Check full partition rehearsal receipts and export a small, shareable timing comparison."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import statistics

from recovery_sockets import summarize
from recovery_timeline import analyze, historical, workload_markers, host_markers

REWARD = 250_000_000
NODES = {"observer", *(f"validator-{n}" for n in range(4))}


def require(ok, description):
    if not ok:
        raise ValueError(description)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def unique(records, key):
    indexed = {row[key]: row for row in records}
    require(len(indexed) == len(records), f"duplicate {key}")
    return indexed


def ledger(receipt):
    audit, market = receipt["blockAudit"], receipt["marketAudit"]
    blocks = audit["blocks"]
    first, last = receipt["firstHeight"], receipt["lastHeight"]
    require([r["height"] for r in blocks] == list(range(first,last+1)), "missing or reordered block")
    require((audit["firstHeight"],audit["lastHeight"],audit["blockCount"]) == (first,last,len(blocks)),
            "inconsistent audit range")
    trimmed = [{k:v for k,v in r.items() if k != "rewardedParentSigners"} for r in blocks]
    ledger_hash = sha(json.dumps(trimmed,separators=(",",":")).encode())
    require(ledger_hash == audit["finalizedLedgerSha256"] and set(audit["independentNodeDigests"])==NODES and
            set(audit["independentNodeDigests"].values())=={ledger_hash}, "replica ledger digest mismatch")
    marketplace = receipt["marketReplicaReadbacks"]
    require(len(marketplace)==5 and len(set(marketplace))==1 and re.fullmatch("[0-9a-f]{64}", marketplace[0]),
            "replica market digest mismatch")
    trades = unique(receipt["trades"], "hash")
    fills = unique(market["fills"], "extrinsicHash")
    require(set(trades)==set(fills) and len(fills)==market["fillCount"]==audit["uniqueSignedTransactions"],
            "acknowledged buys and executions differ")
    seen, nonces, fees = set(), set(), 0
    parent = receipt["firstParent"]
    previous = None
    terminal = receipt["launch"]["finalMiningHeight"]
    for r in blocks:
        h = r["height"]
        require(r["parent"]==parent and h>terminal and r["subsidyGrains"]==REWARD and
                r["powIssuedGrains"]==terminal*REWARD and r["posIssuedGrains"]==(h-terminal)*REWARD,
                "ancestry, subsidy or cumulative issuance mismatch")
        parent=r["block"]
        fee=0
        for index,tx in enumerate(r["signedTransactions"],1):
            key=tx["wireHash"]
            require(key in fills and key not in seen, "unknown or repeated transaction")
            fill,trade=fills[key],trades[key]
            require(fill["height"]==trade["height"]==h and fill["block"]==trade["block"]==parent and
                    fill["txId"]==trade["txId"]==tx["id"] and fill["nonce"]==trade["nonce"]==tx["nonce"] and
                    index==fill["extrinsicIndex"],"fill identity mismatch")
            signer_nonce=(fill["buyer"],fill["nonce"])
            require(signer_nonce not in nonces, "same account nonce spent twice")
            nonces.add(signer_nonce)
            seen.add(key)
            fee+=fill["feeSiltGrains"]
        credits=r["creditsGrains"]
        require(len(credits)==4 and min(credits.values())>=0 and sum(credits.values())==REWARD+fee
                and r["feeGrains"]==fee and set(a for a in credits if credits[a])==set(r["rewardedParentSigners"]),
                "per-block reward or fee mismatch")
        if previous:
            require(previous["validatorNonces"]==r["validatorNonces"] and all(
                r["validatorFreeGrains"][a]-previous["validatorFreeGrains"][a]==v for a,v in credits.items()),
                "spendable validator balance mismatch")
        fees+=fee
        previous=r
    require(seen==set(trades) and len(nonces)==len(trades) and fees==audit["feeGrains"]==market["paidFeesGrains"],
            "fee or trade total mismatch")
    require(audit["subsidyGrains"]==REWARD*len(blocks) and audit["signerCreditGrains"]==fees+audit["subsidyGrains"],
            "signer credit total mismatch")
    counts=Counter(f["buyer"] for f in fills.values())
    require(len(counts)==2 and counts==market["countsByBuyer"],"two funded buyers required")
    old,new=market["before"],market["after"]
    alpha=sum(f["alphaGrains"] for f in fills.values())
    cost=sum(f["costSiltGrains"] for f in fills.values())
    require(old["alphaEscrow"]-new["alphaEscrow"]==alpha==market["alphaTradedGrains"] and
            old["alphaIssued"]==new["alphaIssued"] and cost==market["siltTradedGrains"],"market escrow mismatch")
    for account, number in counts.items():
        initial,final=old["accounts"][account],new["accounts"][account]
        orders=[f for f in fills.values() if f["buyer"]==account]
        require(final["nonce"]-initial["nonce"]==number and
                final["freeAlpha"]-initial["freeAlpha"]==sum(f["alphaGrains"] for f in orders) and
                initial["freeSilt"]-final["freeSilt"]==sum(f["feeSiltGrains"]+f["costSiltGrains"] for f in orders),
                "buyer balance mismatch")
    require(new["accounts"][market["maker"]]["freeSilt"]-old["accounts"][market["maker"]]["freeSilt"]==cost,
            "maker sale proceeds mismatch")
    restored=receipt["firstRestoredHeight"]
    isolated=[t for t in trades.values() if t["phase"]=="isolated"]
    require({t["side"] for t in isolated}=={"left","right"} and all(t["height"]>=restored for t in isolated),
            "order from isolated half settled early or bilateral stream absent")
    replays=receipt["duplicateResubmissions"]
    replay_ids={e["hash"] for e in replays}
    require(len(replays)==len(replay_ids)==2 and replay_ids <= {t["hash"] for t in isolated} and
            {trades[h]["side"] for h in replay_ids}=={"left","right"} and
            all("refused" in e["result"] for e in replays) and last>=receipt["replayCheckHeight"]+3,
            "replay checks or follow-up blocks missing")
    return dict(firstHeight=first,lastHeight=last,blocks=len(blocks),successfulBuys=len(trades),
                splitBuys=len(isolated),splitBuyWalletWaitMs=dict(median=statistics.median(t["waitMs"] for t in isolated),
                maximum=max(t["waitMs"] for t in isolated)),rewardGrains=audit["subsidyGrains"],feeGrains=fees,
                signerCreditGrains=audit["signerCreditGrains"],duplicateResubmissionsRejected=2,agreeingNodes=5,
                finalizedLedgerSha256=ledger_hash,marketReplicaSha256=marketplace[0])


def verify_queue_continuity(r):
    verdict=r["queueContinuity"]
    require(verdict["interfaces"]==8 and verdict["stableQdiscConfiguration"] and verdict["nondecreasingPacketsAndDrops"],
            "missing stable impairment proof")
    checkpoints=[r["impairment"]["interfaces"],r["partition"]["queuesBeforeIsolation"],
                 r["partition"]["queuesAfterIsolation"],r["heal"]["queuesBeforeRelease"],
                 r["heal"]["queuesAfterRelease"],r["countersBeforeClear"],r["clear"]["interfacesBeforeClear"]]
    previous=None
    for sample in checkpoints:
        require(set(sample)==set("0123") and all(len(v)==2 for v in sample.values()),"incomplete queue checkpoint")
        by_if={(n,x["device"]):x for n,devices in sample.items() for x in devices}
        require(len(by_if)==8,"queue checkpoint lacks distinct interfaces")
        for q in by_if.values():
            options=q["qdiscOptions"]
            require(q["root"] and q["qdiscHandle"]=="beef:" and q["interfaceIndex"]>0 and
                    abs(options["delay"]["delay"]*1000-70)<0.001 and
                    abs(options["delay"]["jitter"]*1000-25)<0.001 and
                    abs(options["loss-random"]["loss"]*100-2)<0.001,"stable qdisc has wrong loss or delay")
        if previous is not None:
            require(previous.keys()==by_if.keys(),"interface identity changed")
            for key,entry in by_if.items():
                old=previous[key]
                meta=lambda q:{k:v for k,v in q.items() if k not in ("packets","drops")}
                require(meta(old)==meta(entry) and entry["packets"]>=old["packets"] and entry["drops"]>=old["drops"],
                        "queue evidence changed across filter release")
        previous=by_if
    window=r["heal"]["filterRemovalWindow"]
    require(window["notBeforeMonotonicNs"]<=window["notAfterMonotonicNs"] and len(window["perNode"])==5,
            "filter release window unavailable")
    require(window["notAfterMonotonicNs"]==r["heal"]["linksChangedMonotonicNs"] and
            set(n["node"] for n in window["perNode"])==set(range(5)),"invalid host filter release bounds")
    for n in window["perNode"]:
        require(window["notBeforeMonotonicNs"]<=n["notBeforeMonotonicNs"]<=n["notAfterMonotonicNs"]<=window["notAfterMonotonicNs"] and
                n["sources"] and all(not rule["active"] for rule in n["sources"].values()),
                "cross-partition filter still active or returned outside the measured window")
    observation = r["firstFinalityAfterFilterReleaseRangeMs"]
    require(observation["lower"]==r["firstFinalityAfterLinksReturnedMs"] and observation["upper"]>=0
            and observation["upper"]>=observation["lower"],"invalid observer release interval")
    return dict(interfaces=8,observations=len(checkpoints),stableConfiguration=True,nondecreasingCounters=True,
                firstObserverFinalityRelativeToReleaseMs=[observation["lower"],observation["upper"]],
                filterRemovalWindowWidthMs=round((window["notAfterMonotonicNs"]-window["notBeforeMonotonicNs"])/1e6,1))


def network(r):
    require(r["auditPassed"] and r["sustainedImpairment"] and r["submitPairIntervalMs"]==3000 and r["stableIsolationSeconds"]==30,
            "pass requires sustained loss and the comparison workload")
    params=r["impairment"]
    require((params["delayMs"],params["jitterMs"],params["randomPacketLossPercent"])==(70,25,2), "network treatment differs")
    require(r["frozenHeights"]==[r["firstRestoredHeight"]-1]*5 and len(set(r["frozenNodeHashes"]))==1 and
            r["frozenSamples"] and all(s["heads"]==r["frozenNodeHashes"] for s in r["frozenSamples"]), "partition finality changed")
    mode=r.get("partitionMode","bridge-detach")
    require(mode in ("bridge-detach","ingress-filter"),"unrecognized partition mode")
    require(r["impairmentClearingStartedMs"]>=r["auditCompletedMs"],"loss cleared too early")
    if mode=="bridge-detach":
        require(r["firstFinalityAfterLinksReturnedMs"] >= host_markers(r)["lossQueuesVerified"],
                "first post-detach finality preceded restored loss settings")
    groups=[0,0,1,1,1]
    require(r["partition"]["tcpReachable"]==[[a==b for b in groups] for a in groups] and
            r["heal"]["tcpReachable"]==[[True]*5 for _ in groups],"cross-half route check failed")
    require(r["partition"]["linksChangedMonotonicNs"]<r["heal"]["startedMonotonicNs"]<
            r["heal"]["linksChangedMonotonicNs"]<=r["heal"]["queuesRestoredMonotonicNs"]<
            r["clear"]["startedMonotonicNs"],"impairment timing is inconsistent")
    physical_ms=(r["heal"]["linksChangedMonotonicNs"]-r["partition"]["linksChangedMonotonicNs"])/1e6
    require(physical_ms>=r["stableIsolationSeconds"]*1000,"bridge returned before the isolation interval ended")
    before=r["heal"]["queuesAfterRelease"] if mode=="ingress-filter" else r["heal"]["interfacesAfterReattach"]
    after=r["countersBeforeClear"]
    require(set(before)==set(after)==set("0123"),"missing validator network counters")
    packets=drops=0
    for node,initial in before.items():
        require(len(initial)==len(after[node])==2,"missing validator interfaces")
        old=unique(initial,"device")
        final=unique(after[node],"device")
        require(set(old)==set(final),"different network interfaces")
        for dev,queue in old.items():
            d=final[dev]["drops"]-queue["drops"]
            n=final[dev]["packets"]-queue["packets"]
            require(0 <= d and 0 <= n,"retransmission counters reset")
            drops+=d
            packets+=n
    require(drops>0 and packets>0,"no loss measured through audit")
    continuity = None
    if mode=="ingress-filter":
        continuity=verify_queue_continuity(r)
    return dict(partitionMode=mode, continuousQueueEvidence=continuity,
                delayMs=70,jitterMs=25,lossPercent=2,validatorInterfaces=8,additionalDrops=drops,
                additionalPackets=packets,stableIsolationSeconds=30,physicalIsolationMs=round(physical_ms,1),targetProducerSlotMs=3000,
                isolatedAtHeight=r["firstRestoredHeight"]-1)


def build_run(directory,label,receipt_file,trace_dir):
    require(re.fullmatch(r"[a-z][a-z0-9-]{0,63}", label), "use a short public run label")
    for component in (receipt_file,trace_dir):
        require(component not in ("",".","..") and Path(component).name==component and
                re.fullmatch(r"[A-Za-z0-9_.-]+",component),"provide plain source basenames")
    src=directory/receipt_file
    data=src.read_bytes()
    r=json.loads(data)
    sources={receipt_file:sha(data)}
    def remember(path):
        sources[trace_dir+"/"+path.name]=sha(path.read_bytes())
    accounting=ledger(r)
    impairment=network(r)
    traces=directory/trace_dir
    t=r.get("recoveryTimeline")
    notes=None
    if trace_dir!="-": require(traces.is_dir(),"missing source trace directory")
    if t:
        recalculated=analyze(r,t["events"],t["clockSamples"])
        phase=recalculated["markersMs"]
        certified=recalculated["winningCertificate"]
        notes=dict(localCertificateClockEstimateMs=certified["clockAlignmentEstimateMs"] if certified else None,
                   localWinningRoundElapsedMs=certified["onNodeElapsedMs"] if certified else None,
                   wishReplyTracingVoters=len(recalculated["coverage"]["wishReplyTraceReadyAtValidators"]))
    elif trace_dir!="-":
        for path in sorted(traces.glob("node-*.log")): remember(path)
        old=historical(r,traces)
        phase=old["markersMs"]
        notes=dict(uncalibratedCoordinatorQueue=old["archivalCertifiedQueue"])
    else:
        phase=host_markers(r)|workload_markers(r)
    for name in ("firstCrossHalfRequestAccepted","firstCrossHalfWishRequestAccepted","firstCrossHalfWishReplyAccepted",
                 "firstCrossHalfRequestOrReplyAccepted","firstCrossHalfWishRequestOrReplyAccepted","winningViewFirstObserved",
                 "winningCoordinatorRoundStarted","winningPromiseQuorum","winningProposalReady","winningPrepareQuorum",
                 "winningCommitQuorum","winningLocalCertificateVerified"):
        phase.setdefault(name,None)
    phase["localCertificateToObserverMs"] = (
        round(phase["firstFinalizedBlock"]-phase["winningLocalCertificateVerified"],1)
        if phase["winningLocalCertificateVerified"] is not None else None
    )
    sockets=r.get("socketRecovery")
    socket_source="embedded sampler summary"
    if trace_dir!="-" and (traces/"tcp-0.json").exists():
        paths=[traces/f"tcp-{n}.json" for n in range(4)]
        for path in paths: remember(path)
        sockets=summarize(r,{n:json.loads(p.read_text()) for n,p in enumerate(paths)})
        socket_source="reconstructed from four raw socket captures"
    tcp=None
    if sockets and sockets.get("available",True):
        tcp={k:sockets[k] for k in ("baselineEndpointDirections","endpointDirectionsWithRx","endpointDirectionsWithAck",
                                     "firstObservedPayloadReceived","firstObservedAcknowledgment","calibrated")}
        tcp["source"]=socket_source
        received=[row["firstRx"]["intervalMs"] for row in sockets["directions"] if row["firstRx"]]
        tcp["allEightReceivedByIntervalMs"]=[max(lo for lo,hi in received),max(hi for lo,hi in received)] if len(received)==8 else None
        rows=[row["baseline"] for row in sockets["directions"] if row["baseline"]]
        tcp["baselineRtoRangeMs"]=[min(x["rtoMs"] for x in rows),max(x["rtoMs"] for x in rows)] if rows else None
    profile=r.get("tcpRetryProfile",{})
    impairment["configuredTcpRetryCapMs"]=profile.get("maxRetransmitMs")
    require(not profile or profile["verifiedNodes"]==5,"unverified retry setting")
    return dict(label=label, sourcesSha256=sources,nodeBinarySha256=r["binaries"]["hostSha256"],
                runtimeWasmSha256=r["binaries"]["wasmSha256"],network=impairment,
                timingsFromTrafficRestorationMs=phase,coordinator=notes,tcp=tcp,ledger=accounting)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source-dir",type=Path,required=True)
    action=p.add_mutually_exclusive_group(required=True)
    action.add_argument("--run",nargs=3,action="append",metavar=("LABEL","RECEIPT","TRACE_DIRECTORY"),
                   help="names relative to the source directory; use '-' when no external samples are available")
    action.add_argument("--verify",type=Path,help="rebuild a published comparison from its original source files")
    p.add_argument("--output",type=Path,help="new file for the compact comparison; stdout by default")
    args=p.parse_args()
    expected=None
    if args.verify:
        if args.output: p.error("--verify compares the existing report in memory")
        expected=json.loads(args.verify.read_text())
        settings=[]
        for row in expected["runs"]:
            names=row["sourcesSha256"]
            receipts=[name for name in names if "/" not in name]
            directories={name.split("/")[0] for name in names if "/" in name}
            require(len(receipts)==1 and len(directories)<=1,"invalid source fingerprint map")
            settings.append((row["label"],receipts[0],next(iter(directories),"-")))
    else:
        settings=args.run
    runs=[build_run(args.source_dir,*setting) for setting in settings]
    require(len({r["label"] for r in runs})==len(runs) and len({next(iter(r["sourcesSha256"].values())) for r in runs})==len(runs),
            "run labels and source receipts must be unique")
    require(len({r["runtimeWasmSha256"] for r in runs})==1,"runtime differs across comparisons")
    modes=sorted({r["network"]["partitionMode"] for r in runs})
    keys=("successfulBuys","blocks","rewardGrains","feeGrains","duplicateResubmissionsRejected")
    totals={mode:{k:sum(r["ledger"][k] for r in runs if r["network"]["partitionMode"]==mode) for k in keys} for mode in modes}
    report=dict(schema=1,scope="One Docker host, four validator processes and one observer; independent fresh chains.",
                interpretation="A three-second slot is a production opportunity. Observer times include propagation and polling. "
                "Cross-half request markers omit replies. TCP counters include every kind of validator traffic. "
                "A socket interval crossing zero leaves delivery time relative to reattachment uncertain. "
                "Uncalibrated intervals do not include host/guest clock error. Missing measurements are null.",
                runs=runs,auditTotalsByPartitionMode=totals)
    if expected is not None:
        require(report==expected,"source fingerprints or recomputed measurements differ")
        print(f"Verified {len(runs)} receipts and their referenced traces.")
        return
    text=json.dumps(report,indent=2)+"\n"
    if args.output:
        with args.output.open("x") as out: out.write(text)
    else: print(text,end="")


if __name__=="__main__":
    main()
