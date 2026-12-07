"""Build the offline private v33-to-SCP rehearsal from an operator-selected PoW checkpoint."""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
from roster_commitment import bonded_founder, commitment

ROOT = Path(__file__).resolve().parents[3]
DOCKERFILE = """FROM silt-sdk-toolchain:snapshot-20261123 AS builder
WORKDIR /src
ENV CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/target SOURCE_DATE_EPOCH=0 OPENSSL_NO_VENDOR=0 OPENSSL_STATIC=1 CARGO_BUILD_JOBS=4
COPY substrate ./substrate
COPY wasm.sh /src/wasm.sh
COPY fork.scale /src/fork.scale
RUN --mount=type=cache,id=silt-sdk-registry,target=/usr/local/cargo/registry --mount=type=cache,id=silt-sdk-target-arm64-epoch0-default,target=/target sh -eu /src/wasm.sh
RUN --mount=type=cache,id=silt-sdk-registry,target=/usr/local/cargo/registry --mount=type=cache,id=silt-sdk-target-arm64-epoch0-default,target=/target cargo build --offline --locked --release --manifest-path substrate/sdk-node/Cargo.toml --features private-scp-v40,private-scp-fixture,steward-wire --bin silt-sdk-node --example seed_private_scp_fixture && cp /target/release/silt-sdk-node /target/release/examples/seed_private_scp_fixture /out/
FROM scratch
COPY --from=builder /out/ /
"""
WASM = """mkdir /out
export RUSTFLAGS='--cfg substrate_runtime'
build() {
    cargo rustc --offline --locked --release --manifest-path substrate/runtime/Cargo.toml --target wasm32v1-none --no-default-features --features "$1" --crate-type cdylib -- -C link-arg=--export=__heap_base -C link-arg=--strip-all
    cp /target/wasm32v1-none/release/silt_runtime.wasm "/out/$2.wasm"
}
build private-scp-v40 successor
export SILT_PRIVATE_TRANSITION=/src/fork.scale SILT_PRIVATE_SUCCESSOR=/out/successor.wasm
build private-pow-bridge-v33 bridge
"""


def hash_bytes(s):
    v = bytes.fromhex(s.removeprefix("0x"))
    if len(v) != 32 or not any(v):
        raise ValueError("expected a nonzero 32-byte hash")
    return v


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("genesis", "parent"):
        parser.add_argument("--" + name, required=True, type=hash_bytes)
    parser.add_argument("--parent-height", type=int, required=True)
    for name in ("predecessor-wasm", "roster", "output"):
        parser.add_argument("--" + name, required=True, type=Path)
    parser.add_argument("--successor-version", type=int, choices=(40,41,42,44,45), default=40)
    args = parser.parse_args()
    if not 0 < args.parent_height < 400000 or args.output.exists():
        parser.error("supply a mined PoW parent and a new output directory")
    code_hash = hashlib.sha256(args.predecessor_wasm.read_bytes()).digest()
    charter = bonded_founder if args.successor_version in (44,45) else commitment
    roster = bytes.fromhex(charter(json.loads(args.roster.read_text())))
    record = (
        args.genesis
        + args.parent_height.to_bytes(4, "little")
        + args.parent
        + code_hash
        + roster
    )
    with tempfile.TemporaryDirectory(prefix="private-pow-bridge-") as name:
        work = Path(name)
        for crate in ("runtime", "consensus", "election", "sdk-node"):
            shutil.copytree(
                ROOT / "substrate" / crate,
                work / "substrate" / crate,
                ignore=shutil.ignore_patterns("target", ".git"),
            )
        (work / "fork.scale").write_bytes(record)
        (work / "wasm.sh").write_text(WASM.replace("build private-scp-v40",f"build private-scp-v{args.successor_version}").replace("private-pow-bridge-v33 bridge", (f"private-pow-bridge-v{args.successor_version}" if args.successor_version >= 41 else "private-pow-bridge-v33")+" bridge"))
        (work / "Dockerfile").write_text(DOCKERFILE.replace("private-scp-v40,", f"private-scp-v{args.successor_version},"))
        subprocess.run(
            [
                "docker",
                "build",
                "--network=none",
                "--progress=plain",
                "--output",
                "type=local,dest=" + str(args.output.resolve()),
                str(work),
            ],
            check=True,
        )
    (args.output / "transition.scale").write_bytes(record)


if __name__ == "__main__":
    main()
