"""Profile epoch closure including actual trie proof and verify native/Wasm roots on local fixtures."""

import argparse
import hashlib
import json
import platform
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

from measure import HERE, ROOT, run


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--output", type=Path)
    p.add_argument("--cache", type=Path, help="native/, wasm/, replay/ target directories")
    p.add_argument("--cases", default="liquid:256:256:257,yuma:256:256:257,null:512:1:513")
    p.add_argument("--samples", type=int, default=12)
    p.add_argument("--offline", action="store_true")
    p.add_argument(
        "--linked",
        action="store_true",
        help="separate hot/cold keys, maximum commission, cross-destinations and queue cleanup",
    )
    p.add_argument("--machine-label", help="optional public CPU and memory description")
    p.add_argument(
        "--full-block-wasm", type=Path, help="also import signed NPoS blocks using an unmodified release Wasm"
    )
    p.add_argument(
        "--null-edges",
        type=int,
        default=2**64 - 1,
        help="total historical Null row edges to seed (default: entire roster)",
    )
    p.add_argument(
        "--explore-limits",
        type=int,
        nargs=2,
        metavar=("YUMA", "NULL"),
        help="change only temporary build's caps to measure an unshipped candidate",
    )
    args = p.parse_args()
    if not 1 <= args.samples <= 1000 or not 0 <= args.null_edges < 2**64:
        p.error("choose up to 1000 samples and a u64 edge budget")
    if args.explore_limits and args.full_block_wasm:
        p.error("use a release-matching source profile when testing a production block")
    if not re.fullmatch(
        r"(?:null|liquid|yuma):\d+:\d+:\d+(?:,(?:null|liquid|yuma):\d+:\d+:\d+)*", args.cases
    ):
        p.error("use comma-separated mode:uids:permits:degree entries")
    wd = args.output.resolve() if args.output else Path(tempfile.mkdtemp(prefix="silt-capacity-"))
    if args.output:
        wd.mkdir(exist_ok=False, parents=True)
    for rel in (
        "substrate/runtime",
        "substrate/election",
        "substrate/consensus",
        "substrate/replay",
        "test/fixtures",
    ):
        shutil.copytree(ROOT / rel, wd / rel, ignore=shutil.ignore_patterns("target", "__pycache__", ".git"))
    runtime = wd / "substrate/runtime/src"
    ep = runtime / "epochs.rs"
    source_digest = hashlib.sha256(ep.read_bytes()).hexdigest()
    source = ep.read_text()
    if args.explore_limits:
        for name, limit in zip(("YUMA", "NULL"), args.explore_limits):
            if not 32 <= limit < 65535:
                p.error("experimental UID cap outside the representable range")
            source, changed = re.subn(
                rf"pub const MAX_{name}_UIDS: u16 = \d+;",
                f"pub const MAX_{name}_UIDS: u16 = {limit};",
                source,
            )
            if changed != 1:
                raise RuntimeError("update the experiment's isolated ceiling override")
        # Isolate the cost of a candidate which would be deferred by the
        # production budget. The full certified-block path rejects this mode.
        anchor = "let plan = crate::sdk::weights::epoch_plan(height);"
        if source.count(anchor) != 1:
            raise RuntimeError("update the candidate scheduler hook")
        source = source.replace(anchor, "let plan = scheduler::plan(height, frame_support::weights::Weight::MAX);")
    ep.write_text(source + "\n#[cfg(test)]\nmod capacity_fixtures;\n")
    shutil.copyfile(HERE / "capacity_fixtures.rs", runtime / "epochs/capacity_fixtures.rs")
    with (runtime / "lib.rs").open("a") as out:
        out.write("""
#[cfg(target_arch = "wasm32")]
sp_core::wasm_export_functions! {
    fn silt_cost_fixture(_tag: u8) -> Result<(), String> { epochs::on_height(26) }
}
""")
    shutil.copyfile(HERE / "runner.rs", wd / "substrate/replay/examples/subnet_cost.rs")
    fixtures = wd / "fixtures"
    fixtures.mkdir()
    cache = args.cache.resolve() if args.cache else wd / "target"
    flags = ["--locked"] + (["--offline"] if args.offline else [])
    manifest = ["--manifest-path", str(wd / "substrate/runtime/Cargo.toml")]
    print(f"Profiling {args.cases} in {wd}", flush=True)
    run(
        wd,
        "native",
        [
            "cargo",
            "test",
            *flags,
            *manifest,
            "--release",
            "--features",
            "sdk",
            "--target-dir",
            cache / "native",
            "--lib",
            "epoch_capacity_fixtures",
            "--",
            "--nocapture",
        ],
        {
            "SILT_COST_DIR": str(fixtures),
            "SILT_CAPACITY_CASES": args.cases,
            "SILT_CAPACITY_EDGES": str(args.null_edges),
            **({"SILT_CAPACITY_LINKED": "1"} if args.linked else {}),
        },
    )
    run(
        wd,
        "wasm",
        [
            "cargo",
            "rustc",
            *flags,
            *manifest,
            "--release",
            "--no-default-features",
            "--features",
            "sdk",
            "--target",
            "wasm32v1-none",
            "--target-dir",
            cache / "wasm",
            "--crate-type",
            "cdylib",
            "--",
            "-C",
            "link-arg=--export=__heap_base",
        ],
        {"RUSTFLAGS": "--cfg substrate_runtime"},
    )
    wasm = wd / "capacity.wasm"
    shutil.copyfile(cache / "wasm/wasm32v1-none/release/silt_runtime.wasm", wasm)
    run(
        wd,
        "runner",
        [
            "cargo",
            "build",
            *flags,
            "--manifest-path",
            wd / "substrate/replay/Cargo.toml",
            "--target-dir",
            cache / "replay",
            "--example",
            "subnet_cost",
        ],
    )
    run(
        wd,
        "execution",
        [cache / "replay/debug/examples/subnet_cost", fixtures, wasm],
        {"SILT_COST_SAMPLES": str(args.samples)},
    )
    cases = {}
    for line in (wd / "execution.log").read_text().splitlines():
        if line.startswith(("WASM ", "PROOF ")):
            _, key, *fields = line.split()
            cases.setdefault(key, {}).update(
                {k: (v if k == "state_root" else int(v)) for k, v in (field.split("=") for field in fields)}
            )
    if len(cases) != len(args.cases.split(",")):
        raise RuntimeError("missing benchmark case")
    record = {
        "scope": "Compiled runtime epoch scheduler and storage proof on synthetic funded state; excludes chain staking, other extrinsics, networking and disk I/O.",
        "platform": platform.machine(),
        "system": platform.system(),
        "osVersion": platform.mac_ver()[0] if platform.system() == "Darwin" else platform.release(),
        "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(),
        "linkedFullCommissionAndQueueCleanup": args.linked,
        "nullHistoricalEdgeLimit": None if args.null_edges == 2**64 - 1 else args.null_edges,
        "hostProfile": "development",
        "guestProfile": "release",
        "epochSourceSha256": source_digest,
        "guestSha256": hashlib.sha256(wasm.read_bytes()).hexdigest(),
        "exploreLimits": args.explore_limits,
        "productionSchedulingBudget": not bool(args.explore_limits),
        "cases": cases,
    }
    if args.machine_label:
        record["machine"] = args.machine_label
    if args.full_block_wasm:
        run(
            wd,
            "build-block-replay",
            [
                "cargo",
                "build",
                *flags,
                "--manifest-path",
                wd / "substrate/replay/Cargo.toml",
                "--features",
                "sdk",
                "--target-dir",
                cache / "replay",
                "--example",
                "sdk_runtime",
            ],
        )
        run(
            wd,
            "block-import",
            [
                cache / "replay/debug/examples/sdk_runtime",
                args.full_block_wasm.resolve(),
                "--capacity-import",
                *sorted(fixtures.glob("*.fixture")),
            ],
        )
        record["completeBlockScope"] = (
            "Unmodified release Wasm; signed one-seat NPoS parent, one holder transfer, "
            "synthetically populated funded subnet, in-memory trie, same state on every repetition. "
            "Excludes node disk commit, network propagation, and reaching distributed finality."
        )
        record["completeBlockImports"] = [
            json.loads(line)
            for line in (wd / "block-import.log").read_text().splitlines()
            if line.startswith("{")
        ]
        if {row["case"] for row in record["completeBlockImports"]} != set(cases):
            raise RuntimeError("missing production block fixture")
    (wd / "capacity.json").write_text(json.dumps(record, indent=2) + "\n")
    print(wd / "capacity.json")


if __name__ == "__main__":
    main()
