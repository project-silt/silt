"""Compare observer delivery on matched, continuously impaired local networks."""
import argparse
from collections import Counter
import json
from math import ceil
from pathlib import Path
import re
import statistics

from observer_delivery import summarize
from recovery_comparison import ledger, network, require, sha


def distribution(rows):
    values = sorted(x for x in rows if x is not None)
    result = {"measured": len(values), "missing": len(rows) - len(values)}
    if values:
        result.update(median=round(statistics.median(values), 3),
                      p95=values[ceil(0.95*len(values)) - 1], maximum=max(values))
    return result


def by_height(row, block):
    require((row["height"], row["hash"]) == (block["height"], block["block"]),
            "timing row does not identify the audited finalized block")
    markers = row["events"]
    rpc = row["rpc"]
    rebuilt = summarize(row["height"], row["hash"], markers, rpc, row["rpcReportedHeight"])
    keys = ("producer", "publicationPath", "originalPullRequestPath", "winningPullStartedBeforeCache",
            "importsRequestedBeforeDatabase", "encodedBytes", "events")
    for key in keys:
        if key in row:
            require(rebuilt[key] == row[key], f"observer {key} disagrees with raw events")
    # The schema can grow; each field present in an older receipt still has to match.
    for key in ("phasesMs", "alignmentUncertaintyMs"):
        comparable = rebuilt[key].copy()
        # The first collector combined pull waiting and verification. Reconstruct
        # its original interval before comparing historical rows to raw events.
        if rebuilt["publicationPath"] == "pull" and "observerPullWait" not in row["phasesMs"]:
            a, b = (comparable.get(k) for k in ("observerPullWait", "observerVerify"))
            if a is not None and b is not None:
                comparable["observerVerify"] = round(a + b, 3)
        require(all(comparable.get(name) == value for name, value in row[key].items()),
                f"observer {key} disagrees with raw events")
    path = rebuilt["publicationPath"] or "unknown"
    local = [e for e in markers if e["event"] == "local_certified"]
    phases, uncertainty = rebuilt["phasesMs"], rebuilt["alignmentUncertaintyMs"]
    duration = phases["certificateToWallet"]
    if duration is not None:
        require(local and "header" in rpc, "missing clock evidence for observer duration")
        start = min(local, key=lambda e: e["atMs"])
        require(abs(rpc["header"]["atMs"] - start["atMs"] - duration) < 0.21,
                "certificate-to-wallet duration differs from its original clock readings")
        require(uncertainty["certificateToWallet"] >= 0 and row["rpcReportedHeight"] >= block["height"],
                "inconsistent observer head observation")
    receive = Counter()
    for event in markers:
        if event["node"] == 4 and event["event"] == "observer_packet":
            receive[event["path"]] += 1
    return {
        "height": row["height"],
        "finalizedBlock": row["hash"],
        "signedBuys": len(block["signedTransactions"]),
        "headHeightAtObservation": row["rpcReportedHeight"],
        "deliveryPath": path,
        "originalPullRequestPath": rebuilt["originalPullRequestPath"],
        "winningPullStartedBeforeCache": rebuilt["winningPullStartedBeforeCache"],
        "importsRequestedBeforeDatabase": rebuilt["importsRequestedBeforeDatabase"],
        "receivedPacketTypes": dict(sorted(receive.items())),
        "publicationBytes": rebuilt["encodedBytes"],
        "certificateToWalletMs": duration,
        "alignmentUncertaintyMs": uncertainty["certificateToWallet"],
    }


def run(path):
    raw = path.read_bytes()
    receipt = json.loads(raw)
    accounting = ledger(receipt)
    conditions = network(receipt)
    require(conditions["partitionMode"] == "ingress-filter" and conditions["isolatedAtHeight"] == 46,
            "comparison requires the stable 2% ingress-filter split at height 46")
    queue_drops = {}
    for node, final in receipt["countersBeforeClear"].items():
        initial = {q["device"]: q for q in receipt["heal"]["queuesAfterRelease"][node]}
        for queue in final:
            device = queue["device"]
            queue_drops[f"validator-{node}/{device}"] = queue["drops"] - initial[device]["drops"]
    require(len(queue_drops) == 8 and min(queue_drops.values()) > 0 and
            sum(queue_drops.values()) == conditions["additionalDrops"],
            "expected actual packet drops on every impaired queue after reconnecting")
    conditions["additionalDropsPerQueue"] = queue_drops
    clients = {}
    for trade in receipt["trades"]:
        clients.setdefault(trade["phase"], Counter())[trade["side"]] += 1
    for phase in ("isolated", "reconnected with impairment", "continuing trades after recovery"):
        require(set(clients.get(phase, {})) == {"left", "right"},
                f"trades from both sides are required during {phase}")
    accounting["ordersByPhaseAndSide"] = {phase: dict(sorted(counts.items())) for phase, counts in clients.items()}
    profile = receipt["tcpRetryProfile"]
    require(profile["verifiedNodes"] == 5 and profile["maxRetransmitMs"] == 1000 and profile["retries2"] == 255,
            "TCP settings differ between trials")
    heights = receipt["observerDelivery"]["heights"]
    blocks = receipt["blockAudit"]["blocks"]
    require(len(blocks) == len(heights), "missing audited height from observer trace")
    require(receipt["observerDelivery"]["firstRecoveredHeight"] == receipt["firstRestoredHeight"] == 47,
            "unexpected recovery height")
    audited_rows = [by_height(timing, block) for timing, block in zip(heights, blocks)]
    rows = [row for row in audited_rows if row["height"] >= 47]
    first_raw = next(r for r in heights if r["height"] == 47)
    first = summarize(47, first_raw["hash"], first_raw["events"], first_raw["rpc"], first_raw["rpcReportedHeight"])
    clock = receipt["recoveryTimeline"]["markersMs"]
    require(abs(clock["firstFinalizedBlock"] - first["rpc"]["header"]["atMs"]) < 0.2,
            "first wallet observation differs from partition timing")
    certified = next(e for e in first["events"] if e["event"] == "local_certified")
    require(abs(clock["winningLocalCertificateVerified"] - certified["atMs"]) < 0.2,
            "first recovered proposer certificate differs from partition timing")
    require(len({r["finalizedBlock"] for r in rows}) == len(rows), "duplicate recovered block")
    path_counts = Counter(r["deliveryPath"] for r in rows)
    return {
        "source": path.name, "receiptSha256": sha(raw),
        "nodeBinarySha256": receipt["binaries"]["hostSha256"], "runtimeWasmSha256": receipt["binaries"]["wasmSha256"],
        "ledger": accounting, "network": conditions,
        "firstRecovered": {**rows[0], "completionAfterReconnectionMs": receipt["firstFinalityAfterFilterReleaseRangeMs"],
                           "proposerAfterFilterRemovalMs": clock["winningLocalCertificateVerified"],
                           "phasesMs": first["phasesMs"], "phaseUncertaintyMs": first["alignmentUncertaintyMs"],
                           "eventsFromFilterRemoval": [
                               {k: e[k] for k in ("event", "node", "peer", "path", "bytes", "atMs", "alignmentMs", "monoUs", "requestMonoUs") if k in e}
                               for e in first["events"]]},
        "subsequentCertificateToWalletMs": distribution([r["certificateToWalletMs"] for r in rows[1:]]),
        "recoveredPathCounts": dict(sorted(path_counts.items())),
        "postReconnectionHeights": rows,
    }


