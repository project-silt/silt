"""Check the production genesis on an offline Docker node with throwaway accounts."""

import argparse
import datetime as dt
import json
import os
import subprocess
import tempfile
import time
import uuid
from pathlib import Path

from prepare import prepare


def run(*args, data=None):
    return subprocess.check_output(["docker", *map(str, args)], input=data, text=True, timeout=180)


def checked(condition, message):
    if not condition:
        raise ValueError(message)


def wait_for(check, seconds=180):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        result = check()
        if result:
            return result
        time.sleep(0.25)
    raise TimeoutError("timed out waiting for mainnet rehearsal")


def exercise(temp, image):
    name = "silt-genesis-rehearsal-" + uuid.uuid4().hex[:12]
    mount = [
        "--mount",
        f"type=bind,src={temp},dst=/work",
        "-e",
        "HOME=/work",
        "--user",
        f"{os.getuid()}:{os.getgid()}",
    ]
    base = ["run", "--rm", "--network", "none", *mount]

    def isolated(*command, data=None):
        return run(*base, "-i", image, *command, data=data)

    cli = ["siltcli", "--home", "/work/wallets", "--json"]
    # Keys and passwords live only in the private temporary directory. Feed the
    # wallet on a separate descriptor exactly as a noninteractive operator would.
    (temp / "pass").write_text(uuid.uuid4().hex + "\n")
    (temp / "pass").chmod(0o600)
    unlock = ["sh", "-c", 'exec 3</work/pass; export SILT_WALLET_PASSWORD_FD=3; exec "$@"', "wallet"]

    def offline(account, *args):
        return json.loads(isolated(*unlock, *cli, "--account", account, *args))

    public = []
    for index in range(3):
        record = offline("steward" + str(index), "wallet", "create")
        public.append({k: record[k] for k in ("account", "address")})
    stewards = temp / "stewards.json"
    stewards.write_text(isolated("silt-wallet", "steward-genesis", data=json.dumps(public)))
    operator = offline("miner", "wallet", "create")
    backer = offline("backer", "wallet", "create")
    offline("miner", "wallet", "verify-backup")
    benchmark = json.loads(isolated("silt-miner-benchmark", "1", "64", "32768"))
    difficulty = max(1, min(2**32 - 1, round(3 * benchmark["hashes_per_second"])))
    start = dt.datetime.now(dt.timezone.utc) + dt.timedelta(seconds=40)
    start = start.replace(microsecond=0)
    prepare(
        argparse.Namespace(
            image=image,
            stewards=stewards,
            start=start.isoformat(),
            self_bond="1",
            maturity=8,
            difficulty=difficulty,
            output=temp / "public",
        )
    )
    release = json.loads((temp / "public/genesis-report.json").read_text())
    common = [
        "silt-sdk-node",
        "--chain",
        "/work/public/silt-mainnet.raw.json",
        "--base-path",
        "/work/node",
        "--database",
        "paritydb",
        "--sync",
        "full",
        "--state-pruning",
        "archive",
        "--blocks-pruning",
        "archive",
        "--no-mdns",
        "--no-telemetry",
        "--rpc-external",
        "--rpc-methods",
        "safe",
        "--listen-addr",
        "/ip4/127.0.0.1/tcp/30333",
    ]
    genesis = release["genesisHash"]

    def status(account="miner"):
        return json.loads(run("exec", name, *cli, "--account", account, "--genesis", genesis, "status"))

    def check_supply(block, height):
        code = (
            "import json,sys;sys.path.insert(0,'/opt/silt/substrate/clients');"
            "from sdk_wallet import Chain;"
            "c=Chain('silt-wallet','http://127.0.0.1:9944',sys.argv[1]);"
            "print(json.dumps(c.query('Supply', sys.argv[2])))"
        )
        supply = json.loads(run("exec", name, "python3", "-c", code, genesis, block))
        checked(
            supply["pow"] == height * 250_000_000 and supply["pos"] == 0,
            "PoW issuance differs from one subsidy per canonical height",
        )
        return supply["pow"]

    def ready():
        return (
            subprocess.run(
                [
                    "docker",
                    "exec",
                    name,
                    "python3",
                    "-c",
                    "import socket; socket.create_connection(('127.0.0.1',9944),1).close()",
                ],
                check=False,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            ).returncode
            == 0
        )

    def at_height(h):
        state = status()
        return state if state["best"]["height"] >= h else None

    def submit(account, *args):
        return json.loads(
            run("exec", name, *unlock, *cli, "--account", account, "--genesis", genesis, *args)
        )

    def boot(*args):
        run("run", "-d", "--network", "none", "--name", name, *mount, image, *common, *args)
        wait_for(ready, 45)

    try:
        boot("--mine-to", operator["address"])
        initial = status()
        initial_issued = check_supply(genesis, 0)
        checked(
            initial["genesis"] == genesis
            and initial["best"]["height"] == 0
            and initial["account"]["freeGrains"] == 0
            and initial["minimumLaunchValidators"] == 4
            and initial["earliestTerminalHeight"] == 400000
            and initial["earliestElectionHeight"] == 371200,
            "initial chain state or launch policy differs",
        )
        before = start.timestamp() - 1.8
        checked(time.time() < before, "test setup missed opening; increase the lead time")
        time.sleep(max(0, before - time.time()))
        observed = status()
        checked(
            observed["best"]["height"] == 0 and time.time() < start.timestamp(),
            "node mined before the announced opening or sampling missed the boundary",
        )
        matured = wait_for(lambda: at_height(20), 360)
        checked(matured["account"]["freeGrains"] >= 2_000_000_000, "mining payout failed to mature")
        bond = submit("miner", "bond", "1")
        funding = submit("miner", "transfer", "0.5", "--to", backer["address"])
        nomination = submit("backer", "nominate", "0.25", operator["address"])
        bonded, nominated = status(), status("backer")
        checked(
            bonded["account"]["bondedGrains"] == 1_000_000_000
            and nominated["account"]["nominatedGrains"] == 250_000_000,
            "unexpected bonded or nominated balances",
        )
        head = bonded["best"]
        run("stop", "-t", "20", name)
        run("rm", name)
        boot(
            "--mine-to",
            operator["address"],
            "--validator-key",
            "/work/wallets/accounts/miner/validator-session.key",
        )
        resumed = wait_for(lambda: at_height(head["height"] + 2))
        checked(
            resumed["genesis"] == genesis and resumed["phase"] == "PoW" and resumed["electedCount"] == 0,
            "one validator triggered premature handoff",
        )
        anchor = json.loads(
            run(
                "exec",
                name,
                "python3",
                "-c",
                "import sys;sys.path.insert(0,'/opt/silt/substrate/clients');"
                "from sdk_wallet import rpc;import json;print(json.dumps(rpc('http://127.0.0.1:9944','chain_getBlockHash',[int(sys.argv[1])])))",
                head["height"],
            )
        )
        checked(anchor == head["hash"], "restart changed prior mining history")
        resumed_issued = check_supply(resumed["best"]["hash"], resumed["best"]["height"])
        return dict(
            scope="Offline solo miner and validator on the full-height Live profile; disposable keys and parameters.",
            **release,
            rewardAccountScheme=operator["scheme"],
            preOpeningBest=observed["best"]["height"],
            genesisIssuedGrains=initial_issued,
            resumedIssuedGrains=resumed_issued,
            initialFreeGrains=initial["account"]["freeGrains"],
            maturityCheckedAt=matured["best"]["height"],
            measuredHashesPerSecond=benchmark["hashes_per_second"],
            nextDifficultyAfterRetarget=matured["nextMiningDifficulty"],
            bondBlock=bond["height"],
            fundingBlock=funding["height"],
            nominationBlock=nomination["height"],
            bondedGrains=bonded["account"]["bondedGrains"],
            nominatedGrains=nominated["account"]["nominatedGrains"],
            restartHeight=head["height"],
            resumedHeight=resumed["best"]["height"],
            persistedHash=anchor,
            earliestElection=resumed["earliestElectionHeight"],
            earliestTerminal=resumed["earliestTerminalHeight"],
            minimumLaunchValidators=resumed["minimumLaunchValidators"],
            electedSeats=resumed["electedCount"],
        )
    finally:
        subprocess.run(
            ["docker", "rm", "-f", name], check=False, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.output.exists():
        parser.error("use a new evidence file")
    with tempfile.TemporaryDirectory(prefix="silt-live-genesis-") as directory:
        result = exercise(Path(directory), args.image)
    with args.output.open("x") as output:
        json.dump(result, output, indent=2)
        output.write("\n")
    print("Solo mining, funding, nomination and persisted restart passed.")
