"""Construct and verify detached ML-DSA operator approvals for a private PoW-to-SCP handoff."""

import argparse
import base64
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

DOMAIN = b"silt/private-pow-scp-operator-approval/v1\0"
ARTIFACTS = (
    "transition.scale",
    "bridge.wasm",
    "successor.wasm",
    "silt-sdk-node",
    "seed_private_scp_fixture",
)
CUTOFF = 400_000  # Compiled into both the v41 runtime and the private verifier.
# DER SubjectPublicKeyInfo for id-ml-dsa-65 with a 1952-byte public key.
SPKI = bytes.fromhex("308207b2300b0609608648016503040312038207a100")


def canonical(data):
    return json.dumps(
        data, sort_keys=True, separators=(",", ":"), allow_nan=False
    ).encode()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def manifest(build, history, version=41):
    if version not in (41, 42, 44, 45):
        raise ValueError("unsupported private successor")
    record = (build / "transition.scale").read_bytes()
    if len(record) != 132:
        raise ValueError("invalid SCALE transition")
    height = int.from_bytes(record[32:36], "little")
    if (
        not 0 < height < CUTOFF
        or history["through"] != height
        or history["blocksChecked"] != height + 1
    ):
        raise ValueError("approval requires continuous history up to the predecessor")
    if (
        history["genesis"] != "0x" + record[:32].hex()
        or history["bestPowHash"] != "0x" + record[36:68].hex()
    ):
        raise ValueError("archive and transition disagree")
    return {
        "privateVersion": version,
        "genesis": history["genesis"],
        "archivedHeight": height,
        "archivedHash": history["bestPowHash"],
        "historySha256": history["canonicalHashSequenceSha256"],
        "upgradeHeight": height + 1,
        "lastPowHeight": CUTOFF,
        "firstScpHeight": CUTOFF + 1,
        "foundingRosterCommitment": record[100:].hex(),
        "predecessorWasmSha256": record[68:100].hex(),
        "artifacts": {name: digest((build / name).read_bytes()) for name in ARTIFACTS},
    }


def payload(plan, authority):
    return DOMAIN + canonical(
        {"authoritySha256": digest(canonical(authority)), "plan": plan}
    )


def verify(build, history, authority, approvals, version=41):
    from roster_commitment import roster

    if (
        set(authority) != {"threshold", "publicKeys"}
        or len(authority["publicKeys"]) < 2
    ):
        raise ValueError("supply an independently pinned operator quorum")
    roster(authority)  # Checks threshold, key size, encoding and distinct identities.
    plan = manifest(build, history, version)
    if set(approvals) != {"plan", "signatures"} or canonical(
        approvals["plan"]
    ) != canonical(plan):
        raise ValueError("signed plan differs from the local archive or build")
    signatures = approvals["signatures"]
    if not isinstance(signatures, dict) or not authority["threshold"] <= len(
        signatures
    ) <= len(authority["publicKeys"]):
        raise ValueError("operator quorum missing")
    with tempfile.TemporaryDirectory(prefix="silt-approval-") as directory:
        work = Path(directory)
        message = work / "message"
        message.write_bytes(payload(plan, authority))
        for identity, signature in signatures.items():
            if identity not in authority["publicKeys"]:
                raise ValueError("unknown operator")
            raw = base64.b64decode(signature, validate=True)
            if len(raw) != 3309:
                raise ValueError("invalid ML-DSA-65 signature size")
            (work / "key.der").write_bytes(
                SPKI
                + base64.b64decode(authority["publicKeys"][identity], validate=True)
            )
            (work / "signature").write_bytes(raw)
            checked = subprocess.run(
                [
                    "openssl",
                    "pkeyutl",
                    "-verify",
                    "-rawin",
                    "-pubin",
                    "-keyform",
                    "DER",
                    "-inkey",
                    work / "key.der",
                    "-sigfile",
                    work / "signature",
                    "-in",
                    message,
                ],
                capture_output=True,
            )
            if checked.returncode:
                raise ValueError(f"invalid operator signature from {identity}")
    return {
        "manifestSha256": digest(canonical(plan)),
        "authoritySha256": digest(canonical(authority)),
        "signers": sorted(signatures),
        "threshold": authority["threshold"],
        "lastPowHeight": CUTOFF,
    }


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--build", type=Path, required=True)
    p.add_argument("--history", type=Path, required=True)
    p.add_argument("--authority", type=Path, required=True)
    p.add_argument("--write-signing-input", type=Path)
    p.add_argument("--approvals", type=Path)
    p.add_argument("--successor-version", type=int, choices=(41, 42, 44, 45), default=41)
    args = p.parse_args()
    history = json.loads(args.history.read_bytes())
    authority = json.loads(args.authority.read_bytes())
    plan = manifest(args.build, history, args.successor_version)
    if args.write_signing_input:
        with args.write_signing_input.open("xb") as out:
            out.write(payload(plan, authority))
    print(
        json.dumps(
            verify(
                args.build,
                history,
                authority,
                json.loads(args.approvals.read_bytes()),
                args.successor_version,
            )
            if args.approvals
            else plan,
            indent=2,
        )
    )
