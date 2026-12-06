"""Check the retained private replay and emit a public receipt without wallet or validator secrets."""

import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3

from concurrent_grades import SCHEDULE
from grade_recovery import verify_recovered_history


def read(path):
    return json.loads(path.read_bytes())


def advances(state, participation=None):
    checkpoints = {}
    with (state / "signer-events.jsonl").open() as stream:
        for line in stream:
            row = json.loads(line)
            message = row["message"]
            if participation is not None:
                if message["event"] == "ready":
                    participation["boots"] += 1
                if message.get("phase") == "externalize":
                    participation["votes"].add(message["height"])
            if message["event"] in ("ready", "observed", "advanced"):
                checkpoints[message["height"]] = (row["timeNs"], "0x" + message["head"])
    return checkpoints


def verify(directory, image):
    directory = directory.resolve()
    schedule = read(directory / "schedule.json")
    work = directory / "grading-work"
    report = read(directory / "grading-report/commands.json")
    incident = read(Path(__file__).resolve().parents[1] / "parity_catalog/silt42-grade-stall.json")
    for field in ("runtime", "quorum", "wasmSha256", "cliSha256"):
        if report[field] != incident[field]:
            raise ValueError(f"grading replay differs from the original incident on {field}")
    rows = report["commands"]
    labels = ("commit-first", "commit-after-failure", "reveal-first", "reveal-corrected")
    first, second, revealed, corrected = (rows[key] for key in labels)
    bad = rows["reveal-bad-second"]
    pending = second["state"]
    if (len(pending) != 2 or first["state"] != pending[:1] or
            revealed["state"]["queue"] != pending[1:] or corrected["state"] != [] or
            bad["before"] != pending[1:] or bad["after"] != bad["before"] or
            bad["feeGrains"] or bad["nonceDelta"] or
            len({rows[k]["txId"] for k in labels}) != 4):
        raise ValueError("grade commitments, reveals or rejection disagree")
    mesh = work / "operator-mesh"
    timeline = advances(mesh / "state-v0")
    heights = {400066, 400067, *(rows[k]["height"] for k in labels),
               max(r["height"] for r in rows.values() if "height" in r)}
    confirmations = {h: timeline[h][1] for h in sorted(heights)}
    queues = read(directory / "grading-report/pinned-checkpoint-queues.json")
    if queues["genesis"] != report["genesis"] or queues["rpcCertificateSha256"] != report["certificateSha256"]:
        raise ValueError("historical queue read used another chain or wallet RPC pin")
    blocks = queues["blocks"]
    if [b["height"] for b in blocks] != [400066, 400067] or blocks[1]["parent"] != blocks[0]["hash"]:
        raise ValueError("invalid incident checkpoint or child")
    for b in blocks:
        expected = [bytes(c["hash"]).hex() for c, reveal in zip(pending, (revealed, corrected))
                    if c["height"] <= b["height"] < reveal["height"]]
        if b["pending"] != expected or b["hash"] != confirmations[b["height"]]:
            raise ValueError("historical grade queue disagrees with receipts on the certified branch")
    signers = {}
    for i in range(4):
        name = f"v{i}"
        state = mesh / ("state-" + name)
        archive = state / "blocks.sqlite"
        participation = {"boots": 0, "votes": set()}
        events = advances(state, participation)
        health = [json.loads(line) for line in (state / "health.jsonl").read_bytes().splitlines()]
        sdk = work / ("verify-" + name) / "node/chains/silt-sdk-testnet/paritydb/full"
        if (not any(sdk.iterdir()) or not (mesh / ("witness-" + name)).is_dir() or
                any(sample["signerExit"] is not None for sample in health)):
            raise ValueError("missing validator evidence or signer exited")
        with closing(sqlite3.connect(archive.as_uri() + "?mode=ro", uri=True)) as db:
            for height, block in confirmations.items():
                actual = db.execute("SELECT hash FROM final WHERE height=?", (height,)).fetchone()
                if actual != (block[2:],) or events[height][1] != block:
                    raise ValueError(f"{name} disagrees at {height}")
        end = corrected["height"]
        beginning = first["height"]
        window = [s for s in health if events[beginning][0] <= s["timeNs"] <= events[end][0]]
        if participation["boots"] != 1 or not window:
            raise ValueError(f"{name} lacks continuous online evidence during grading")
        gaps = [(events[h][0] - events[h-1][0], h) for h in range(first["height"], end + 1)]
        longest, height = max(gaps)
        signers[name] = dict(lastJournalHeight=max(events), signerBoots=participation["boots"],
                             externallyVotedAt400066=400066 in participation["votes"],
                             secondsToAdvancePast400066=round((events[400067][0] - events[400066][0]) / 1e9, 2),
                             slotsWithExternalizeVoteWhileGrading=len(participation["votes"] & set(range(beginning, end+1))),
                             healthSamplesDuringGrading=len(window), healthSamples=len(health),
                             longestGapWhileGradingSeconds=round(longest / 1e9, 2),
                             gapEndedAtHeight=height)
    for key in labels:
        if rows[key]["hash"] != confirmations[rows[key]["height"]]:
            raise ValueError(f"{key} was included on another branch")
    fixtures = {}
    for offset, name, flags in SCHEDULE:
        job = schedule[name]
        fixture = directory / (name + "-work")
        final = directory / (name + "-report/unattended.json")
        summary = read(final) if final.exists() else {}
        logs = list((fixture / "logs").glob("*.log"))
        mesh_logs = list((fixture / "operator-mesh/logs").glob("*.log"))
        if name == "grading" and (job["exit"] or summary.get("verifiedBySdkNodes") != 4):
            raise ValueError("grading suite did not complete on all four SDKs")
        if job["exit"] == 0:
            if len(logs) != 4 or len(mesh_logs) != 20:
                raise ValueError(f"{name} did not retain all SDK, signer, witness and gateway logs")
            for path in logs + mesh_logs:
                with path.open() as stream:
                    metadata = json.loads(stream.readline())
                if metadata["OOMKilled"] or metadata["Dead"]:
                    raise ValueError(f"unexpected shutdown in {path.name}")
        moment = advances(fixture / "operator-mesh/state-v0")
        start, end = (timeline[r["height"]][0] for r in (first, corrected))
        during = [h for h,(t,_) in moment.items() if h > 400000 and start <= t <= end]
        fixtures[name] = dict(flags=flags, plannedOffsetSeconds=offset,
                              actualOffsetSeconds=round((job["startNs"]-schedule["grading"]["startNs"]) / 1e9, 3),
                              exit=job["exit"],
                              certifiedBlocksDuringGrading=len(during), sdkNodes=summary.get("verifiedBySdkNodes"),
                              sdkLogs=len(logs), meshLogs=len(mesh_logs))
    graded = read(directory / "grading-report/unattended.json")
    return dict(scope="Five private Silt fixtures on one physical host, using fresh private genesis blocks. "
                      "The independent stock Bittensor jobs were excluded to keep the workload PQ.",
                runtime=report["runtime"], genesis=report["genesis"], quorum=report["quorum"],
                wasmSha256=report["wasmSha256"], signerSha256=graded["signerSha256"],
                sdkNodeSha256=graded["sdkNodeSha256"], cliSha256=report["cliSha256"],
                rpcCertificateSha256=report["certificateSha256"], transport=graded["transport"],
                directListenerChecks=graded["directListenerChecks"], fixtures=fixtures, validators=signers,
                incidentCheckpointQueues=blocks,
                gradeTransactions={k:{field:rows[k][field] for field in ("height","hash","txId","feeGrains")}
                                   for k in labels}, pendingCommitments=[bytes(c["hash"]).hex() for c in pending],
                queueLengths=[len(first["state"]),len(pending),len(revealed["state"]["queue"]),len(corrected["state"])],
                badReveal={k:bad[k] for k in ("reason","nonceDelta","feeGrains")},
                verifiedBySdkNodes=graded["verifiedBySdkNodes"],
                offlineWalletChecks=verify_recovered_history(work, confirmations, image))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--proof-image", default="silt-localnet:private-scp-v42")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    result = verify(args.directory, args.proof_image)
    args.output.write_text(json.dumps(result, indent=2) + "\n")
