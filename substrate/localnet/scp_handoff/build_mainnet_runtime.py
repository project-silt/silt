"""Build unsigned production Wasm candidates for offline testing."""
import argparse
import json
import os
from pathlib import Path
import subprocess

from mainnet_activation import load_founding_roster, transition_template


ROOT = Path(__file__).resolve().parents[3]


def build(args):
    record = transition_template(load_founding_roster(args.roster), args.height)
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    template = out / "mainnet-transition.scale"
    template.write_bytes(record)
    target = args.target.resolve()
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), RUSTFLAGS="--cfg substrate_runtime",
               SILT_PRIVATE_TRANSITION=str(template), SILT_PRIVATE_SUCCESSOR=str(out/"successor.wasm"))
    for feature, artifact in (("mainnet-scp-v45","successor.wasm"), ("mainnet-pow-bridge-v45","bridge.wasm")):
        subprocess.run(["cargo","rustc","--offline","--locked","--release","--manifest-path",
                        ROOT/"substrate/runtime/Cargo.toml","--target","wasm32v1-none","--no-default-features",
                        "--features",feature,"--crate-type","cdylib","--","-C","link-arg=--export=__heap_base",
                        "-C","link-arg=--strip-all"], env=env, check=True)
        (out/artifact).write_bytes((target/"wasm32v1-none/release/silt_runtime.wasm").read_bytes())
    print(json.dumps(dict(bridgeHeight=args.height, foundingRosterCommitment=record[-32:].hex(), output=str(out))))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("output","target","roster"):
        parser.add_argument("--"+flag, type=Path, required=True)
    parser.add_argument("--height", type=int, required=True)
    build(parser.parse_args())
