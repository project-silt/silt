"""Prepare public Silt genesis artifacts offline. Never starts a miner."""

import argparse
import datetime as dt
import hashlib
import json
import re
import subprocess
import sys
import tempfile
import unicodedata
from pathlib import Path

CODE_KEY = "0x3a636f6465"
MESSAGE_KEY = "0x" + b"silt:genesis:message".hex()
MAX_MESSAGE_BYTES = 4096
GRAINS = 1_000_000_000
FIRST_ELECTION = 371_200
INITIAL_SUBSIDY = GRAINS // 4
BOND_FEE = 1_000_000  # Pinned genesis runtime, economy::BASE_FEE.


def opening_ms(value):
    when = dt.datetime.fromisoformat(value.replace("Z", "+00:00"))
    if when.utcoffset() != dt.timedelta(0) or when.microsecond % 1000:
        raise ValueError("supply a UTC opening with millisecond precision or whole seconds")
    delta = when - dt.datetime(1970, 1, 1, tzinfo=dt.timezone.utc)
    result = (delta.days * 86400 + delta.seconds) * 1000 + delta.microseconds // 1000
    if result <= 0:
        raise ValueError("opening must follow the Unix epoch")
    return result


def bond_grains(value):
    if not re.fullmatch(r"[0-9]{1,8}(\.[0-9]{1,9})?", value):
        raise ValueError("self-bond must be SILT with at most nine decimal places")
    whole, _, fraction = value.partition(".")
    return int(whole) * GRAINS + int(fraction.ljust(9, "0"))


def commit_message(spec, message):
    encoded = message.encode("utf-8")
    if not message.strip() or len(encoded) > MAX_MESSAGE_BYTES:
        raise ValueError(f"genesis message must contain text and fit within {MAX_MESSAGE_BYTES} UTF-8 bytes")
    if any(unicodedata.category(ch) in {"Cc", "Cf", "Cs", "Zl", "Zp"} for ch in message):
        raise ValueError("genesis message must be one line without control characters")
    top = spec["genesis"]["raw"]["top"]
    if any(key.lower() == MESSAGE_KEY for key in top):
        raise ValueError("genesis message storage key already exists")
    top[MESSAGE_KEY] = "0x" + encoded.hex()


# Runs inside the offline operator container. An independent node can reproduce
# the same hash later without this script or any signing keys.
def read_genesis(chain, expected_message=None):
    import time
    from urllib.request import Request, urlopen

    with tempfile.TemporaryDirectory() as data, tempfile.TemporaryFile(mode="w+") as log:
        process = subprocess.Popen(
            [
                "silt-sdk-node",
                "--chain",
                chain,
                "--base-path",
                data,
                "--database",
                "paritydb",
                "--sync",
                "full",
                "--no-mdns",
                "--no-telemetry",
                "--listen-addr",
                "/ip4/127.0.0.1/tcp/30333",
            ],
            stdout=log,
            stderr=log,
        )
        try:
            for _ in range(240):
                if process.poll() is not None:
                    log.seek(0)
                    raise ValueError(
                        "offline verifier stopped before reporting genesis: " + log.read()[-1500:]
                    )

                def rpc(method, params):
                    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
                    request = Request(
                        "http://127.0.0.1:9944", data=body, headers={"Content-Type": "application/json"}
                    )
                    with urlopen(request, timeout=2) as response:
                        return json.load(response)["result"]

                try:
                    genesis = rpc("chain_getBlockHash", [0])
                    version = rpc("state_getRuntimeVersion", [genesis])
                    head = rpc("chain_getHeader", [])
                    if expected_message is not None:
                        stored = rpc("state_getStorage", [MESSAGE_KEY, genesis])
                        if stored != "0x" + expected_message.encode("utf-8").hex():
                            raise ValueError("founding message read from block zero differs from the requested UTF-8 text")
                except OSError:
                    time.sleep(0.25)
                    continue
                if (
                    int(head["number"], 16) != 0
                    or version["specName"] != "silt-pq"
                    or version["specVersion"] != 33
                ):
                    raise ValueError("unexpected genesis state or runtime version")
                report = {"genesisHash": genesis, "runtimeSpecVersion": version["specVersion"]}
                if expected_message is not None:
                    report.update(genesisMessage=expected_message, genesisMessageStorageKey=MESSAGE_KEY)
                print(json.dumps(report))
                return
            raise ValueError("offline genesis verification timed out")
        finally:
            process.terminate()
            try:
                process.wait(timeout=15)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def check_founding_bonds(bond, maturity):
    # An operator can submit from a spendable balance on the parent of the
    # election block. Each mining reward has just one payout address. Allow four
    # direct miners to cover their own bond and fee without transfers or reusing fees.
    mature_at_parent = max(0, FIRST_ELECTION - 1 - maturity)
    rewards_per_validator = (bond + BOND_FEE + INITIAL_SUBSIDY - 1) // INITIAL_SUBSIDY
    if bond <= 0 or 4 * rewards_per_validator > mature_at_parent:
        raise ValueError("allow four miners to cover their own self-bond and fee before the earliest election")


