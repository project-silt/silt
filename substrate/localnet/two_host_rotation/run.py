"""Move a disposable v37 observer to a second Linux kernel and rotate both mTLS identities."""

import argparse
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
LOCAL = HERE.parent
ROOT = LOCAL.parents[1]
sys.path[:0] = [str(LOCAL), str(ROOT / "substrate/clients")]
from sdk_docker import docker  # noqa: E402
from sdk_wallet import extrinsic_bytes, require  # noqa: E402
from private_launcher_tls import SUITE  # noqa: E402
from signature_rehearsal.run import verify_checkpoint  # noqa: E402


def wait(label, operation, timeout=100):
    end = time.monotonic() + timeout
    error = None
    while time.monotonic() < end:
        try:
            result = operation()
            if result:
                return result
        except (OSError, RuntimeError, ValueError, KeyError) as exc:
            error = str(exc)
        time.sleep(0.35)
    raise RuntimeError(f"timed out waiting for {label}: {error}")


def save(path, value):
    temp = path.with_suffix(".new")
    temp.write_text(json.dumps(value, indent=2) + "\n")
    temp.replace(path)


class Observer:
    def __init__(self, shared, genesis):
        self.shared, self.genesis = shared, genesis
        self.number = 0

    def command(self, op, **args):
        self.number += 1
        save(self.shared / "request.json", dict(id=self.number, op=op, **args))

        def read():
            if (self.shared / "failure.log").is_file():
                raise AssertionError((self.shared / "failure.log").read_text())
            path = self.shared / "reply.json"
            if path.exists():
                result = json.loads(path.read_bytes())
                if result["id"] == self.number:
                    return result

        result = wait(op, read, 45)
        if "error" in result:
            raise RuntimeError(result["error"])
        return result["value"]

    def call(self, method, *params):
        return self.command("rpc", method=method, params=list(params))

    def probe(self, client, pin, suite="hybrid", rejected=()):
        result = self.command("probe", client=client, pin=pin, suite=suite, wait_for_alert=bool(rejected))
        transcript = result["transcript"]
        if rejected:
            reasons = [s for s in rejected if s in transcript.lower()]
            require(result["exit"] and reasons, f"unexpected TLS refusal: {transcript}")
            return reasons[0]
        require(
            result["exit"] == 0
            and all(
                s in transcript
                for s in (
                    "TLSv1.3",
                    "Signature type: mldsa65",
                    "Negotiated TLS1.3 group: X25519MLKEM768",
                    "Verification: OK",
                )
            ),
            f"missing negotiated TLS properties: {transcript}",
        )
        return transcript.strip()


def seed_rpc(container, method, *params):
    query = json.dumps(dict(id=1, jsonrpc="2.0", method=method, params=params))
    script = """import json,sys,urllib.request
req=urllib.request.Request('http://127.0.0.1:9944/',sys.argv[1].encode(),{'Content-Type':'application/json'})
print(json.dumps(json.load(urllib.request.urlopen(req,timeout=5))['result']))"""
    return json.loads(docker("exec", container, "python3", "-c", script, query))


def receipt_at(guest, seed, target, elected, temp):
    def exact():
        tip = guest.call("chain_getFinalizedHead")
        height = int(guest.call("chain_getHeader", tip)["number"], 16)
        return height >= target

    wait(f"guest finality at {target}", exact, 180)
    block = guest.call("chain_getBlockHash", target)
    require(block == seed_rpc(seed, "chain_getBlockHash", target), "hosts disagree about block")
    header = guest.call("chain_getHeader", block)
    require(header == seed_rpc(seed, "chain_getHeader", block), "hosts disagree about state root")
    body = guest.call("chain_getBlock", block)
    caller = guest
    proofdir = temp / f"proof-{target}"
    proofdir.mkdir()
    votes = verify_checkpoint(caller, target, block, body, proofdir)
    require(
        all(
            set(votes[phase]) <= elected and len(votes[phase]) >= 3 and set(votes[phase].values()) == {65}
            for phase in ("prepare", "commit")
        ),
        "unexpected finality voters",
    )
    (wire,) = [
        extrinsic_bytes(v) for engine, v in body["justifications"] if extrinsic_bytes(engine) == b"SILT"
    ]
    return dict(
        height=target,
        block=block,
        stateRoot=header["stateRoot"],
        certificateSha256=hashlib.sha256(wire).hexdigest(),
        prepare=votes["prepare"],
        commit=votes["commit"],
    )


