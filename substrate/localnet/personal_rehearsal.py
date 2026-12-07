"""Exercise the personal launcher with throwaway Docker state and a real signer."""
import argparse
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
import urllib.request

LAUNCHER = Path(__file__).resolve().parents[2] / "silt-localnet"


def wait_for(read, accept, description):
    deadline = time.monotonic() + 240
    while time.monotonic() < deadline:
        value = read()
        if accept(value):
            return value
        time.sleep(1)
    raise RuntimeError(f"timed out waiting for {description}: {value}")


def run(home, image):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    env = dict(os.environ, SILT_LOCALNET_HOME=str(home), SILT_LOCALNET_PORT=str(port),
               SILT_LOCALNET_IMAGE=image)

    def cli(*args):
        return subprocess.check_output([str(LAUNCHER), *args], env=env, text=True, timeout=180)

    def status():
        return json.loads(cli("status", "--json"))

    def finalized_signer(s):
        return s["phase"] == "PoS" and s["account"]["elected"] and s["signing"]["observed"]

    container = cli("container").strip()
    try:
        cli("up")
        genesis = status()
        assert genesis["best"]["height"] == 0 and genesis["phase"] == "PoW"
        wallet = json.loads(cli("wallet", "create", "--unencrypted", "--json"))
        # Mine to an explicit receiving address first, then use the wallet default.
        cli("mine", "--to", wallet["address"], "--until", "2")
        wait_for(status, lambda s: s["best"]["height"] == 2, "two blocks")
        cli("mine", "--until", "8")
        first = wait_for(status, lambda s: s["best"]["height"] == 8, "mining limit")
        account = first["account"]
        assert first["finalized"]["height"] == 0
        assert account["freeGrains"] == 1_750_000_000 and account["immatureGrains"] == 250_000_000
        cli("stop")
        cli("up")
        resumed = status()
        assert resumed["genesis"] == first["genesis"] and resumed["best"] == first["best"]

        cli("mine")
        bond = json.loads(cli("bond", "0.15", "--json"))
        assert bond["bond_grains"] == 150_000_000
        manifest = wait_for(lambda: json.loads(cli("election", "--json")),
                            lambda m: m.get("anchor"), "funded election")
        cli("validate")
        pos = wait_for(status, finalized_signer, "elected signer")
        cli("stop")
        cli("up")
        after = wait_for(status, lambda s: finalized_signer(s) and
                         s["finalized"]["height"] > pos["finalized"]["height"], "post-restart signature")
        body = json.dumps(dict(jsonrpc="2.0", method="chain_getBlockHash", id=1,
                               params=[pos["finalized"]["height"]])).encode()
        req = urllib.request.Request(f"http://127.0.0.1:{port}", body, {"Content-Type": "application/json"})
        with urllib.request.urlopen(req, timeout=5) as response:
            assert json.load(response)["result"] == pos["finalized"]["hash"]
        assert after["signing"]["phases"] == ["prepare", "commit"]
        return dict(scope="Single signer and single host Docker practice chain",
                    genesis=first["genesis"], wallet=wallet["address"], firstMiningStop=first["best"],
                    matureGrains=account["freeGrains"], immatureGrains=account["immatureGrains"],
                    retainedMiningHash=resumed["best"]["hash"], bondHeight=bond["height"],
                    election=manifest["anchor"], firstStakingHeight=after["terminalMiningHeight"] + 1,
                    signingBeforeRestart=pos["finalized"], signingAfterRestart=after["finalized"],
                    signingPhasesAfterRestart=after["signing"]["phases"])
    finally:
        # Only the randomly selected temporary home can have this container name.
        owned = subprocess.run(["docker", "inspect", "--format",
                                '{{index .Config.Labels "org.silt.personal.home"}}', container],
                               capture_output=True, text=True)
        if owned.returncode == 0 and owned.stdout.strip() == str(home):
            subprocess.run(["docker", "stop", "--time", "45", container], check=True, stdout=subprocess.DEVNULL)
            subprocess.run(["docker", "rm", container], check=True, stdout=subprocess.DEVNULL)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="silt-sdk:active-signing-v14")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-personal-test-") as directory:
        report = run(Path(directory).resolve(), args.image)
    data = json.dumps(report, indent=2) + "\n"
    if args.output:
        args.output.write_text(data)
    print(data, end="")
