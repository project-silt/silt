"""Run every CLI scenario from the checkout with fresh evidence for this invocation."""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import os
from pathlib import Path
import shutil
import shlex
import subprocess
import sys
import tempfile

from common import RESULTS, V36_PARTICIPANT_SCENARIOS, V36_SCENARIOS

HERE = Path(__file__).resolve().parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scope", choices=("all", "v36"), default="all", help="all CLI actions or the five v36 scenarios")
    parser.add_argument("--historical-wallet-bin", type=Path,
                        help="silt-wallet compiled with the historical-sr25519 feature")
    parser.add_argument("--settlement-fixture", type=Path,
                        help="100-subnet fixture from the v19 cutoff replay")
    parser.add_argument("--output", type=Path, help="new directory for receipts and coverage")
    parser.add_argument("--installed-client", type=Path, help="test only the standalone, installed siltcli")
    parser.add_argument("--owner-image", default="silt-owner-lifecycle:v35-owner-miner",
                        help="practice image with the v35 owner and participant runtime")
    parser.add_argument("--owner-wallet-bin", type=Path,
                        help="matching native wallet for v35 queries (default: .runs/siltcli/bin/silt-wallet)")
    parser.add_argument("--v36-image", default="silt-sdk:registered-stake-v36-local",
                        help="practice v36 operator with owner identity, serving and first funded subnet stakes")
    parser.add_argument("--v36-wallet-bin", type=Path, help="matching v36 native wallet helper")
    parser.add_argument("--stock-btcli", help="unmodified installed btcli for v36 create-cost (default: btcli on PATH)")
    parser.add_argument("--upstream-btcli", help="also verify create-cost with this second upstream btcli")
    parser.add_argument("--wheel", type=Path, help="match the installed client's files against this wheel")
    parser.add_argument("--jobs", type=int, default=1, choices=range(1, 5), help="independent disposable chains in parallel")
    args = parser.parse_args()
    if args.wheel and not args.installed_client:
        parser.error("--wheel requires --installed-client")
    wheel = args.wheel.resolve(strict=True) if args.wheel else None
    if args.scope == "all" and not (args.historical_wallet_bin and args.settlement_fixture):
        parser.error("--scope all requires --historical-wallet-bin and --settlement-fixture")
    historical = args.historical_wallet_bin.resolve(strict=True) if args.historical_wallet_bin else None
    fixture = args.settlement_fixture.resolve(strict=True) if args.settlement_fixture else None
    stock = shutil.which(args.stock_btcli or "btcli")
    if not stock:
        parser.error("the endpoint and identity scenario requires unmodified btcli on PATH or --stock-btcli")
    candidate_wallet = args.v36_wallet_bin.resolve(strict=True) if args.v36_wallet_bin else None
    extra_stock = shutil.which(args.upstream_btcli) if args.upstream_btcli else None
    if args.upstream_btcli and not extra_stock:
        parser.error("--upstream-btcli must point to an executable btcli")
    # The launcher's signer comes from the operator image. A Wasm-only overlay
    # can report v36 while a stale bundled signer rejects the owner-hotkey query.
    query = '{"SubnetOwnerHotkey":{"netuid":1}}'
    if not args.installed_client:
        codec = subprocess.run(["docker", "run", "--rm", "--network", "none", "-i", "--entrypoint", "silt-wallet",
                                args.v36_image, "query-encode"], input=query, text=True, capture_output=True)
        if codec.returncode:
            parser.error(f"--v36-image must contain the matching Linux wallet: {codec.stderr.strip()}")
    if args.output:
        output = args.output.resolve()
        output.mkdir(mode=0o700, parents=True, exist_ok=False)
    else:
        RESULTS.mkdir(parents=True, exist_ok=True)
        output = Path(tempfile.mkdtemp(prefix="full-", dir=RESULTS))
    print(f"Receipts: {output}", flush=True)
    env = {k:v for k,v in os.environ.items() if not k.startswith("SILT")}
    env["SILT_CHECK_RESULTS"] = str(output)
    env["SILT_STOCK_BTCLI"] = stock
    if extra_stock:
        env["SILT_UPSTREAM_BTCLI"] = extra_stock
    if args.installed_client:
        env["SILT_CHECK_CLIENT"] = str(args.installed_client.resolve(strict=True))

    def run(suite, *flags):
        print("Running " + shlex.join([suite, *map(str, flags)]), flush=True)
        subprocess.run([sys.executable, HERE / (suite + ".py"), *flags], env=env, check=True)

    jobs = []
    if args.scope == "all":
        jobs.extend([("nodes",)] if args.installed_client else [("nodes",), ("personal",), ("testnet",)])
        for surface in ([()] if args.installed_client else [(), ("--localnet",)]):
            jobs.extend([("accounts", *surface),
                         ("historical", "--image", "silt-sdk:launch-quorum-v28", "--wallet-bin", historical, *surface),
                         ("settlement", "--fixture", fixture, *surface)])
            for name in ("participants", "markets", "grades"):
                jobs.extend([(name, *surface), (name, "--plural", *surface)])
        jobs.extend([("owners",), ("expired_grade",)])
        owner_flags = ["--image", args.owner_image, "--output", output / "owners-v35.json"]
        if args.owner_wallet_bin:
            owner_flags.extend(["--wallet-bin", args.owner_wallet_bin.resolve(strict=True)])
        jobs.append(("owners", *owner_flags))
        for surface in ([()] if args.installed_client else [(), ("--localnet",)]):
            flags = ["--image", args.v36_image]
            if candidate_wallet:
                flags.extend(["--wallet-bin", candidate_wallet])
            jobs.append(("owner_aliases", *flags, *surface))
    scenarios = V36_SCENARIOS + (V36_PARTICIPANT_SCENARIOS if args.scope == "all" else ())
    for module, name, _ in scenarios:
        for surface in ([()] if args.installed_client else [(), ("--localnet",)]):
            flags = ["--image", args.v36_image]
            if candidate_wallet:
                flags.extend(["--wallet-bin", candidate_wallet])
            jobs.append((module, *flags, *surface))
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
    try:
        run("command_coverage", "--scope", args.scope, "--output", output / "coverage.json", *flags)
    except subprocess.CalledProcessError as error:
        raise SystemExit(error.returncode) from None
    if failed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
