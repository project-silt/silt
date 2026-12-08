"""Crash a private signer process with an open slot and replace its primary disk in another local OS host."""

import argparse
import base64
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import secrets
import subprocess
import tempfile


def rehearse(binary, host_signer, *, founding=None):
    with (
        tempfile.TemporaryDirectory(prefix="silt-standby-") as directory,
        ExitStack() as cleanup,
    ):
        root = Path(directory)
        for name in (
            "keys",
            "other-fixtures",
            "primary",
            "standby",
            "witness",
            "missing",
        ):
            (root / name).mkdir(mode=0o700)
        if founding:
            anchor, seed, candidate = founding
            identity = "founder"
            if anchor["threshold"] != 1 or set(anchor["publicKeys"]) != {identity}:
                raise ValueError("the recovery fixture requires a singleton founding roster")
            (root / "keys" / identity).write_bytes(seed.read_bytes())
            (root / "keys" / identity).chmod(0o600)
            first = dict(op="start", height=candidate["height"], parent=anchor["terminal"],
                         value=candidate["hash"][2:], collectCertificate=True,
                         header=base64.b64encode(bytes.fromhex(candidate["header"][2:])).decode())
        else:
            identity = "v0"
            keys = {}
            for i in range(4):
                path = root / ("keys" if i == 0 else "other-fixtures") / f"v{i}"
                keys[f"v{i}"] = json.loads(subprocess.check_output(
                    [host_signer, "-handoff-new-seed", path]
                ))["publicKey"]
            anchor = dict(genesis="11" * 32, terminal="22" * 32, threshold=3, publicKeys=keys)
            first = dict(op="start", height=400001, parent=anchor["terminal"], value="33" * 32)
        (root / "keys/anchor").write_text(json.dumps(anchor))
        token = secrets.token_hex(5)

        def launch(label, state, volume, pin=None):
            name = "silt-standby-" + token + "-" + label
            proc = subprocess.Popen(
                [
                    "docker",
                    "run",
                    "-i",
                    "--rm",
                    "--pull=never",
                    "--network",
                    "none",
                    "--name",
                    name,
                    "--cap-drop=ALL",
                    "--read-only",
                    "-v",
                    f"{root / 'keys'}:/config:ro",
                    "-v",
                    f"{binary}:/bin/signer:ro",
                    "-v",
                    f"{root / state}:/state",
                    "-v",
                    f"{root / volume}:/witness",
                    "python:3.12-slim-bookworm",
                    "/bin/signer",
                    "-handoff-config",
                    "/config/anchor",
                    "-handoff-id",
                    identity,
                    "-handoff-seed",
                    "/config/" + identity,
                    "-handoff-state",
                    "/state/journal",
                    "-handoff-witness-dir",
                    "/witness",
                    *(["-handoff-existing-witness", pin] if pin else []),
                ],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            cleanup.callback(
                subprocess.run, ["docker", "rm", "-f", name], capture_output=True
            )
            return name, proc

        def send(proc, item):
            proc.stdin.write(json.dumps(item) + "\n")
            proc.stdin.flush()

        name, active = launch("old", "primary", "witness")
        assert json.loads(active.stdout.readline())["event"] == "ready"
        send(active, first)
        while json.loads(active.stdout.readline()).get("event") != "envelope":
            pass
        state = json.loads((root / "primary/journal").read_bytes())
        pin = state["witness"]
        _, duplicate = launch("concurrent", "standby", "witness", pin)
        _, error = duplicate.communicate(timeout=15)
        assert duplicate.returncode and "holds the witness" in error, error
        subprocess.run(["docker", "kill", name], check=True, capture_output=True)
        active.wait(timeout=15)
        _, lost = launch("missing", "standby", "missing", pin)
        _, error = lost.communicate(timeout=15)
        assert lost.returncode and "witness missing" in error, error
        _, standby = launch("replacement", "standby", "witness", pin)
        ready = json.loads(standby.stdout.readline())
        assert (
            ready["pending"] == first["value"]
            and ready["height"] == first["height"] - 1
        )
        send(standby, {**first, "value": "44" * 32})
        assert json.loads(standby.stdout.readline())["event"] == "error"
        send(standby, first)
        while json.loads(standby.stdout.readline()).get("event") != "envelope":
            pass
        cert = None
        if founding:
            for line in standby.stdout:
                event = json.loads(line)
                if event["event"] == "error":
                    raise RuntimeError(event)
                if event["event"] == "certificate":
                    cert = event["certificate"]
                    break
            if not cert or cert["value"] != first["value"] or cert["slot"] != first["height"]:
                raise RuntimeError("standby did not recover the founding certificate")
        standby.stdin.close()
        assert standby.wait(timeout=15) == 0
        return dict(
            scope="two local Linux container hosts, network disabled, one exclusive surviving witness",
            linuxSignerSha256=hashlib.sha256(binary.read_bytes()).hexdigest(),
            **({"certificate": cert} if cert else {}),
            restoredHeight=ready["height"],
            pendingHeight=first["height"],
            restoredPending=ready["pending"],
            concurrentOwnerRejected=True,
            missingWitnessRejected=True,
            conflictingRestartRejected=True,
            resumedOriginalVote=True,
        )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("host_signer", type=Path)
    p.add_argument("output", type=Path)
    args = p.parse_args()
    result = rehearse(args.binary.resolve(), args.host_signer.resolve())
    with args.output.open("x") as f:
        f.write(json.dumps(result, indent=2) + "\n")
