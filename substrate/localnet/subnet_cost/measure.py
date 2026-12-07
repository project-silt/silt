"""Run subnet accounting and SDK v13 signer-payout fixtures in an isolated source snapshot."""

import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
GUEST_EXPORT = """
#[cfg(test)]
static EXP_COST_COUNT: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
#[cfg(target_arch = "wasm32")]
sp_core::wasm_export_functions! {
    fn silt_cost_fixture(tag: u8) -> Result<(), String> {
        match tag {
            0 => epochs::on_height(26),
            1 => reward_buy::on_block(16 + reward_buy::DAY_BLOCKS - 1),
            2 => pay_elected(250_000_000, 16),
            3 => pay_elected(250_000_000, 17),
            4 => sdk::measure_signer_payout(16),
            5 => sdk::measure_signer_payout(12),
            _ => Err("unknown fixture".into()),
        }
    }
}
"""


def run(workdir, label, args, extra_env=None):
    env = os.environ.copy()
    env.update(extra_env or {})
    output = workdir / (label + ".log")
    print(f"{label} — {output}", flush=True)
    with output.open("w") as log:
        result = subprocess.run(args, cwd=workdir, stdout=log, stderr=subprocess.STDOUT, env=env)
    if result.returncode:
        raise SystemExit("\n".join(output.read_text().splitlines()[-25:]))
    for line in output.read_text().splitlines():
        if any(marker in line for marker in ("COST ", "EXP ", "WASM ", "PROOF ")):
            print(line, flush=True)


def prepare(workdir):
    for rel in ("substrate/consensus", "substrate/election", "substrate/runtime", "substrate/replay", "test/fixtures"):
        shutil.copytree(ROOT / rel, workdir / rel, ignore=shutil.ignore_patterns("target", "__pycache__", ".git"))
    runtime = workdir / "substrate/runtime/src"
    with (runtime / "lib.rs").open("a") as out:
        out.write(GUEST_EXPORT)
    with (runtime / "sdk.rs").open("a") as out:
        out.write("""
pub(crate) fn measure_signer_payout(count: u8) -> Result<(), String> {
    let keys = (1..=count).map(|i| [i; 32]).collect::<Vec<_>>();
    participation::pay(16, 250_000_001, keys.try_into().unwrap())
}
""")
    with (runtime / "reward_buy.rs").open("a") as out:
        out.write("\n#[cfg(test)]\nmod perf;\n")
    scoring = runtime / "epochs/scoring.rs"
    body = scoring.read_text()
    anchor = "fn exp_clamped(x: i64) -> u64 {"
    if body.count(anchor) != 1:
        raise SystemExit("Update the Liquid Alpha operation counter for the current scoring source.")
    scoring.write_text(body.replace(anchor, anchor + """
    #[cfg(test)]
    crate::EXP_COST_COUNT.fetch_add(1, core::sync::atomic::Ordering::Relaxed);"""))
    shutil.copyfile(HERE / "fixtures.rs", runtime / "reward_buy/perf.rs")
    shutil.copyfile(HERE / "runner.rs", workdir / "substrate/replay/examples/subnet_cost.rs")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="new directory for the source snapshot, fixtures and evidence")
    parser.add_argument("--cache", type=Path, help="dedicated Cargo build cache for this benchmark")
    parser.add_argument("--offline", action="store_true", help="use dependencies already cached by Cargo")
    args = parser.parse_args()
    if args.output:
        workdir = args.output.resolve()
        workdir.mkdir(parents=True, exist_ok=False)
    else:
        workdir = Path(tempfile.mkdtemp(prefix="silt-subnet-costs-")).resolve()
    print(f"Isolated benchmark and results at {workdir}", flush=True)
    prepare(workdir)
    cache = args.cache.resolve() if args.cache else workdir / "target"
    cargo = ["cargo", "--locked"]
    if args.offline:
        cargo.append("--offline")
    manifest = ["--manifest-path", str(workdir / "substrate/runtime/Cargo.toml")]
    fixtures = workdir / "fixtures"
    fixtures.mkdir()
    run(workdir, "native", [cargo[0], "test", *cargo[1:], *manifest, "--release", "--target-dir", cache / "native",
                            "--features", "sdk", "--lib", "reward_buy::perf", "--", "--nocapture", "--test-threads=1"],
        {"SILT_COST_DIR": str(fixtures)})
    if len(list(fixtures.glob("*.fixture"))) != 17:
        raise SystemExit("Expected three epochs, one orderbook and thirteen payout fixtures.")
    run(workdir, "guest", [cargo[0], "rustc", *cargo[1:], *manifest, "--release", "--target-dir", cache / "wasm",
                           "--target", "wasm32v1-none", "--no-default-features", "--features", "sdk", "--crate-type",
                           "cdylib", "--", "-C", "link-arg=--export=__heap_base"], {"RUSTFLAGS": "--cfg substrate_runtime"})
    run(workdir, "host", [cargo[0], "build", *cargo[1:], "--manifest-path", workdir / "substrate/replay/Cargo.toml",
                          "--target-dir", cache / "replay", "--example", "subnet_cost"])
    wasm = cache / "wasm/wasm32v1-none/release/silt_runtime.wasm"
    print("Benchmark guest SHA-256", hashlib.sha256(wasm.read_bytes()).hexdigest(), flush=True)
    run(workdir, "execution", [cache / "replay/debug/examples/subnet_cost", fixtures, wasm])


if __name__ == "__main__":
    main()
