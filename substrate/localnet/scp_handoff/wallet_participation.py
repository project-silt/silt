"""Independently verify the private SDK node's first native SCP attendance payment."""

import argparse
from copy import deepcopy
import gzip
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile


def verify(wallet, run):
    def read(name):
        return json.loads((run / name).read_bytes())

    summary = read("result.json")
    founder = summary["nativeAccount"]["account"]
    trust = run / "anchor.json"
    prev = read("block-400001.json")
    body = read("block-400002.json")
    first = dict(
        parent=summary["minedHeader"],
        header=prev["header"],
        certificate=read("certificate-400001.json"),
    )
    final = dict(
        parent=prev["header"],
        header=body["header"],
        certificate=read("certificate-400002.json"),
    )
    installed = json.loads(trust.read_bytes())
    if "successor" in installed:
        assert installed["successor"]["startHeight"] == 400002
        final["handoffCertificate"] = first["certificate"]
    claim = dict(
        final,
        extrinsics=body["extrinsics"],
        before=read("proof-400001.json"),
        after=read("proof-400002.json"),
    )

    def invoke(args, payload, accepted=True):
        p = subprocess.run(
            [wallet, *map(str, args)],
            input=json.dumps(payload).encode(),
            capture_output=True,
            timeout=20,
        )
        if accepted:
            if p.returncode:
                raise ValueError(p.stderr.decode())
            return json.loads(p.stdout)
        if p.returncode == 0:
            raise AssertionError("invalid payment was accepted")
        return p.stderr.decode().strip()

    first_header = invoke(["verify-scp-header", trust, 400001], first)
    args = ["verify-scp-participation", trust, 400002, founder]
    credited = invoke(args, claim)
    assert (
        credited["paidHeight"] == 400001 and credited["block"] == summary["finalized"]
    )
    assert credited["credited"] == credited["after"] - credited["before"] == 250_000_000
    bad_body = deepcopy(claim)
    raw = bad_body["extrinsics"][0]
    bad_body["extrinsics"][0] = raw[:-2] + f"{int(raw[-2:], 16) ^ 1:02x}"
    refused = dict(
        wrongWallet=invoke([*args[:-1], "00" * 32], claim, False),
        modifiedAttendanceExtrinsic=invoke(args, bad_body, False),
        absentExtrinsics=invoke(args, dict(claim, extrinsics=[]), False),
        oldAttendanceBody=invoke(
            args, dict(claim, extrinsics=prev["extrinsics"]), False
        ),
        absentParentBondAndEscrowProof=invoke(
            args, dict(claim, before=dict(claim["before"], proof=[])), False
        ),
        parentStateAsPaidBalance=invoke(
            args, dict(claim, after=claim["before"]), False
        ),
        payoutForWrongHeight=invoke(
            ["verify-scp-participation", trust, 400001, founder], claim, False
        ),
    )
    authorized = None
    if (run / "genesis-proof.json").exists():
        genesis = read("genesis-proof.json")
        authorized = invoke(["verify-scp-anchor", trust], genesis)
        refused["noGenesisRosterWitness"] = invoke(
            ["verify-scp-anchor", trust],
            dict(genesis, state=dict(genesis["state"], proof=[])),
            False,
        )
        replacement = deepcopy(installed)
        if "successor" in replacement:
            replacement["successor"]["startHeight"] += 1
        else:
            replacement["publicKeys"]["another"] = replacement["publicKeys"].pop(
                next(iter(replacement["publicKeys"]))
            )
        with tempfile.TemporaryDirectory() as scratch:
            other = Path(scratch) / "substituted.json"
            other.write_text(json.dumps(replacement))
            refused["alteredTrustConfiguration"] = invoke(
                ["verify-scp-anchor", other], genesis, False
            )
    if "successor" in installed:
        missing = deepcopy(claim)
        missing.pop("handoffCertificate")
        refused["missingFoundingCertificate"] = invoke(args, missing, False)
        refused["successorSubstitutedForFoundingProof"] = invoke(
            args, dict(claim, handoffCertificate=claim["certificate"]), False
        )
    return dict(
        scope="ML-DSA attendance receipt in the certified SDK block; native bond, escrow and free balance proved against both state roots",
        genesis=summary["genesis"],
        terminal=summary["terminal"],
        wasmVersion=summary["wasmVersion"],
        firstScp=first_header,
        genesisRoster=authorized,
        payout=credited,
        refused=refused,
        passed=True,
    )


FILES = (
    "result.json",
    "anchor.json",
    "block-400001.json",
    "block-400002.json",
    "proof-400001.json",
    "proof-400002.json",
    "certificate-400001.json",
    "certificate-400002.json",
    "genesis-proof.json",
)


def capture(run, output):
    records = {name: json.loads((run / name).read_bytes()) for name in FILES}
    packed = gzip.compress(json.dumps(records, separators=(",", ":")).encode(), mtime=0)
    output.write_bytes(packed)
    return hashlib.sha256(packed).hexdigest()


def replay(wallet, path):
    with gzip.open(path, "rb") as f:
        raw = f.read(16_777_217)
    if len(raw) > 16_777_216:
        raise ValueError("witness bundle exceeds 16 MiB")
    records = json.loads(raw)
    if set(records) != set(FILES):
        raise ValueError("unexpected private witness bundle files")
    with tempfile.TemporaryDirectory() as scratch:
        for name in FILES:
            (Path(scratch) / name).write_text(json.dumps(records[name]))
        return verify(wallet, Path(scratch))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for key in ("wallet", "run", "output"):
        p.add_argument(key, type=Path)
    p.add_argument("--save-witness", type=Path)
    args = p.parse_args()
    result = (
        verify(args.wallet, args.run)
        if args.run.is_dir()
        else replay(args.wallet, args.run)
    )
    if args.save_witness:
        result["witnessSha256"] = capture(args.run, args.save_witness)
    elif args.run.is_file():
        result["witnessSha256"] = hashlib.sha256(args.run.read_bytes()).hexdigest()
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result["payout"]))
