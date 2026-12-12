#!/usr/bin/env python3
"""Write the signed-genesis manifest (V2-LAUNCH.md, "Signed genesis"; W7 SG-1, SG-2).

    python3 -I silt/genesis/make-genesis-manifest.py \
        --export export.json --raw-spec out/silt-mainnet-v2.raw.json \
        --report out/genesis-report.json --sequence 1 --out mainnet-genesis.json

Lee signs the bytes this tool writes, never hand-typed ones. Every value is recomputed from
the files given: the genesis hash from the raw spec (genesis.py's `genesis_hash_of`), the
sha256 of the export and raw spec files as they are on disk, and the v1 facts from the
export. The genesis report must agree with all of them.

- `silt-mainnet-v2` (mainnet): format `silt-mainnet-genesis-v1`, the export must be of v1
  block 400,000, and the file goes to https://siltnetwork.org/mainnet-genesis.json; it is
  signed with the release key into mainnet-genesis.sig.
- any rehearsal (`silt-v2-rehearsal…`): format `silt-rehearsal-genesis-v1`, named
  rehearsal-genesis.json by default. SG-2: rehearsals are NEVER signed with the release key,
  only with a test key.

The file is one line of JSON plus "\\n", keys in the fixed order below, lowercase hex.
Standard library only.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "migration"))

from genesis import PREDECESSOR_KEY, decode_predecessor, genesis_hash_of  # noqa: E402

MAINNET_CHAIN = "silt-mainnet-v2"
MAINNET_FORMAT = "silt-mainnet-genesis-v1"
REHEARSAL_PREFIX = "silt-v2-rehearsal"
REHEARSAL_FORMAT = "silt-rehearsal-genesis-v1"
V1_SWITCH_HEIGHT = 400_000
# SG-8: v1 mainnet's genesis hash. A mainnet manifest for any other predecessor is refused.
V1_MAINNET_GENESIS = "0x3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b"
HASH = re.compile(r"^0x[0-9a-f]{64}$")
SHA = re.compile(r"^[0-9a-f]{64}$")


class ManifestError(Exception):
    pass


def sha256_file(path: str) -> str:
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def predecessor_in(raw_spec: dict) -> dict:
    """The predecessor record genesis.py wrote into the raw spec (`silt:v2:predecessor`)."""
    top = raw_spec["genesis"]["raw"]["top"]
    value = top.get("0x" + PREDECESSOR_KEY.hex())
    if value is None:
        raise ManifestError("the raw spec has no predecessor record")
    return decode_predecessor(bytes.fromhex(value.removeprefix("0x")))


def manifest(export: dict, export_sha256: str, raw_spec: dict, raw_sha256: str, report: dict,
             sequence: int) -> dict:
    # SG-6: a relaunch must use a number higher than any ever signed; there is no default.
    if not isinstance(sequence, int) or isinstance(sequence, bool) or sequence < 1:
        raise ManifestError(f"sequence must be an integer >= 1, not {sequence!r}")
    chain = raw_spec.get("id")
    if chain == MAINNET_CHAIN:
        fmt = MAINNET_FORMAT
    elif isinstance(chain, str) and chain.startswith(REHEARSAL_PREFIX):
        fmt = REHEARSAL_FORMAT
    else:
        raise ManifestError(f"chain {chain!r} is neither {MAINNET_CHAIN} nor a rehearsal")
    src = export["source"]
    height = int(src["block_number"])
    if fmt == MAINNET_FORMAT and height != V1_SWITCH_HEIGHT:
        raise ManifestError(f"the mainnet export is of v1 block {height}, not {V1_SWITCH_HEIGHT}")
    if fmt == MAINNET_FORMAT and src["genesis_hash"].lower() != V1_MAINNET_GENESIS:
        raise ManifestError(f"the export is not of v1 mainnet (genesis {src['genesis_hash']})")
    # SG-8: the genesis state itself must name the same predecessor as the export.
    pred = predecessor_in(raw_spec)
    want = {"old_genesis": src["genesis_hash"].lower(), "height": height,
            "block_hash": src["block_hash"].lower(), "export_sha256": export_sha256.lower()}
    if fmt == MAINNET_FORMAT:
        want["old_genesis"] = V1_MAINNET_GENESIS
    bad = [k for k, v in want.items() if (pred[k].lower() if isinstance(pred[k], str) else pred[k]) != v]
    if bad:
        raise ManifestError(f"the raw spec's predecessor record disagrees on {bad}")
    out = {
        "format": fmt,
        "sequence": sequence,
        "chain": chain,
        "genesis_hash": genesis_hash_of(raw_spec).lower(),
        "v1_genesis_hash": src["genesis_hash"].lower(),
        "v1_height": height,
        "v1_block_400000_hash": src["block_hash"].lower(),
        "export_sha256": export_sha256.lower(),
        "raw_spec_sha256": raw_sha256.lower(),
    }
    for k in ("genesis_hash", "v1_genesis_hash", "v1_block_400000_hash"):
        if not HASH.match(out[k]):
            raise ManifestError(f"{k} is not 0x + 64 lowercase hex: {out[k]}")
    for k in ("export_sha256", "raw_spec_sha256"):
        if not SHA.match(out[k]):
            raise ManifestError(f"{k} is not 64 lowercase hex: {out[k]}")
    # The genesis report (genesis.py) must say the same.
    checks = {
        "genesis_hash": report.get("genesis_hash", "").lower(),
        "export_sha256": report.get("export_sha256", "").lower().removeprefix("0x"),
        "raw_spec_sha256": report.get("raw_spec_sha256", "").lower().removeprefix("0x"),
        "chain": report.get("chain_id"),
        "v1_genesis_hash": report.get("old_chain", {}).get("genesis_hash", "").lower(),
        "v1_block_400000_hash": report.get("old_chain", {}).get("block_hash", "").lower(),
        "v1_height": report.get("old_chain", {}).get("block_number"),
    }
    bad = [k for k, v in checks.items() if v != out[k]]
    if bad:
        raise ManifestError(f"the genesis report disagrees on {bad}")
    return out


def encode(m: dict) -> bytes:
    """One line of JSON, keys in insertion (schema) order, no spaces, plus a newline."""
    return (json.dumps(m, separators=(",", ":"), ensure_ascii=True) + "\n").encode()


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--export", required=True)
    p.add_argument("--raw-spec", required=True)
    p.add_argument("--report", required=True, help="genesis-report.json from genesis.py build")
    p.add_argument("--sequence", required=True, type=int,
                   help="1 for the first launch; a relaunch uses a number higher than any ever signed")
    p.add_argument("--out", help="default: mainnet-genesis.json or rehearsal-genesis.json")
    a = p.parse_args(argv)
    with open(a.export, "rb") as f:
        export = json.loads(f.read())
    with open(a.raw_spec, "rb") as f:
        raw_spec = json.loads(f.read())
    with open(a.report, "rb") as f:
        report = json.loads(f.read())
    try:
        m = manifest(export, sha256_file(a.export), raw_spec, sha256_file(a.raw_spec), report, a.sequence)
    except ManifestError as e:
        print(f"make-genesis-manifest: {e}", file=sys.stderr)
        return 1
    out = a.out or ("mainnet-genesis.json" if m["format"] == MAINNET_FORMAT else "rehearsal-genesis.json")
    if m["format"] == REHEARSAL_FORMAT and os.path.basename(out).startswith("mainnet-genesis"):
        print("make-genesis-manifest: a rehearsal manifest must not be named mainnet-genesis*", file=sys.stderr)
        return 1
    data = encode(m)
    with open(out, "wb") as f:
        f.write(data)
    print(f"wrote {out} ({len(data)} bytes, sha256 {hashlib.sha256(data).hexdigest()})")
    if m["format"] == REHEARSAL_FORMAT:
        print("SG-2: sign this with a TEST key only, never the release key")
    return 0


if __name__ == "__main__":
    sys.exit(main())
