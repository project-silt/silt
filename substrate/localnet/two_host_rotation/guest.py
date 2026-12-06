"""Guest side of the local two-kernel test. Only encrypted peer bytes enter vsock."""

import contextlib
import fcntl
import hashlib
import json
import os
from pathlib import Path
import select
import socket
import socketserver
import struct
import subprocess
import sys
import threading
import time
import traceback
from urllib.request import Request, urlopen

from private_launcher_tls import leaf, SUITE


CONTROL = Path("/control")
STATE = Path("/observer")
SERVER = "v1.silt-private.test"
PORT = 30881


def write(name, data):
    path = CONTROL / name
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(data))
    temporary.replace(path)


class Wire(socketserver.BaseRequestHandler):
    def handle(self):
        carrier = isinstance(self.server, socketserver.UnixStreamServer)
        family = socket.AF_VSOCK if carrier else socket.AF_UNIX
        with socket.socket(family, socket.SOCK_STREAM) as uplink:
            uplink.connect((socket.VMADDR_CID_HOST, 30334) if carrier else str(STATE / "ciphertext.sock"))
            streams = {uplink: self.request, self.request: uplink}
            while streams:
                readable, _, _ = select.select(list(streams), [], [])
                for source in readable:
                    data = source.recv(65536)
                    if data:
                        streams[source].sendall(data)
                    else:
                        with contextlib.suppress(OSError):
                            streams[source].shutdown(socket.SHUT_WR)
                        del streams[source]


def rpc(method, *params):
    req = Request(
        "http://127.0.0.1:9944/",
        json.dumps(dict(id=1, jsonrpc="2.0", method=method, params=params)).encode(),
        {"Content-Type": "application/json"},
    )
    with urlopen(req, timeout=6) as reply:
        return json.load(reply)["result"]


def spawn(args, log):
    with (STATE / log).open("ab") as out:
        return subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=out, stderr=out)


def stop(process):
    if process and process.poll() is None:
        process.terminate()
        process.wait(timeout=25)


def probe(args):
    pin, client, suite = args["pin"], args.get("client"), args["suite"]
    cmd = [
        "openssl",
        "s_client",
        "-brief",
        "-tls1_3",
        "-connect",
        f"127.0.0.1:{PORT}",
        "-verify_hostname",
        SERVER,
        "-servername",
        SERVER,
        "-CAfile",
        f"/control/server{pin}.crt",
        "-verify_return_error",
        "-groups",
        "X25519" if suite == "classical-group" else "X25519MLKEM768",
        "-sigalgs",
        "ecdsa_secp256r1_sha256" if suite == "classical-signature" else "mldsa65",
    ]
    if client is not None:
        identity = f"/observer/key{client}/peer.pem"
        cmd += ["-cert", identity, "-key", identity]
    # A TLS 1.3 client must read the server's alert after offering its certificate.
    if args["wait_for_alert"]:
        cmd.append("-ign_eof")
    proc = subprocess.run(cmd, input="", text=True, capture_output=True, timeout=10)
    return dict(exit=proc.returncode, transcript=(proc.stderr + proc.stdout)[:4000])