def prepare(args):
    launch = opening_ms(args.start)
    bond = bond_grains(args.self_bond)
    if not 1 <= args.difficulty <= 2**32 - 1 or not 0 < args.maturity < FIRST_ELECTION:
        raise ValueError(
            "difficulty must fit positive u32 and maturity must precede the earliest election"
        )
    check_founding_bonds(bond, args.maturity)
    stewards = json.loads(args.stewards.read_text())
    if not isinstance(stewards, dict) or set(stewards) != {"release_stewards"}:
        raise ValueError(
            "provide only the public release_stewards export from silt-wallet steward-genesis"
        )
    settings = dict(
        stewards,
        mining_start_ms=launch,
        difficulty=args.difficulty,
        maturity=args.maturity,
        min_self_bond=bond,
        min_signing_stake=3 * bond,
    )
    dest = args.output.resolve()
    # Refuse to replace even an empty previous release directory.
    dest.mkdir(mode=0o755, parents=False, exist_ok=False)
    try:
        image = subprocess.check_output(
            ["docker", "image", "inspect", "--format", "{{.Id}}", args.image], text=True
        ).strip()
        args_common = ["docker", "run", "--rm", "--network", "none"]
        raw = subprocess.check_output(
            [
                *args_common,
                "-i",
                image,
                "silt-sdk-node",
                "build-spec",
                "--mainnet",
                "--parameters",
                "/dev/stdin",
                "--runtime-wasm",
                "/usr/local/share/silt/runtime.wasm",
            ],
            input=json.dumps(settings).encode(),
        )
        spec = json.loads(raw)
        if (spec["chainType"], spec["id"], spec["protocolId"]) != (
            "Live",
            "silt-mainnet",
            "silt-mainnet",
        ):
            raise ValueError("unexpected network identity")
        wasm = bytes.fromhex(spec["genesis"]["raw"]["top"][CODE_KEY].removeprefix("0x"))
        verify_message = []
        if args.message is not None:
            commit_message(spec, args.message)
            raw = (json.dumps(spec, indent=2) + "\n").encode()
            settings["genesis_message"] = args.message
            verify_message = [args.message]
        (dest / "silt-mainnet.raw.json").write_bytes(raw)
        (dest / "runtime.wasm").write_bytes(wasm)
        (dest / "launch-parameters.json").write_text(json.dumps(settings, indent=2) + "\n")
        report = json.loads(
            subprocess.check_output(
                [
                    *args_common,
                    "--mount",
                    f"type=bind,src={dest},dst=/public,readonly",
                    "--mount",
                    f"type=bind,src={Path(__file__).resolve()},dst=/prepare.py,readonly",
                    image,
                    "python3",
                    "/prepare.py",
                    "_read_genesis",
                    "/public/silt-mainnet.raw.json",
                    *verify_message,
                ]
            )
        )
        report.update(
            rawSpecSha256=hashlib.sha256(raw).hexdigest(),
            runtimeSha256=hashlib.sha256(wasm).hexdigest(),
            operatorImageId=image,
            miningStartMs=launch,
            minimumSelfBondGrains=bond,
            minimumSigningStakeGrains=3 * bond,
            initialDifficulty=args.difficulty,
            maturityBlocks=args.maturity,
        )
        (dest / "genesis-report.json").write_text(json.dumps(report, indent=2) + "\n")
        print(json.dumps(report, indent=2))
    except BaseException:
        # This invocation created the destination. Remove only its own artifacts.
        for name in (
            "silt-mainnet.raw.json",
            "runtime.wasm",
            "launch-parameters.json",
            "genesis-report.json",
        ):
            (dest / name).unlink(missing_ok=True)
        dest.rmdir()
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True, help="local operator image name or sha256 ID")
    parser.add_argument("--stewards", required=True, type=Path, help="public steward-genesis JSON")
    parser.add_argument(
        "--start", required=True, help="announced UTC opening, e.g. 2030-01-01T14:00:00Z"
    )
    parser.add_argument("--difficulty", required=True, type=int, help="initial SHA-384 difficulty")
    parser.add_argument("--self-bond", required=True, help="minimum validator self-bond, in SILT")
    parser.add_argument("--maturity", required=True, type=int, help="mining reward wait, in blocks")
    parser.add_argument("--message", help=f"exact founding text (one line, up to {MAX_MESSAGE_BYTES} UTF-8 bytes)")
    parser.add_argument("--output", required=True, type=Path, help="fresh public artifact directory")
    try:
        prepare(parser.parse_args())
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as exc:
        parser.exit(1, f"Genesis preparation failed: {exc}\n")


if __name__ == "__main__":
    if len(sys.argv) in (3, 4) and sys.argv[1] == "_read_genesis":
        read_genesis(*sys.argv[2:])
    else:
        main()
