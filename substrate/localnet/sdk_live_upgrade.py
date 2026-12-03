"""Enact an approved release and compare independent Docker peers at finalized blocks."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "substrate/clients"))
from sdk_wallet import normalize_hash, require, rpc
from silt_cli_status import Scale

LABEL = "org.silt.upgrade-rehearsal.observer"
RELEASE = "/usr/local/share/silt/runtime.wasm"
SOURCE = "/usr/local/share/silt/pre-upgrade.wasm"


def docker(*args, binary=False):
    output = subprocess.check_output(["docker", *map(str, args)], timeout=180)
    return output if binary else output.decode().strip()


def head(url):
    block = rpc(url, "chain_getFinalizedHead", [])
    header = rpc(url, "chain_getHeader", [block])
    return int(header["number"], 16), block


def required_genesis(url, expected):
    require(rpc(url, "chain_getBlockHash", [0]) == normalize_hash(expected), "unexpected chain genesis")


def wait_height(url, goal, timeout=600):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if head(url)[0] >= goal:
            return
        time.sleep(0.5)
    raise TimeoutError(f"finalized height {goal} was not reached")


def record(data):
    if not data.flag():
        return None
    return dict(height=data.number(4), oldVersion=data.number(4), newVersion=data.number(4),
                codeHash="0x" + data.take(32).hex())


def status(url, block):
    data = Scale(rpc(url, "state_call", ["SiltUpgradeApi_status", "0x", block]))
    version = data.number(4)
    plan = None
    if data.flag():
        plan = dict(codeHash="0x" + data.take(32).hex(), version=data.number(4), earliestHeight=data.number(4))
    applied = record(data)
    data.finish()
    return dict(version=version, plan=plan, applied=applied)


def active_receipt(url, block):
    data = Scale(rpc(url, "state_call", ["SiltUpgradeAuditApi_active_receipt", "0x", block]))
    applied = record(data)
    data.finish()
    return applied


def code_sha(url, block):
    stored = rpc(url, "state_getStorage", ["0x3a636f6465", block])
    require(isinstance(stored, str) and stored.startswith("0x"), "runtime code missing")
    return hashlib.sha256(bytes.fromhex(stored[2:])).hexdigest()


def enact(a):
    required_genesis(a.rpc, a.genesis)
    n, before = head(a.rpc)
    previous = status(a.rpc, before)
    plan = previous["plan"]
    require(plan and n + 1 >= plan["earliestHeight"],
            "no unspent and eligible upgrade commitment")
    image = docker("image", "inspect", "--format", "{{.Id}}", a.image)
    run = ("run", "--rm", "--pull=never", "--network", "none", image)
    source_hash = docker(*run, "sha256sum", SOURCE).split()[0]
    target = docker(*run, "cat", RELEASE, binary=True)
    target_sha = hashlib.sha256(target).hexdigest()
    target_hash = "0x" + hashlib.blake2b(target, digest_size=32).hexdigest()
    require(code_sha(a.rpc, before) == source_hash and target_hash == plan["codeHash"]
            and plan["version"] > previous["version"] and target_sha != source_hash,
            "candidate or source differs from its published authorization")
    encoded = docker(*run, "silt-sdk-node", "encode-upgrade", "--runtime-wasm", RELEASE)
    wire = bytes.fromhex(encoded.removeprefix("0x"))
    tx = "0x" + hashlib.blake2b(wire, digest_size=32).hexdigest()
    require(encoded.startswith("0x") and wire.endswith(target), "unexpected encoded candidate")
    require(rpc(a.rpc, "author_submitExtrinsic", [encoded]) == tx, "upgrade extrinsic hash mismatch")
    # Follow finalized blocks from the last checkpoint; never broadcast twice on a slow inclusion.
    end = time.monotonic() + 240
    while time.monotonic() < end:
        height, block = head(a.rpc)
        if height > n:
            applied = status(a.rpc, block)["applied"]
            if applied and applied != previous["applied"]:
                break
        time.sleep(0.5)
    else:
        raise TimeoutError(f"upgrade {tx} has no finalized activation receipt")
    h = applied["height"]
    require(n < h <= height and applied == dict(height=h, oldVersion=previous["version"],
            newVersion=plan["version"], codeHash=target_hash), "incorrect activation")
    wait_height(a.rpc, h + 1)
    checkpoints = []
    for k in range(h-1, h+2):
        block = rpc(a.rpc, "chain_getBlockHash", [k])
        body = rpc(a.rpc, "chain_getBlock", [block])["block"]
        matches = body["extrinsics"].count(encoded)
        require(matches == int(k == h), f"incorrect upgrade inclusion at {k}")
        reg = rpc(a.rpc, "state_getRuntimeVersion", [block])
        observed = status(a.rpc, block)
        digest = code_sha(a.rpc, block)
        expected = previous if k < h else dict(version=plan["version"], plan=None, applied=applied)
        require(reg["specVersion"] == observed["version"] and observed == expected
                and digest == (source_hash if k < h else target_sha), "runtime or authorization history differs")
        if k >= h:
            require(active_receipt(a.rpc, block) == (applied if k > h else None),
                    "successor execution marker has the wrong activation boundary")
        checkpoints.append(dict(height=k, block=block, stateRoot=body["header"]["stateRoot"], version=reg["specVersion"],
                                wasmSha256=digest, matchingExtrinsics=matches, status=observed))
    # SCALE TransactionSource::External, the original extrinsic, then its reference hash.
    # This read-only runtime call compares exactly the same bytes at two finalized states.
    validity = {}
    for label, checkpoint in (("before", checkpoints[0]), ("after", checkpoints[2])):
        ref = checkpoint["block"]
        data = "0x02" + encoded[2:] + ref[2:]
        validity[label] = rpc(a.rpc, "state_call", ["TaggedTransactionQueue_validate_transaction", data, ref])
    replay_rejections = {"0x010000": "InvalidTransaction::Call", "0x010003": "InvalidTransaction::Stale"}
    require(validity["before"].startswith("0x00") and validity["after"] in replay_rejections,
            "expected an admissible upgrade before activation and a permanent rejection afterward")
    return dict(genesis=a.genesis, releaseImage=image, submittedAfterHeight=n, activationHeight=h,
                readOnlyValidityBefore="Valid", readOnlyValidityAfter=replay_rejections[validity["after"]],
                extrinsic=tx, encodedBytes=len(wire), checkpoints=checkpoints)


def start_observer(a):
    required_genesis(a.rpc, a.genesis)
    p = a.data.resolve()
    p.mkdir(parents=True, exist_ok=True)
    require(not any(p.iterdir()), "a cold observer requires a fresh data directory")
    spec = a.spec.resolve(strict=True)
    peer = rpc(a.rpc, "system_localPeerId", [])
    info = json.loads(docker("inspect", a.author))[0]["NetworkSettings"]["Networks"]
    ip = info[a.network]["IPAddress"]
    require(ip and peer.isalnum(), "peer address unavailable")
    name = "silt-market-observer-" + hashlib.sha256(str(p).encode()).hexdigest()[:12]
    image = docker("image", "inspect", "--format", "{{.Id}}", a.image)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        rpc_port = sock.getsockname()[1]
    endpoint = f"http://127.0.0.1:{rpc_port}"
    container = docker("run", "-d", "--pull=never", "--name", name, "--label", LABEL + "=" + str(p),
                       "--user", f"{os.getuid()}:{os.getgid()}", "--env", "HOME=/tmp",
                       "--network", a.network, "--publish", f"127.0.0.1:{rpc_port}:{rpc_port}",
                       "--mount", f"type=bind,src={p},dst=/data",
                       "--mount", f"type=bind,src={spec},dst=/chain.json,readonly", image,
                       "silt-sdk-node", "--chain", "/chain.json", "--base-path", "/data",
                       "--database", "paritydb", "--state-pruning", a.pruning, "--blocks-pruning", a.pruning,
                       "--sync", "full", "--listen-addr", "/ip4/0.0.0.0/tcp/30333", "--rpc-external",
                       "--rpc-port", rpc_port, "--rpc-cors", f"{endpoint},http://localhost:{rpc_port}",
                       "--rpc-methods", "safe", "--allow-private-ip",
                       "--reserved-nodes", f"/ip4/{ip}/tcp/30333/p2p/{peer}", "--reserved-only",
                       "--election-anchor", a.anchor, "--no-mdns", "--no-telemetry")
    try:
        require(docker("port", container, f"{rpc_port}/tcp") == f"127.0.0.1:{rpc_port}",
                "observer must bind to the selected loopback endpoint")
        deadline = time.monotonic() + 60
        while True:
            try:
                required_genesis(endpoint, a.genesis)
                break
            except OSError:
                if time.monotonic() >= deadline:
                    raise
                time.sleep(0.4)
        at = max(head(a.rpc)[0], int(a.anchor.split(":")[0]))
        wait_height(endpoint, at)
        agreed = rpc(endpoint, "chain_getBlockHash", [at])
        require(agreed == rpc(a.rpc, "chain_getBlockHash", [at]), "observer history differs at catch-up")
        return dict(container=name, rpc=endpoint, pruning=a.pruning, genesis=a.genesis,
                    caughtUpAt=at, block=agreed)
    except BaseException:
        docker("stop", "--time", "40", container)
        raise


def peer_check(a):
    required_genesis(a.rpc, a.genesis)
    activation = json.loads(a.activation.read_text())
    require(activation["genesis"] == a.genesis, "activation receipt belongs to another chain")
    wait_height(a.rpc, activation["activationHeight"] + 1)
    for checkpoint in activation["checkpoints"]:
        block = rpc(a.rpc, "chain_getBlockHash", [checkpoint["height"]])
        require(block == checkpoint["block"] and rpc(a.rpc, "chain_getHeader", [block])["stateRoot"]
                == checkpoint["stateRoot"] and code_sha(a.rpc, block) == checkpoint["wasmSha256"]
                and status(a.rpc, block) == checkpoint["status"], "observer has a different upgrade history")
    return dict(genesis=a.genesis, activationHeight=activation["activationHeight"],
                verifiedCheckpointHashes=[row["block"] for row in activation["checkpoints"]])


def stop_observer(connection, data):
    record = json.loads(connection.read_text())
    directory = str(data.resolve(strict=True))
    name = record["container"]
    expected = "silt-market-observer-" + hashlib.sha256(directory.encode()).hexdigest()[:12]
    require(name == expected, "observer name differs from its data directory")
    item = json.loads(docker("inspect", name))[0]
    require(item["Config"]["Labels"].get(LABEL) == directory and
            any(m["Destination"] == "/data" and str(Path(m["Source"]).resolve()) == directory
                for m in item["Mounts"]), "container belongs to another rehearsal")
    docker("stop", "--time", "45", name)
    docker("rm", name)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    sub = p.add_subparsers(dest="mode", required=True)
    activate = sub.add_parser("enact")
    activate.add_argument("--image", required=True)
    observer = sub.add_parser("observer")
    for field in ("network", "author", "image", "anchor"):
        observer.add_argument("--" + field, required=True)
    for field in ("data", "spec"):
        observer.add_argument("--" + field, type=Path, required=True)
    observer.add_argument("--pruning", choices=("256", "archive"), required=True)
    verify = sub.add_parser("check-peer")
    verify.add_argument("--activation", required=True, type=Path)
    stop = sub.add_parser("stop-observer")
    stop.add_argument("--connection", type=Path, required=True)
    stop.add_argument("--data", type=Path, required=True)
    for parser in (activate, observer, verify):
        parser.add_argument("--genesis", required=True)
        parser.add_argument("--rpc", required=True)
        parser.add_argument("--output", type=Path, required=True)
    a = p.parse_args()
    if a.mode == "stop-observer":
        stop_observer(a.connection, a.data)
        return
    require(not a.output.exists() and a.output.parent.is_dir(), "select a fresh report path")
    report = {"enact": enact, "observer": start_observer, "check-peer": peer_check}[a.mode](a)
    with a.output.open("x") as f:
        json.dump(report, f, indent=2)
        f.write("\n")
    print(json.dumps({k: v for k, v in report.items() if k != "checkpoints"}), flush=True)


if __name__ == "__main__":
    main()
