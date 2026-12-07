"""Rehearse the beginner CLI guide on one fresh Docker chain, with two new wallets."""
import argparse
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import urllib.request

from personal_rehearsal import LAUNCHER, wait_for

CLI = LAUNCHER.with_name("siltcli")


def run(home, image):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    env = dict(os.environ, SILT_LOCALNET_HOME=str(home), SILT_LOCALNET_PORT=str(port), SILT_LOCALNET_IMAGE=image)
    endpoint = f"http://127.0.0.1:{port}"

    def cli(*args, json_result=False):
        command = [str(CLI), "localnet", *args, *(["--json"] if json_result else [])]
        output = subprocess.check_output(command, env=env, text=True, timeout=180)
        return json.loads(output) if json_result else output.strip()

    def read(*args):
        return cli(*args, json_result=True)

    def rpc(method, *args):
        data = json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=args)).encode()
        req = urllib.request.Request(endpoint, data, {"Content-Type": "application/json"})
        with urllib.request.urlopen(req, timeout=8) as response:
            return json.load(response)["result"]

    def published(tx):
        assert tx["receipt"]["error"] is None and tx["fee_grains"] == 1_000_000
        return {name: tx[name] for name in ("height", "block", "extrinsic_hash", "fee_grains", "finalized")}

    name = cli("container")
    try:
        cli("up")
        operator = read("wallet", "create", "--unencrypted")
        initial = read("status")
        spec = rpc("state_getRuntimeVersion")
        assert spec["specVersion"] in (18, 19, 20, 21) and initial["best"]["height"] == 0
        cli("mine", "--to", operator["address"], "--until", "2")
        wait_for(lambda: read("status"), lambda s: s["best"]["height"] == 2, "public-address mining")
        cli("mine", "--until", "8")
        mined = wait_for(lambda: read("status"), lambda s: s["best"]["height"] == 8, "eight mined blocks")
        assert mined["phase"] == "PoW" and mined["finalized"]["height"] == 0
        assert mined["account"]["freeGrains"] == 1_750_000_000 and mined["account"]["immatureGrains"] == 250_000_000
        cli("stop")
        cli("up")
        assert read("status")["best"] == mined["best"]
        print("Eight public-address mining rewards and a persistent restart verified.", flush=True)
        cli("mine")
        bond = published(read("bond", "0.15"))
        manifest = wait_for(lambda: read("election"), lambda result: result.get("anchor"), "funded election")
        assert len(manifest["committee"]) == 1 and bytes(manifest["committee"][0][0]).hex() == operator["account"]
        cli("validate")
        signer = wait_for(lambda: read("status"), lambda s: s["phase"] == "PoS" and s["account"]["elected"]
                          and s["signing"]["observed"], "active NPoS signer")
        terminal = signer["terminalMiningHeight"]
        last_pow = rpc("chain_getBlockHash", terminal)
        first_pos = rpc("chain_getBlockHash", terminal + 1)
        assert rpc("chain_getHeader", first_pos)["parentHash"] == last_pow
        assert signer["account"]["bondedGrains"] == 150_000_000 and signer["signing"]["phases"] == ["prepare", "commit"]
        assert rpc("chain_getBlockHash", bond["height"]) == bond["block"]
        elected = read("validators")["validators"]
        assert len(elected) == 1 and elected[0]["address"] == operator["address"] and elected[0]["canNominate"]
        print("Mined bond, election, handoff and finalized signatures verified.", flush=True)
        backer = ("--account", "backer")
        second = read(*backer, "wallet", "create", "--unencrypted")
        assert second["account"] != operator["account"]
        funding = published(read("transfer", "0.10", "--to-account", "backer"))
        nomination = published(read(*backer, "nominate", "0.05", elected[0]["address"]))
        active = wait_for(lambda: read(*backer, "stake"), lambda s: s["activeBackingGrains"] == 50_000_000, "active backing")
        assert active["nominatedGrains"] == 50_000_000 and active["targets"] == [operator["address"]]
        earnings = wait_for(lambda: read(*backer, "rewards"), lambda r: r["earnedGrains"] > 0, "nominator earnings")
        unbond = published(read(*backer, "unbond", "0.05"))
        queued = read(*backer, "stake")
        maturity = unbond["height"] + 32
        assert queued["unlocking"] == [{"height": maturity, "grains": 50_000_000}]
        print("Nominator earned. Waiting for the 32-block release.", flush=True)
        available = wait_for(lambda: read(*backer, "stake"), lambda s: s["withdrawableGrains"] == 50_000_000, "maturity")
        result = read(*backer, "withdraw")
        withdrawal = published(result)
        assert result["withdrawn_grains"] == 50_000_000
        after = read(*backer, "stake")
        assert after["nominatedGrains"] == after["withdrawableGrains"] == 0 and not after["unlocking"]
        assert after["freeGrains"] - available["freeGrains"] == 50_000_000 - withdrawal["fee_grains"]
        for receipt in (funding, nomination, unbond, withdrawal):
            assert receipt["finalized"] and rpc("chain_getBlockHash", receipt["height"]) == receipt["block"]
        cli("stop")
        cli("up")
        resumed = wait_for(lambda: read("status"), lambda s: s["signing"]["observed"] and
                           s["finalized"]["height"] > withdrawal["height"], "restored validator")
        assert resumed["genesis"] == mined["genesis"]
        cli("pause")
        paused = read("status")
        assert paused["phase"] == "PoS" and paused["genesis"] == mined["genesis"]
        cli("validate")
        again = wait_for(lambda: read("status"), lambda s: s["signing"]["observed"] and
                         s["finalized"]["height"] > paused["finalized"]["height"], "signing after pause")
        return dict(scope="Single host, one elected signer, two new wallets", sdk=spec["specVersion"],
                    image=json.loads((home / "localnet.json").read_text())["image"], genesis=mined["genesis"],
                    mining=dict(stop=mined["best"], spendableGrains=mined["account"]["freeGrains"],
                                immatureGrains=mined["account"]["immatureGrains"]),
                    validator=dict(stakingAddress=operator["address"], bond=bond, election=manifest["anchor"],
                                   lastMiningBlock={"height": terminal, "hash": last_pow},
                                   firstStakingBlock={"height": terminal + 1, "hash": first_pos},
                                   observed=signer["finalized"], phases=signer["signing"]["phases"],
                                   resumedAt=resumed["finalized"], resumedAfterPause=again["finalized"]),
                    nominator=dict(address=second["address"], funding=funding, nomination=nomination,
                                   activeWhenChecked=active["height"], backingGrains=active["activeBackingGrains"],
                                   earnedGrains=earnings["earnedGrains"], rewardRange=[earnings["fromHeight"], earnings["throughHeight"]],
                                   unbond=unbond, maturity=maturity, availableWhenChecked=available["height"],
                                   withdrawal=withdrawal, returnedPrincipalGrains=result["withdrawn_grains"],
                                   withdrawalNetGrains=after["freeGrains"] - available["freeGrains"]))
    finally:
        label = subprocess.run(["docker", "inspect", "--format", '{{index .Config.Labels "org.silt.personal.home"}}', name],
                               capture_output=True, text=True)
        if label.returncode == 0 and label.stdout.strip() == str(home):
            subprocess.run(["docker", "stop", "--time", "45", name], stdout=subprocess.DEVNULL, check=True)
            subprocess.run(["docker", "rm", name], stdout=subprocess.DEVNULL, check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="silt-sdk:subnet-v20")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if args.output.exists():
        parser.error("choose a new receipt path")
    with tempfile.TemporaryDirectory(prefix="silt-guide-") as temporary:
        report = run(Path(temporary).resolve() / "chain", args.image)
    with args.output.open("x") as stream:
        json.dump(report, stream, indent=2)
        stream.write("\n")
