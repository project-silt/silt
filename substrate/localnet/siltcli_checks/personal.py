"""Verify the personal launcher's maintenance verbs with retained chain and wallet state."""
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile

from common import CLI, RESULTS, command_path, save_report
from personal_rehearsal import wait_for


def exercise(home, report):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        port = sock.getsockname()[1]
    env = {k:v for k,v in os.environ.items() if not k.startswith("SILT")}
    env.update(SILT_LOCALNET_HOME=str(home), SILT_LOCALNET_PORT=str(port))
    def cli(*words):
        result = subprocess.run([CLI,"localnet",*words],env=env,text=True,capture_output=True,timeout=180)
        if result.returncode:
            raise RuntimeError(f"localnet {words[0]} failed: {result.stderr}")
        report["commands"].append({"command":"localnet " + command_path(words)})
        return result.stdout.strip()
    def status():
        return json.loads(cli("status","--json"))
    name = cli("container")
    assert name == "silt-personal-" + hashlib.sha256(os.fsencode(home)).hexdigest()[:12]
    try:
        assert json.loads(cli("wallet","--json")) == []
        cli("up")
        boot = status()
        assert boot["phase"] == "PoW" and boot["best"]["height"] == 0
        wallet = json.loads(cli("wallet","create","--unencrypted","--json"))
        cli("mine","--to",wallet["address"],"--until","3")
        mined = wait_for(status,lambda r:r["best"]["height"] == 3,"mine until three")
        cli("pause")
        assert json.loads((home/"localnet.json").read_text())["mode"] == "observer" and status()["best"] == mined["best"]
        from_passthrough = json.loads(cli("cli","--","--json","wallet","show"))
        assert from_passthrough["address"] == wallet["address"]
        cli("mine")
        receipt = json.loads(cli("bond","0.15","--json"))
        assert receipt["state"] == "mined"
        anchor = wait_for(lambda:json.loads(cli("election","--json")),lambda m:m.get("anchor"),"election")["anchor"]
        cli("validate")
        pos = wait_for(status,lambda r:r["phase"]=="PoS" and r["signing"]["observed"],"validator signature")
        cli("stop")
        assert json.loads(cli("wallet","show","--json"))["address"] == wallet["address"]
        cli("up")
        resumed = wait_for(status,lambda r:r["finalized"]["height"] > pos["finalized"]["height"],"resumed signer")
        assert resumed["genesis"] == boot["genesis"]
        report.update(passed=True,genesis=boot["genesis"],checks={"stoppedMiningAt":3,"observerRetainedHash":mined["best"]["hash"],
                      "anchor":anchor,"signingBeforeRestart":pos["finalized"],"signingAfterRestart":resumed["finalized"]})
    finally:
        owner = subprocess.run(["docker","inspect","--format",'{{index .Config.Labels "org.silt.personal.home"}}',name],
                               capture_output=True,text=True)
        if owner.returncode == 0:
            assert owner.stdout.strip() == str(home)
            subprocess.run(["docker","stop","--time","45",name],check=True,stdout=subprocess.DEVNULL)
            subprocess.run(["docker","rm",name],check=True,stdout=subprocess.DEVNULL)


if __name__ == "__main__":
    report = {"scenario":"personal","passed":False,"commands":[]}
    try:
        with tempfile.TemporaryDirectory(prefix="silt-check-personal-") as tmp:
            exercise(Path(tmp).resolve(),report)
    except BaseException:
        report["passed"] = False
        raise
    finally:
        save_report(RESULTS/"personal.json",report)
    print("Personal practice network maintenance passed.")
