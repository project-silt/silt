"""Replay a private Silt payout hash as one independent prototype SCP slot.

Supply a new output directory. Go 1.27+, the pinned Go modules in the local
cache and Node with ML-DSA support are required. No network access is needed.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
PROTOTYPE = ROOT / "prototype" / "silt-scp"


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(mode=0o700, parents=True, exist_ok=False)
    source_receipt = HERE.parent / "verified-private-v38-worker-grade-handoff.json"
    original = json.loads(source_receipt.read_bytes())
    payout = original["economicCredit"]["payout"]
    assert original["runtime"] == 38 and original["passed"] and payout["height"] == 102
    go = os.environ.get("GO", "go")
    env = dict(
        os.environ,
        GOPROXY="off",
        GOSUMDB="off",
        GOTOOLCHAIN="local",
        GOWORK="off",
        CHECKPOINT_DIRECTORY=str(output),
        CHECKPOINT_VALUE=payout["block"].removeprefix("0x"),
    )
    with tempfile.TemporaryDirectory(prefix="silt-scp-certificate-") as work:
        copy = Path(work) / "consensus"
        shutil.copytree(PROTOTYPE / "consensus", copy)
        tested = {
            p.name: sha256(p)
            for p in sorted(copy.iterdir())
            if p.suffix in {".go", ".mod", ".sum"}
        }
        shutil.copyfile(HERE / "export_test.go.fixture", copy / "export_test.go")
        shutil.copyfile(HERE / "singleton_test.go.fixture", copy / "singleton_test.go")
        go_run = subprocess.run(
            [go, "test", "-mod=readonly", "-json", "-count=1", "-timeout=60s", "./..."],
            cwd=copy,
            env=env,
            capture_output=True,
            text=True,
            timeout=180,
        )
        if go_run.returncode:
            raise RuntimeError(go_run.stderr + go_run.stdout[-5000:])
        events = [json.loads(line) for line in go_run.stdout.splitlines()]
        tests = [
            e["Test"]
            for e in events
            if e["Action"] == "pass" and "Test" in e and "/" not in e["Test"]
        ]
        assert (
            "TestExportPrivateCheckpoint" in tests and "TestObserveSingleton" in tests
        )
    trust, certificate = (
        output / f"verified-{name}.json" for name in ("trust", "certificate")
    )
    verified = json.loads(
        subprocess.check_output(["node", HERE / "verify.mjs", trust, certificate])
    )
    controls = json.loads(
        subprocess.check_output(["node", HERE / "controls.mjs", trust, certificate])
    )
    assert verified == controls["accepted"] and len(controls["rejected"]) == 12
    go_receipt = json.loads((output / "slot.json").read_bytes())
    assert verified["signedBy"] == go_receipt["externalized_by"]
    report = dict(
        scope="One independent shadow vote on private v38's finalized block hash; fixed trust graph, in-memory SCP.",
        sourceReceipt=source_receipt.name,
        sourceReceiptSha256=sha256(source_receipt),
        genesis=original["genesis"],
        runtime=38,
        runtimeCode=original["runtimeCode"],
        sourceFinalizedHeight=payout["height"],
        expectedValue=payout["block"],
        goConsensusSources=tested,
        goVersion=subprocess.check_output([go, "version"], env=env, text=True).strip(),
        nodeVersion=subprocess.check_output(["node", "--version"], text=True).strip(),
        goTestsPassed=tests,
        goSlot=go_receipt,
        separateNodeVerification=verified,
        controlsRejected=controls["rejected"],
        rosterSha256=sha256(trust),
        certificateSha256=sha256(certificate),
        verifierSha256=sha256(HERE / "verify.mjs"),
        passed=True,
    )
    (output / "verified-rehearsal.json").write_text(json.dumps(report, indent=2) + "\n")
    (output / "slot.json").unlink()
    print(json.dumps(verified))


if __name__ == "__main__":
    main()
