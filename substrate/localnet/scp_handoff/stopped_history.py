"""Audit a closed PoW database copy against a signed genesis and a previously verified prefix."""

import argparse
import gzip
import hashlib
import json
import shutil
import subprocess
import time
from pathlib import Path
from urllib.error import URLError

# SHA-256 of the original PoW release key's DER SubjectPublicKeyInfo.
RELEASE_KEY_PIN = "f0dc3f1501c613848a95a58f9f47e10e823f700362b638d9bd172ce37bac690f"


def audit():
    from archive_block import encode_block
    from check_archive import batch

    lab = Path("/lab")
    prefix = json.loads((lab / "prefix.json").read_bytes())
    proc = subprocess.Popen(
        [
            "/node",
            "--chain",
            "/spec.json",
            "--base-path",
            "/lab/copy",
            "--database",
            "paritydb",
            "--no-telemetry",
            "--no-mdns",
            "--no-prometheus",
            "--reserved-only",
        ],
        stdout=(lab / "node.log").open("w"),
        stderr=subprocess.STDOUT,
    )
    try:
        for _ in range(240):
            if proc.poll() is not None:
                raise ValueError(
                    "copy did not open: " + (lab / "node.log").read_text()[-500:]
                )
            try:
                header = batch(9944, "chain_getHeader", [[]])[0]
                break
            except URLError:
                time.sleep(0.25)
        else:
            raise TimeoutError("copy did not open")
        tip = int(header["number"], 16)
        best_hash = batch(9944, "chain_getBlockHash", [[tip]])[0]
        if tip < prefix["through"]:
            raise ValueError(f"stopped copy at {tip} predates the verified archive")
        digest = hashlib.sha256()
        previous = "0x" + "00" * 32
        body_count = 0
        with (
            (lab / "body-roots.txt").open("w") as inputs,
            gzip.open(lab / "blocks.jsonl.gz", "wt") as blocks,
        ):
            for start in range(0, tip + 1, 48):
                numbers = list(range(start, min(tip + 1, start + 48)))
                hashes = batch(9944, "chain_getBlockHash", [[n] for n in numbers])
                bodies = batch(9944, "chain_getBlock", [[h] for h in hashes])
                for n, h, signed in zip(numbers, hashes, bodies):
                    block = signed["block"]
                    head = block["header"]
                    if int(head["number"], 16) != n or head["parentHash"] != previous:
                        raise ValueError(f"missing parent at {n}")
                    # encode_block appends a zero-length extrinsic vector to an empty body.
                    raw_header = bytes.fromhex(
                        encode_block(dict(header=head, extrinsics=[]))[2:]
                    )[:-1]
                    if (
                        "0x" + hashlib.blake2b(raw_header, digest_size=32).hexdigest()
                        != h
                    ):
                        raise ValueError(f"header hash mismatch at {n}")
                    digest.update(bytes.fromhex(h[2:]))
                    if n == 0 and h != prefix["genesis"]:
                        raise ValueError("wrong genesis")
                    if n == prefix["through"] and (
                        h != prefix["bestPowHash"]
                        or digest.hexdigest() != prefix["canonicalHashSequenceSha256"]
                    ):
                        raise ValueError(
                            "history differs from the previously replayed archive"
                        )
                    inputs.write(
                        " ".join([str(n), head["extrinsicsRoot"], *block["extrinsics"]])
                        + "\n"
                    )
                    blocks.write(
                        json.dumps(
                            dict(height=n, hash=h, signedBlock=signed),
                            separators=(",", ":"),
                        )
                        + "\n"
                    )
                    body_count += len(block["extrinsics"])
                    previous = h
        if previous != best_hash:
            raise ValueError(
                "the exported history did not reach the stopped node's best hash"
            )
        with (lab / "body-roots.txt").open() as inputs:
            roots = json.loads(
                subprocess.check_output(["/verify-bodies"], stdin=inputs)
            )
        if roots["rootsVerified"] != tip + 1:
            raise ValueError("incomplete extrinsics root verification")
        result = dict(
            bodyTrie=roots,
            through=tip,
            tip=previous,
            genesis=prefix["genesis"],
            prefixThrough=prefix["through"],
            canonicalHashSequenceSha256=digest.hexdigest(),
            headersVerified=tip + 1,
            archivedExtrinsics=body_count,
            tipStateRoot=header["stateRoot"],
            scope="Stopped copy. Complete bodies exported, extrinsics roots, header hashes and ancestry checked. No live tip query.",
        )
        (lab / "receipt.json").write_text(json.dumps(result, indent=2) + "\n")
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait(timeout=30)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in (
        "stopped-paritydb",
        "release",
        "public-key",
        "prefix",
        "node",
        "body-verifier",
        "output",
    ):
        parser.add_argument("--" + name, type=Path, required=True)
    args = parser.parse_args()
    args.output.mkdir(mode=0o700)
    bundle = args.release.resolve()
    spec = bundle / "artifacts/silt-mainnet.raw.json"
    manifest = bundle / "release.json"
    der = subprocess.check_output(
        ["openssl", "pkey", "-pubin", "-in", args.public_key, "-outform", "DER"]
    )
    if hashlib.sha256(der).hexdigest() != RELEASE_KEY_PIN:
        raise ValueError("wrong public release key")
    subprocess.run(
        [
            "openssl",
            "pkeyutl",
            "-verify",
            "-rawin",
            "-pubin",
            "-inkey",
            args.public_key,
            "-sigfile",
            bundle / "release.sig",
            "-in",
            manifest,
        ],
        check=True,
    )
    signed = json.loads(manifest.read_bytes())
    pin = next(f for f in signed["files"] if f["path"] == "silt-mainnet.raw.json")
    prefix = json.loads(args.prefix.read_bytes())
    if (
        hashlib.sha256(spec.read_bytes()).hexdigest() != pin["sha256"]
        or signed["genesisHash"] != prefix["genesis"]
    ):
        raise ValueError("signed spec or genesis mismatch")
    raw = json.loads(spec.read_bytes())
    if (raw["id"], raw["chainType"]) != ("silt-mainnet", "Live"):
        raise ValueError("requires the original release spec")
    shutil.copyfile(args.prefix, args.output / "prefix.json")
    shutil.copytree(
        args.stopped_paritydb, args.output / "copy/chains/silt-mainnet/paritydb"
    )
    subprocess.run(
        [
            "docker",
            "run",
            "--rm",
            "--pull=never",
            "--network",
            "none",
            "--read-only",
            "--cap-drop",
            "ALL",
            "-v",
            f"{args.body_verifier.resolve()}:/verify-bodies:ro",
            "-v",
            f"{args.node.resolve()}:/node:ro",
            "-v",
            f"{spec}:/spec.json:ro",
            "-v",
            f"{args.output.resolve()}:/lab",
            "-v",
            f"{Path(__file__).resolve().parent}:/audit:ro",
            "--entrypoint",
            "python3",
            "silt-sdk:private-pq-v37",
            "-B",
            "-c",
            "import sys;sys.path.insert(0,'/audit');from stopped_history import audit;audit()",
        ],
        check=True,
    )


if __name__ == "__main__":
    main()