def excluded_setup(path):
    raw = path.read_bytes()
    r = json.loads(raw)
    heights = [n.get("height") for n in r.get("nodesAtFailure", [])]
    require(not r.get("auditPassed", True) and r.get("status") == "incomplete" and
            "heal" not in r and r.get("requestedSplitHeight") == 46 and
            len(heights) == 5 and heights != [46]*5,
            "only attempts that missed the required pre-recovery split are excludable")
    return {"source": path.name, "receiptSha256": sha(raw), "reportedHeights": heights,
            "reason": "The network did not isolate at the required shared finalized height 46."}


def comparison(controls, candidates, exclusions=()):
    groups = {"control": [run(p) for p in controls], "candidate": [run(p) for p in candidates]}
    all_runs = groups["control"] + groups["candidate"]
    require(all(re.fullmatch("[0-9a-f]{64}", run[key]) for run in all_runs
                for key in ("runtimeWasmSha256", "nodeBinarySha256")),
            "a binary commitment is missing")
    require(all(groups.values()) and len({r["receiptSha256"] for r in all_runs}) == len(all_runs),
            "distinct completed runs required")
    require(len({r["runtimeWasmSha256"] for r in all_runs}) == 1 and
            all(len({r["nodeBinarySha256"] for r in runs}) == 1 for runs in groups.values()) and
            groups["control"][0]["nodeBinarySha256"] != groups["candidate"][0]["nodeBinarySha256"],
            "expected one distinct node build per group on the same runtime")
    pooled = {}
    for group, runs in groups.items():
        later = [row for trial in runs for row in trial["postReconnectionHeights"][1:]]
        paths = Counter(row["deliveryPath"] for row in later)
        pooled[group] = {
            "block47CertificateToWalletMs": [trial["firstRecovered"]["certificateToWalletMs"] for trial in runs],
            "subsequentCertificateToWalletMs": distribution([row["certificateToWalletMs"] for row in later]),
            "subsequentDeliveryPathCounts": dict(sorted(paths.items())),
        }
    return {
        "scope": "Four elected validators, one archive observer and two trading accounts. All times are milliseconds. The RPC client records its observation after reading the finalized header. No browser extension was timed.",
        "statistics": "Each run reports block 47 separately. Subsequent distributions include one observation per later audited height. P95 is the nearest-rank quantile. The observed head height records whether the RPC poll first saw this block or a later descendant. Unknown observation paths are included in elapsed-time distributions whenever the two timestamps exist. A named delivery path identifies the unique verified application import observed before the archive database advanced. Background SDK synchronization can race this path. The clock error bounds describe alignment. Network and polling variability are captured by the observed timings.",
        "pooledByBuild": pooled,
        "groups": groups,
        "excludedSetupAttempts": [excluded_setup(p) for p in exclusions],
    }


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--control", nargs="+", type=Path, required=True)
    p.add_argument("--candidate", nargs="+", type=Path, required=True)
    p.add_argument("--excluded-setup", nargs="*", type=Path, default=[])
    dst = p.add_mutually_exclusive_group()
    dst.add_argument("--output", type=Path)
    dst.add_argument("--verify", type=Path)
    opts = p.parse_args()
    result = comparison(opts.control, opts.candidate, opts.excluded_setup)
    if opts.verify:
        require(result == json.loads(opts.verify.read_bytes()), "comparison differs from original receipts")
        print("Observer timing, finalized ledger and continuous loss checks passed.")
    elif opts.output:
        with opts.output.open("x") as handle:
            json.dump(result, handle, indent=2)
            handle.write("\n")
    else:
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