def exercise(home, network, output):
    from machine import boot_guest

    state = json.loads((network / "network.json").read_bytes())
    require(
        state["ready"]
        and state["transport"] == "pq-tls-v1"
        and state["chain_id"].startswith("silt_private_"),
        "expected a disposable private launcher",
    )
    nodes = state["nodes"]
    seed, observer = (nodes[x]["container"] for x in ("v1", "observer"))
    require(seed_rpc(seed, "chain_getBlockHash", 0) == state["genesis"], "wrong local chain")
    runtime = seed_rpc(seed, "state_getRuntimeVersion")
    runtime_code = seed_rpc(seed, "state_getStorageHash", "0x3a636f6465", state["genesis"])
    require((runtime["specName"], runtime["specVersion"]) == ("silt-pq", 37), "v37 expected")
    raw = network / "chain.json"
    require(hashlib.sha256(raw.read_bytes()).hexdigest() == state["raw_sha256"], "raw genesis spec mismatch")
    shared = home / "shared"
    shared.mkdir(mode=0o700, parents=True, exist_ok=True)
    shutil.copyfile(raw, shared / "chain.json")
    shutil.copyfile(LOCAL / "private_launcher_tls.py", shared / "private_launcher_tls.py")
    save(shared / "peer.json", dict(peer=nodes["v1"]["peer_id"], anchor=state["anchor"]))
    cname = "silt-rotation-" + secrets.token_hex(7)
    generation = home / "issued"
    generation.mkdir(mode=0o700)
    gateway = state["transport_image"]
    docker(
        "run",
        "--rm",
        "--network",
        "none",
        "--pull=never",
        "--user",
        f"{os.getuid()}:{os.getgid()}",
        "-v",
        f"{generation}:/keys",
        "-v",
        f"{LOCAL / 'private_launcher_tls.py'}:/opt/leaf.py:ro",
        gateway,
        "python3",
        "-c",
        "import sys;sys.path.insert(0,'/opt');from pathlib import Path;from leaf import leaf;\nfor n in (0,1):\n p=Path('/keys')/str(n);p.mkdir();leaf(p,'peer','v1')",
    )
    for n in (0, 1):
        shutil.copyfile(generation / str(n) / "peer.crt", shared / f"server{n}.crt")
    active = home / "active"
    active.mkdir(mode=0o700)
    (active / "gateway.cfg").write_text(f"""global
    maxconn 64
defaults
    mode tcp
    timeout connect 4s
    timeout client 1h
    timeout server 1h
listen enrolled_observer
    bind :30334 ssl crt /id/identity.pem ca-file /id/client.crt verify required {SUITE} client-sigalgs mldsa65
    server seed /link/in.sock
""")

    def install(server, client):
        for source, target in (
            (generation / str(server) / "peer.pem", "identity.pem"),
            (shared / f"client{client}.crt", "client.crt"),
        ):
            staged = active / (target + ".new")
            shutil.copyfile(source, staged)
            staged.replace(active / target)

    # The extra listener accepts only the newly enrolled observer certificate.
    # Start idle to reserve the same Docker-published loopback port throughout rotation.
    with ExitStack() as stack:
        docker(
            "run",
            "-d",
            "--name",
            cname,
            "--pull=never",
            "--network",
            state["docker_network"],
            "-p",
            "127.0.0.1::30334",
            "--read-only",
            "--cap-drop",
            "ALL",
            "-v",
            f"{active}:/id:ro",
            "-v",
            f"{seed}-link:/link:ro",
            gateway,
            "sleep",
            "infinity",
        )
        stack.callback(docker, "rm", "-f", cname)
        port = int(docker("port", cname, "30334/tcp").split(":")[-1])
        # Keep an existing native peer ID. No elected signing keys or chain database are copied.
        key = "/silt/chain/chains/" + state["chain_id"] + "/network/secret_ed25519"
        docker("cp", observer + ":" + key, str(shared / "native.key"))
        (shared / "native.key").chmod(0o600)

        def launcher(cmd):
            subprocess.run(
                [ROOT / "silt-testnet", cmd, "observer", "--yes"],
                check=True,
                env=dict(os.environ, SILT_TESTNET_HOME=str(network)),
                stdout=subprocess.DEVNULL,
                timeout=160,
            )

        stack.callback(launcher, "start")
        launcher("stop")
        stack.enter_context(boot_guest(home, state["image"], gateway, port))
        # Publish the guest entry point last, after it has a complete config.
        staged = shared / "guest.py.tmp"
        shutil.copyfile(HERE / "guest.py", staged)
        staged.replace(shared / "guest.py")

        def enrolled():
            if (shared / "failure.log").exists():
                raise AssertionError((shared / "failure.log").read_text())
            return (shared / "ready.json").is_file()

        wait("guest identity enrollment", enrolled, 60)
        machine = json.loads((shared / "ready.json").read_bytes())
        origin_boot = docker("exec", seed, "cat", "/proc/sys/kernel/random/boot_id")
        node_binary = docker("exec", seed, "sha256sum", "/usr/local/bin/silt-sdk-node").split()[0]
        interfaces = machine["networkInterfaces"]
        require(
            machine["bootId"] != origin_boot
            and machine["nodeSha256"] == node_binary
            and not machine["routes"]
            and interfaces["lo"]["flags"] & 1
            and all(
                not (info["flags"] & 1) and not info["hardware"]
                for name, info in interfaces.items()
                if name != "lo"
            ),
            f"unexpected OS isolation or node binary: {machine}",
        )
        guest = Observer(shared, state["genesis"])
        elected = {nodes[k]["account"] for k in ("v1", "v2", "v3", "v4")}

        def activate(server, client, first=False):
            if not first:
                # Kill the old TLS process and its live sessions. Keep Docker's
                # published port fixed so every test dials the same endpoint.
                docker(
                    "exec",
                    cname,
                    "python3",
                    "-c",
                    """import os, signal, time
from pathlib import Path
process, = [p for p in Path('/proc').glob('[0-9]*') if (p/'comm').read_text().strip() == 'haproxy']
os.kill(int(process.name), signal.SIGTERM)
for _ in range(100):
    if not process.exists() or (process/'stat').read_text().split()[2] == 'Z':
        break
    time.sleep(.05)
else:
    raise RuntimeError('retired gateway still running')
""",
                )
            install(server, client)
            docker("exec", cname, "haproxy", "-c", "-f", "/id/gateway.cfg")
            docker("exec", "-d", cname, "haproxy", "-db", "-f", "/id/gateway.cfg")
            wait("replacement listener accepting its enrolled pair", lambda: guest.probe(client, server), 25)

        def height(node=seed):
            return int(
                seed_rpc(node, "chain_getHeader", seed_rpc(node, "chain_getFinalizedHead"))["number"], 16
            )

        def verify_link(client, pin):
            print(f"Checking certificate generations client={client}, server={pin}", flush=True)
            transcript = guest.probe(client, pin)
            node_pid = guest.command("connect", client=client, pin=pin)
            target = height() + 1
            receipt = receipt_at(guest, seed, target, elected, home)
            require(
                guest.call("system_localPeerId") == nodes["observer"]["peer_id"]
                and [row["peerId"] for row in guest.call("system_peers")] == [nodes["v1"]["peer_id"]],
                "unexpected observer or seed",
            )
            return dict(server=pin, client=client, observerPid=node_pid, tls=transcript, finality=receipt)

        def stalled():
            wait("old peer disconnected", lambda: not guest.call("system_peers"))

            def at():
                block = guest.call("chain_getFinalizedHead")
                return int(guest.call("chain_getHeader", block)["number"], 16), block

            initial = at()
            before = height()
            wait(
                "seed advancing while old identity is refused",
                lambda: height() >= max(before, initial[0]) + 2,
            )
            require(at() == initial, "observer advanced with retired trust")
            return dict(
                guestFinalized=initial[0], guestBlock=initial[1], seedBefore=before, seedAfter=height()
            )

        activate(0, 0, True)
        before = verify_link(0, 0)
        require(
            guest.call("chain_getBlockHash", 0) == state["genesis"]
            and guest.call("state_getRuntimeVersion")["specVersion"] == 37,
            "different guest genesis or runtime",
        )
        controls = dict(
            classicalGroup=guest.probe(0, 0, "classical-group", ("handshake failure",)),
            classicalSignature=guest.probe(0, 0, "classical-signature", ("handshake failure",)),
            missingClient=guest.probe(None, 0, rejected=("certificate required",)),
        )
        activate(1, 0)
        controls["staleServerPin"] = guest.probe(
            0, 0, rejected=("self-signed certificate", "certificate verify failed")
        )
        server_cut = stalled()
        server_change = verify_link(0, 1)
        activate(1, 1)
        controls["retiredClient"] = guest.probe(
            0, 1, rejected=("unknown ca", "certificate required", "bad certificate")
        )
        client_cut = stalled()
        final = verify_link(1, 1)
        require(
            before["observerPid"] == server_change["observerPid"] == final["observerPid"],
            "native observer restarted across rotations",
        )
        controls["oldServerAfterBoth"] = guest.probe(
            1, 0, rejected=("self-signed certificate", "certificate verify failed")
        )
        pins = {
            name: [hashlib.sha256((shared / f"{name}{i}.crt").read_bytes()).hexdigest() for i in (0, 1)]
            for name in ("server", "client")
        }
        require(len(set(pins["server"] + pins["client"])) == 4, "expected independent replacement keys")
        guest.command("stop")
        evidence = dict(
            scope="Two Linux OS boots on one Mac; fixed private observer route, hard-cut pin replacement.",
            genesis=state["genesis"],
            runtime=runtime["specVersion"],
            runtimeCode=runtime_code,
            specSha256=state["raw_sha256"],
            operatorImage=state["image"],
            gatewayImage=gateway,
            originBootId=origin_boot,
            observerHost=machine,
            seedPeer=nodes["v1"]["peer_id"],
            observerPeer=nodes["observer"]["peer_id"],
            pinsPemSha256=pins,
            negotiated="TLS 1.3 / X25519MLKEM768 / ML-DSA-65",
            before=before,
            afterServerRotation=server_change,
            afterClientRotation=final,
            serverCut=server_cut,
            clientCut=client_cut,
            rejected=controls,
        )
    save(output, evidence)
    print(
        "Verified two OS kernels, both certificate rotations, and matching finalized chain data.", flush=True
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument(
        "--network",
        required=True,
        type=Path,
        help="disposable v37 launcher home; its observer is stopped and restored",
    )
    p.add_argument("--output", required=True, type=Path)
    args = p.parse_args()
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="silt-two-host-") as work:
        exercise(Path(work).resolve(), args.network.resolve(), args.output.resolve())