def main():
    os.umask(0o077)
    STATE.mkdir(exist_ok=True)
    # As in the shipped launcher, keep the native node in a fresh loopback
    # namespace. The outer carrier can only forward to a single TLS listener.
    transport = spawn([sys.executable, __file__, "--carrier"], "carrier.log")
    os.unshare(os.CLONE_NEWNET | os.CLONE_NEWNS)
    subprocess.run(["mount", "--make-rprivate", "/"], check=True)
    subprocess.run(["mount", "-t", "sysfs", "sysfs", "/sys"], check=True)
    # litep2p requires a syntactically valid resolver even when every
    # reserved peer is an IP literal and the namespace has no external route.
    Path("/etc/resolv.conf").write_text("nameserver 127.0.0.1\n")
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as ctl:
        fcntl.ioctl(ctl, 0x8914, struct.pack("16sH22x", b"lo", 9))
    for generation in (0, 1):
        folder = STATE / f"key{generation}"
        folder.mkdir(exist_ok=True)
        leaf(folder, "peer", "observer")
        (CONTROL / f"client{generation}.crt").write_bytes((folder / "peer.crt").read_bytes())
    net = socketserver.ThreadingTCPServer(("127.0.0.1", PORT), Wire)
    net.daemon_threads = True
    threading.Thread(target=net.serve_forever, daemon=True).start()
    spec = json.loads((CONTROL / "peer.json").read_text())
    node_args = [
        "silt-sdk-node",
        "--chain",
        "/control/chain.json",
        "--database",
        "paritydb",
        "--base-path",
        "/observer/db",
        "--node-key-file",
        "/control/native.key",
        "--no-telemetry",
        "--no-mdns",
        "--no-prometheus",
        "--reserved-only",
        "--listen-addr",
        "/ip4/127.0.0.1/tcp/30333",
        "--reserved-nodes",
        "/ip4/127.0.0.1/tcp/30335/p2p/" + spec["peer"],
        "--election-anchor",
        spec["anchor"],
        "--allow-private-ip",
        "--sync",
        "full",
    ]
    manifest = dict(
        bootId=Path("/proc/sys/kernel/random/boot_id").read_text().strip(),
        kernel=os.uname().release,
        networkInterfaces={
            d.name: dict(flags=int((d / "flags").read_text(), 16), hardware=(d / "device").exists())
            for d in Path("/sys/class/net").iterdir()
            if d.is_dir()
        },
        routes=Path("/proc/net/route").read_text().splitlines()[1:],
        nodeSha256=hashlib.sha256(Path("/usr/local/bin/silt-sdk-node").read_bytes()).hexdigest(),
    )
    write("ready.json", manifest)
    node = gateway = None
    previous = None
    try:
        while True:
            request_file = CONTROL / "request.json"
            try:
                job = json.loads(request_file.read_bytes())
            except (FileNotFoundError, json.JSONDecodeError):
                time.sleep(0.1)
                continue
            if previous == job["id"]:
                time.sleep(0.1)
                continue
            previous = job["id"]
            try:
                op = job["op"]
                if op == "connect":
                    local_id, remote_id = (int(job[key]) for key in ("client", "pin"))
                    if {local_id, remote_id} - {0, 1}:
                        raise ValueError("invalid certificate generation")
                    stop(gateway)
                    cfg = STATE / "dial.cfg"
                    cfg.write_text(f"""global
    maxconn 64
defaults
    mode tcp
    timeout connect 4s
    timeout client 1h
    timeout server 1h
listen enrolled_peer
    bind 127.0.0.1:30335
    server v1 127.0.0.1:{PORT} ssl crt /observer/key{local_id}/peer.pem ca-file /control/server{remote_id}.crt verify required verifyhost {SERVER} sni str({SERVER}) {SUITE}
""")
                    gateway = spawn(["haproxy", "-db", "-f", cfg], "gateway.log")
                    if node is None:
                        node = spawn(node_args, "node.log")
                    if node.poll() is not None:
                        raise RuntimeError("observer exited during credential rotation")
                    value = node.pid
                elif op == "probe":
                    value = probe(job)
                elif op == "rpc":
                    if job["method"] not in (
                        "chain_getBlock",
                        "chain_getHeader",
                        "chain_getBlockHash",
                        "chain_getFinalizedHead",
                        "system_localPeerId",
                        "system_peers",
                        "state_getRuntimeVersion",
                        "state_call",
                    ):
                        raise ValueError("expected a read-only chain query")
                    value = rpc(job["method"], *job["params"])
                elif op == "stop":
                    write("reply.json", dict(id=previous, value=True))
                    return
                else:
                    raise ValueError("unknown rehearsal operation")
                write("reply.json", dict(id=previous, value=value))
            except Exception as exc:
                detail = str(exc)
                if node is not None and node.poll() is not None:
                    detail += (STATE / "node.log").read_text(errors="replace")[-1600:]
                    (CONTROL / "failure.log").write_text(detail)
                write("reply.json", dict(id=previous, error=detail))
    finally:
        stop(gateway)
        stop(node)
        stop(transport)


if __name__ == "__main__":
    try:
        if sys.argv[1:] == ["--carrier"]:
            with socketserver.ThreadingUnixStreamServer(str(STATE / "ciphertext.sock"), Wire) as carrier:
                carrier.serve_forever()
        else:
            main()
    except BaseException:
        (CONTROL / "failure.log").write_text(traceback.format_exc())
        raise
