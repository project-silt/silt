"""Recheck private release evidence and retain independently replayable inputs."""

import argparse
import base64
import gzip
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys

from replay_subnet_wallet import replay


def check(condition, message):
    if not condition:
        raise ValueError(message)


def unpack_header(encoded):
    raw = base64.b64decode(encoded, validate=True)
    # The accelerated rehearsal uses four-byte compact heights and one timed SCP digest.
    check(
        len(raw) == 115 and raw[32] & 3 == 2 and raw[100:107] == b"\x04\x06SSCP\x20",
        "unexpected private SCP header encoding",
    )
    height = int.from_bytes(raw[32:36], "little") >> 2
    return dict(
        parentHash="0x" + raw[:32].hex(),
        number=hex(height),
        stateRoot="0x" + raw[36:68].hex(),
        extrinsicsRoot="0x" + raw[68:100].hex(),
        digest=dict(logs=["0x" + raw[101:].hex()]),
    ), int.from_bytes(raw[107:], "little")


def record(run, history_file, wallet, signer, output, extension=None):
    def read(name):
        return json.loads((run / (name + ".json")).read_bytes())

    def sha(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    boundary, subnet, browser = (
        read(name) for name in ("result", "subnet-payout", "browser-cli")
    )
    mesh, execution = read("multi-validator-mesh"), read("independent-execution")
    history = json.loads(history_file.read_bytes())
    artifacts = history["artifacts"]
    check(
        artifacts["successor.wasm"] == boundary["runtimeWasmSha256"]
        and artifacts["silt-sdk-node"] == boundary["nodeSha256"],
        "builds differ",
    )
    anchor = run / "anchor.json"
    witness = run / "subnet-wallet-proof.json.gz"
    payout = replay(wallet, anchor, witness, stream_history=True)
    check(
        payout["hash"] == subnet["block"]
        and payout["height"] == subnet["firstGradedPayoutHeight"],
        "independent wallet disagrees with subnet",
    )
    batch = [
        dict(header=p["header"], certificate=p["certificate"])
        for p in mesh["previousCheckpoints"]
    ]
    check(
        len(mesh["candidates"]) == len(mesh["certificates"]),
        "incomplete ballot history",
    )
    batch.extend(
        dict(header=c["header"], certificate=proof)
        for c, proof in zip(mesh["candidates"], mesh["certificates"])
    )
    executed = execution["blocks"]
    nodes = len(execution["observers"])
    check(
        nodes == 3 and len(executed) == len(batch),
        "incomplete independent SDK execution",
    )
    stream = bytearray()
    last_slot = 0
    for height, (entry, row) in enumerate(zip(batch, executed), 400001):
        header, slot = unpack_header(entry["header"])
        cert = entry["certificate"]
        expected = "0x" + cert["value"]
        check(
            row["candidate"] == expected
            and row["height"] == height == cert["slot"]
            and row["executedBeforeBallots"] == [expected] * nodes
            and row["finalizedAfterCertificate"] == [expected] * nodes,
            "SDK databases disagree",
        )
        check(slot > last_slot, "clock failed to advance")
        last_slot = slot
        stream.extend(
            json.dumps(
                dict(header=header, certificate=cert), separators=(",", ":")
            ).encode()
            + b"\n"
        )
    tx = browser["transfer"]
    version = browser["runtime"]
    prefix = f"verified-v{version}-"
    tip = 400000 + len(batch)
    check(
        version == boundary["wasmVersion"]
        and browser["cliConsensus"] == "SCP"
        and 400000 < int(tx["height"]) <= tip,
        "browser transfer falls outside the certified history",
    )
    outcome = json.loads(
        subprocess.run(
            [wallet, "verify-scp-history", anchor, str(tip)],
            input=stream,
            check=True,
            capture_output=True,
        ).stdout
    )
    tx_index = int(tx["height"]) - 400001
    check(executed[tx_index]["candidate"] == tx["block"] and outcome["block"] == executed[-1]["candidate"],
          "native wallet disagrees with the browser block or final SDK head")
    counts = {name: h["approvedProposals"] for name, h in mesh["hosts"].items()}
    check(
        all(
            q.get("peer", 0)
            and q.get("local", 0)
            and sum(q.values()) == len(mesh["candidates"])
            for q in counts.values()
        ),
        "missing peer-delivered proposals",
    )
    output.mkdir(parents=True, exist_ok=True)
    files = {}
    public_inputs = [
        (anchor, "anchor.json"),
        (witness, "subnet-witness.json.gz"),
        (run / "browser-cli.json", "browser-wallet.json"),
    ]
    if version >= 41:
        ledger = read("attendance-plan")
        with gzip.open(run / "attendance-plan-proof.json.gz", "rb") as proof:
            witness_bytes = proof.read(16 * 1024 * 1024 + 1)
        height = int(json.loads(witness_bytes)["header"]["number"], 16)
        verified = json.loads(subprocess.run(
            [wallet, "verify-scp-participation", anchor, str(height), boundary["nativeAccount"]["account"]],
            input=witness_bytes, check=True, capture_output=True).stdout)
        check(verified == ledger["walletProof"] and ledger["refunded"] == ledger["cap"],
              "attendance reward or refund disagrees with the independent witness")
        public_inputs += [(run / name, name) for name in ("attendance-plan.json", "attendance-plan-proof.json.gz")]
    stock = None
    if (run / "stocktensor-work.json.gz").is_file():
        sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
        sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "clients"))
        from stocktensor_pq import verify_archive, verify_restart
        with gzip.open(run / "stocktensor-work.json.gz", "rb") as source:
            work = json.load(source)
        digest = verify_archive(work, work["workerImage"])
        verify_restart(work, str(wallet))
        attested = read("stocktensor-grade")
        statement, packet = attested["statement"], attested["packet"]
        grade = subnet["transactions"]["submit work grade"]
        expected = dict(domain="silt/stocktensor/finalized-grade/v1", genesis=boundary["genesis"],
                        netuid=subnet["netuid"], miner=work["scope"]["miner"], validator=work["scope"]["validator"],
                        weights=work["weights"], bundleHash=digest, height=grade["height"],
                        block=grade["hash"], extrinsic=grade["extrinsic"])
        checked = subprocess.run([wallet, "work-verify"], input=json.dumps(packet).encode(), capture_output=True, check=True)
        canonical = json.dumps(expected, sort_keys=True, separators=(",", ":")).encode()
        check(statement == expected and packet["message"]["job_sha256"] == hashlib.sha256(canonical).hexdigest()
              and json.loads(checked.stdout)["account"] == expected["validator"]
              and executed[grade["height"] - 400001]["candidate"] == grade["hash"]
              and grade["height"] < payout["height"], "Stocktensor grade, quorum history or payout disagrees")
        stock = dict(jobs=len(work["jobs"]), grade=grade, bundleSha256=digest, weights=work["weights"],
                     transport=work["transport"], unsignedJobRejected=work["unsignedJobRejected"],
                     replayAfterRestart=work["restartedMiner"]["replayHttpStatus"], workerImage=work["workerImage"])
        public_inputs += [(run / name, name) for name in ("stocktensor-work.json.gz", "stocktensor-grade.json")]
    for source, dest in public_inputs:
        target = output / (prefix + dest)
        shutil.copyfile(source, target)
        files[target.name] = sha(target)
    target = output / (prefix + "certified-history.ndjson.gz")
    target.write_bytes(gzip.compress(bytes(stream), mtime=0))
    files[target.name] = sha(target)
    summary = dict(
        scope=f"Private v{version}, separate seeded handoff chain, one physical host.",
        genesis=boundary["genesis"],
        terminal=boundary["terminal"],
        archivedOriginalThrough=history["sourceBackup"]["through"],
        runtimeSha256=artifacts["successor.wasm"],
        sdkNodeSha256=artifacts["silt-sdk-node"],
        nativeWalletSha256=sha(wallet),
        hostSignerSha256=sha(signer),
        linuxSignerSha256=mesh["binarySha256"],
        terminalHeight=400000,
        firstScpHeight=400001,
        successorHeight=400002,
        online=mesh["certificatesAssembledIndependently"],
        offline=mesh["offline"],
        threshold=mesh["threshold"],
        transport=mesh["tls"],
        refusedMeshConnections=mesh["refusals"],
        proposalChecksBySource=counts,
        isolatedBallotsStalled=mesh["isolatedSignersStalled"],
        sdkDatabases=nodes,
        certifiedHeight=outcome["height"],
        historyHeaders=outcome["headersChecked"],
        repeatedCertificateChecked=boundary["verifiedConcurrentRedelivery"],
        nodeAnchorRestored=boundary["restoredPrivateAnchorAfterRestart"],
        rejectedBlockControls=list(boundary["rejected"]),
        registeredAttendanceBalances=boundary["freeBalanceGrains"],
        gradeHeight=subnet["gradeHeight"],
        firstWorkDerivedPayout=payout,
        actions=subnet["transactions"],
        rejectedWorkerInputs=subnet["rejectedWork"],
        browserBlock=tx["block"],
        browserFeeGrains=int(tx["fee"]),
        publicFilesSha256=files,
    )
    if stock is not None:
        summary["stocktensor"] = stock
    if extension is not None:
        check(sha(extension / "manifest.json") == browser["manifestSha256"]
              and sha(extension / "silt-pq/client.wasm") == browser["walletTransportSha256"],
              "extension differs from the installed browser rehearsal")
        manifest = {path.relative_to(extension).as_posix(): sha(path)
                    for path in sorted(extension.rglob("*")) if path.is_file()}
        summary["installedExtension"] = dict(
            files=len(manifest),
            fileManifestSha256=hashlib.sha256(json.dumps(manifest, sort_keys=True, separators=(",", ":")).encode()).hexdigest(),
            verifierWasmSha256=manifest["silt-pq/scp.wasm"],
            signingWasmSha256=manifest["silt-crypto/wallet-crypto.wasm"],
        )
    (output / (prefix + "handoff-and-payout.json")).write_text(
        json.dumps(summary, indent=2) + "\n"
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("run", "history", "wallet", "signer", "output"):
        p.add_argument("--" + name, required=True, type=Path)
    p.add_argument("--extension", type=Path, help="fingerprint the tested unpacked extension")
    args = p.parse_args()
    record(args.run, args.history, args.wallet, args.signer, args.output, args.extension)
