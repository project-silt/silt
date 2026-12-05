"""Mine into an encrypted wallet, then restart the actual native node as its elected validator."""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import secrets
import signal
import socket
import subprocess
import tempfile
import time

from common import CLI, CLIENT_OVERRIDE, RESULTS, ROOT, save_report
from sdk_wallet import rpc


def wait(check, process, timeout=120):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if process.poll() is not None:
            raise RuntimeError(f"node exited with status {process.returncode}")
        try:
            value = check()
            if value:
                return value
        except OSError:
            pass  # The new process may still be opening its loopback listener.
        time.sleep(0.3)
    raise TimeoutError("timed out waiting for the disposable native node")


def exercise(home, node, wasm, report):
    with socket.socket() as listener:
        listener.bind(("127.0.0.1",0))
        port = listener.getsockname()[1]
    url = f"http://127.0.0.1:{port}"
    env = {k:v for k,v in os.environ.items() if not k.startswith("SILT")}
    env.update(SILTCLI_HOME=str(home/"wallets"), SILT_NODE_BIN=str(node), SILT_RPC=url)
    password = secrets.token_urlsafe(32)
    def cli(*words):
        with tempfile.TemporaryFile() as secret:
            secret.write((password+"\n").encode()*4)
            secret.seek(0)
            result = json.loads(subprocess.check_output([CLIENT_OVERRIDE or CLI, "--json", *words], cwd=home,
                        env=dict(env, SILT_WALLET_PASSWORD_FD=str(secret.fileno())),pass_fds=(secret.fileno(),),timeout=150))
        return result
    params = json.loads((ROOT/"packages/silt-testnet/sdk-testnet-spec.json").read_text())
    params.update(difficulty=50_000,bootstrap_height=12,snapshot_height=16,pow_blocks=20,seats=1,min_signers=1,
                  min_signing_stake=150_000_000,min_launch_validators=1)
    params_file, spec = home/"params.json", home/"raw.json"
    params_file.write_text(json.dumps(params))
    with spec.open("w") as out:
        subprocess.run([node,"build-spec","--parameters",params_file,"--runtime-wasm",wasm],check=True,stdout=out)
    @contextmanager
    def node_process(command, *options):
        argv = [CLIENT_OVERRIDE or CLI,command,"--chain",spec,"--base-path",home/"db",*options,"--","--listen-addr","/ip4/127.0.0.1/tcp/0",
                "--reserved-only","--no-mdns","--no-telemetry","--no-prometheus","--rpc-port",str(port)]
        with (home/"node.log").open("a") as log:
            process = subprocess.Popen(argv,cwd=home,env=env,stdout=log,stderr=subprocess.STDOUT)
            try:
                wait(lambda: rpc(url,"system_chain",[]),process)
                yield process
            finally:
                if process.poll() is None:
                    process.send_signal(signal.SIGINT)
                    try:
                        process.wait(timeout=30)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()
    founder = cli("wallet","create")
    with node_process("mine") as miner:
        env["SILT_GENESIS"] = rpc(url,"chain_getBlockHash",[0])
        funded = wait(lambda: (s if (s:=cli("status"))["account"]["freeGrains"] >= 200_000_000 else None),miner)
        receipt = cli("bond","0.15","--mined")
        assert receipt["state"] == "mined" and receipt["bond_grains"] == 150_000_000
        election = wait(lambda: (s if (s:=cli("election"))["anchor"] else None),miner)
        assert bytes(election["committee"][0][0]).hex() != founder["account"]
    with node_process("mine","--as-validator","--election-anchor",election["anchor"]) as combined:
        handoff = wait(lambda: (s if (s:=cli("status"))["phase"] == "PoS" else None),combined)
    with node_process("validate","--election-anchor",election["anchor"]) as validator:
        final = wait(lambda: (s if (s:=cli("status"))["finalized"]["height"] > handoff["finalized"]["height"]
                              and s["signing"]["observed"] else None),validator)
        assert set(final["signing"]["phases"]) == {"prepare","commit"}
    report.update(passed=True,genesis=env["SILT_GENESIS"],commands=[{"command":"mine"},{"command":"validate"}],
                  checks={"freeMinedGrains":funded["account"]["freeGrains"],"bondHeight":receipt["height"],
                          "separateSessionKey":True,"anchor":election["anchor"],"combinedHead":handoff["finalized"],
                          "restartedValidatorHead":final["finalized"],"signatures":final["signing"]["phases"]})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--node-bin",type=Path,default=ROOT/".runs/siltcli/bin/silt-sdk-node")
    parser.add_argument("--wasm",type=Path)
    parser.add_argument("--image",default="silt-runtime-payee:upgrade")
    args = parser.parse_args()
    report = {"scenario":"nodes","passed":False,"commands":[]}
    try:
        with tempfile.TemporaryDirectory(prefix="silt-check-nodes-") as tmp:
            home = Path(tmp).resolve()
            wasm = args.wasm
            if wasm is None:
                wasm = home/"runtime.wasm"
                with wasm.open("wb") as out:
                    subprocess.run(["docker","run","--pull=never","--rm","--network","none",args.image,
                                    "cat","/usr/local/share/silt/runtime.wasm"],stdout=out,check=True)
            exercise(home,args.node_bin.resolve(),wasm.resolve(),report)
    except BaseException:
        report["passed"] = False
        raise
    finally:
        save_report(RESULTS/"nodes.json",report)
    print("Native mining and validator restart passed.",flush=True)
