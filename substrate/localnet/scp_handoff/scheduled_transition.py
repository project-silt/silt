"""Rehearse one pinned founding roster followed by its preauthorized successor at 400002."""

import argparse
import base64
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

from ballot_mesh import mesh


def compact(n):
    if n < 64:
        return bytes([n << 2])
    if n < 16384:
        return ((n << 2) | 1).to_bytes(2, "little")
    if n < 1 << 30:
        return ((n << 2) | 2).to_bytes(4, "little")
    return b"\x03" + n.to_bytes(4, "little")


def header_candidate(h):
    def raw(v):
        return bytes.fromhex(v.removeprefix("0x"))

    height = int(h["number"], 16)
    logs = [raw(log) for log in h["digest"]["logs"]]
    data = (
        raw(h["parentHash"])
        + compact(height)
        + raw(h["stateRoot"])
        + raw(h["extrinsicsRoot"])
        + compact(len(logs))
        + b"".join(logs)
    )
    return dict(
        height=height,
        parent=raw(h["parentHash"]).hex(),
        value=hashlib.blake2b(data, digest_size=32).hexdigest(),
        header=base64.b64encode(data).decode(),
    )


class Peer:
    def __init__(self, opts, name, state):
        self.child = subprocess.Popen(
            [
                opts.host_binary,
                "-handoff-config",
                opts.anchor,
                "-handoff-id",
                name,
                "-handoff-seed",
                opts.seeds / name,
                "-handoff-state",
                state,
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        )
        self.result("ready")

    def send(self, data):
        self.child.stdin.write(json.dumps(data) + "\n")
        self.child.stdin.flush()

    def result(self, wanted):
        for line in self.child.stdout:
            event = json.loads(line)
            if event["event"] == wanted:
                return event
            if event["event"] == "error":
                raise ValueError(event["error"])
        raise ValueError("signer exited")

    def close(self):
        self.child.stdin.close()
        self.child.wait(timeout=5)
        if self.child.returncode:
            raise ValueError("signer error")


def run(opts, work):
    a = json.loads(opts.anchor.read_bytes())
    if (
        a["threshold"] != 1
        or len(a["publicKeys"]) != 1
        or a["successor"]["startHeight"] != 400002
    ):
        raise ValueError("expected one founding key followed by an explicit successor")
    (founder,) = a["publicKeys"]
    headers = json.loads(opts.headers.read_bytes())
    first, second = map(header_candidate, headers)
    if (
        first["height"] != 400001
        or second["height"] != 400002
        or first["parent"] != a["terminal"]
        or second["parent"] != first["value"]
    ):
        raise ValueError("headers do not extend this terminal root")
    successor = next(n for n in a["successor"]["publicKeys"] if n != founder)
    controls = {}
    peer = Peer(opts, founder, work / "founder-state")
    try:
        peer.send(dict(op="start", **first))
        for _ in range(100):
            event = peer.result("envelope")
            if event["phase"] == "externalize":
                break
        else:
            raise ValueError("founder did not externalize")
        old = dict(
            slot=first["height"], value=first["value"], envelopes=[event["envelope"]]
        )
        peer.send(dict(op="advance", certificate=old))
        peer.result("advanced")
        if founder not in a["successor"]["publicKeys"]:
            peer.send(dict(op="start", **second))
            controls["retiredFounderVote"] = peer.result("error")["error"]
    finally:
        peer.close()
    observer = Peer(opts, successor, work / "joining-validator")
    try:
        observer.send(dict(op="start", **first))
        controls["successorTooEarly"] = observer.result("error")["error"]
        observer.send(dict(op="start", **second))
        controls["successorWithoutCheckpoint"] = observer.result("error")["error"]
        broken = dict(old, envelopes=[])
        observer.send(dict(op="observe", header=first["header"], certificate=broken))
        controls["missingOldVote"] = observer.result("error")["error"]
        observer.send(dict(op="observe", header=second["header"], certificate=old))
        controls["replacedOldHeader"] = observer.result("error")["error"]
        observer.send(dict(op="observe", header=first["header"], certificate=old))
        observer.result("observed")
    finally:
        observer.close()
    opts.prior_checkpoints = work / "prior.json"
    opts.prior_checkpoints.write_text(
        json.dumps([dict(header=first["header"], certificate=old)])
    )
    opts.candidates = work / "candidates.json"
    opts.candidates.write_text(json.dumps([second]))
    answer = mesh(opts, work)
    new = answer["certificates"][0]
    observer = Peer(opts, successor, work / "joining-validator")
    try:
        for what, cert in [
            (
                "staleFounderAtHandoff",
                dict(
                    slot=second["height"],
                    value=second["value"],
                    envelopes=old["envelopes"],
                ),
            ),
            ("belowSuccessorThreshold", dict(new, envelopes=new["envelopes"][:-1])),
        ]:
            observer.send(dict(op="observe", header=second["header"], certificate=cert))
            controls[what] = observer.result("error")["error"]
        observer.send(dict(op="observe", header=second["header"], certificate=new))
        observer.result("observed")
    finally:
        observer.close()
    return dict(
        **answer,
        headers=headers,
        controls=controls,
        commitment=json.loads(
            subprocess.check_output(
                [opts.host_binary, "-handoff-commitment", opts.anchor]
            )
        ),
        headerSource=opts.header_source,
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("host-binary", "binary", "anchor", "seeds", "headers", "output"):
        p.add_argument("--" + name, type=Path, required=True)
    p.add_argument("--header-source", required=True)
    p.add_argument("--gateway", default="silt-test:transport")
    p.add_argument("--app", default="python:3.12-slim-bookworm")
    p.add_argument("--offline", nargs="*", default=[])
    opts = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-planned-transition-") as wd:
        r = run(opts, Path(wd))
    opts.output.write_text(json.dumps(r, indent=2) + "\n")
