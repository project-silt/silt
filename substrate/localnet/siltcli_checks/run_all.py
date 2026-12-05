"""Run every CLI scenario from the checkout with fresh evidence for this invocation."""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from common import RESULTS

HERE = Path(__file__).resolve().parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--historical-wallet-bin", required=True, type=Path,
                        help="silt-wallet compiled with the historical-sr25519 feature")
    parser.add_argument("--settlement-fixture", required=True, type=Path,
                        help="100-subnet fixture from the v19 cutoff replay")
    parser.add_argument("--output", type=Path, help="new directory for receipts and coverage")
    parser.add_argument("--installed-client", type=Path, help="test only the standalone, installed siltcli")
    parser.add_argument("--wheel", type=Path, help="match the installed client's files against this wheel")
    parser.add_argument("--jobs", type=int, default=1, choices=range(1, 5), help="independent disposable chains in parallel")
    args = parser.parse_args()
    if args.wheel and not args.installed_client:
        parser.error("--wheel requires --installed-client")
    wheel = args.wheel.resolve(strict=True) if args.wheel else None
    historical = args.historical_wallet_bin.resolve(strict=True)
    fixture = args.settlement_fixture.resolve(strict=True)
    if args.output:
        output = args.output.resolve()
        output.mkdir(mode=0o700, parents=True, exist_ok=False)
    else:
        RESULTS.mkdir(parents=True, exist_ok=True)
        output = Path(tempfile.mkdtemp(prefix="full-", dir=RESULTS))
    print(f"Receipts: {output}", flush=True)
    env = {k:v for k,v in os.environ.items() if not k.startswith("SILT")}
    env["SILT_CHECK_RESULTS"] = str(output)
    if args.installed_client:
        env["SILT_CHECK_CLIENT"] = str(args.installed_client.resolve(strict=True))

    def run(suite, *flags):
        print("Running", suite, *flags, flush=True)
        subprocess.run([sys.executable, HERE / (suite + ".py"), *flags], env=env, check=True)

    jobs = [("nodes",)] if args.installed_client else [("nodes",), ("personal",), ("testnet",)]
    for surface in ([()] if args.installed_client else [(), ("--localnet",)]):
        jobs.extend([("accounts", *surface),
                     ("historical", "--image", "silt-sdk:launch-quorum-v28", "--wallet-bin", historical, *surface),
                     ("settlement", "--fixture", fixture, *surface)])
        for name in ("participants", "markets", "grades"):
            jobs.extend([(name, *surface), (name, "--plural", *surface)])
    jobs.append(("expired_grade",))
    failed = []
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        futures = {pool.submit(run, *job): job for job in jobs}
        for future in as_completed(futures):
            try:
                future.result()
            except subprocess.CalledProcessError:
                failed.append(" ".join(map(str, futures[future])))
    if failed:
        print("Failed scenarios:", ", ".join(failed), file=sys.stderr)
    flags = ["--installed"] if args.installed_client else []
    if wheel:
        flags.extend(["--wheel", wheel])
    run("command_coverage", "--output", output / "coverage.json", *flags)
    if failed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
