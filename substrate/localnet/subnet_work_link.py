"""Transport for the private subnet rehearsal. Both endpoints see the signed job in plaintext."""
import json
from pathlib import Path
import re
import sys


def serve(directory):
    from http.server import BaseHTTPRequestHandler, HTTPServer
    from silt_work import WorkChannel

    channel = WorkChannel("/state/worker.sqlite", **json.loads((directory / "scope.json").read_text()))

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200 if self.path == "/ready" else 404)
            self.end_headers()

        def do_POST(self):
            if self.path != "/job":
                self.send_error(404)
                return
            self.connection.settimeout(10)
            try:
                length = int(self.headers.get("Content-Length", "0"))
                if not 0 < length <= 128 * 1024:
                    raise ValueError("wrong request size")
                job = json.loads(self.rfile.read(length))
                packet, body = job["packet"], job["task"].encode("ascii")
                channel.accept_job(packet, body)
                match = re.fullmatch(rb"add ([0-9]{1,6}) and ([0-9]{1,6})", body)
                if not match:
                    raise ValueError("unsupported task")
                result = str(sum(map(int, match.groups()))).encode("ascii")
                answer = channel.answer(directory / "work.key", packet, body, result)
            except (KeyError, ValueError, TypeError, OSError):
                self.send_error(400, "Invalid job")
                return
            self.send_response(200)
            self.end_headers()
            self.wfile.write(json.dumps({"packet": answer, "result": result.decode()}).encode())

        def log_message(self, *args):
            pass

    HTTPServer(("127.0.0.1", 8080), Handler).serve_forever()


def exchange(home, genesis, netuid, roles, keys, packet, task):
    from contextlib import ExitStack
    import os
    import secrets
    import shutil
    import subprocess
    from docker_handoff import docker
    from sdk_docker import ROOT, require, wait
    from sdk_private_peer_tls import credentials

    link = home / "worker-link"
    link.mkdir(mode=0o700)
    template = ROOT / "packages/silt-testnet/private-work"
    run = "silt-jobs-" + secrets.token_hex(5)
    app_image = docker("image", "inspect", "--format", "{{.Id}}", os.getenv("SILT_WORKER_IMAGE", "silt-sdk:quantum-tools-v32"))
    proxy_image = docker("image", "inspect", "--format", "{{.Id}}", os.getenv("SILT_WORK_TLS_IMAGE", "silt-test:transport"))
    miner, grader = run + "-miner", run + "-grader"
    app = link / "app"
    app.mkdir(mode=0o700)
    shutil.copyfile(keys["miner"], app / "work.key")
    (app / "work.key").chmod(0o600)
    (app / "scope.json").write_text(json.dumps(dict(genesis=genesis, netuid=netuid, validator=roles["grader"], miner=roles["miner"])))
    state = link / "state"
    state.mkdir(mode=0o700)
    for role in ("miner", "grader"):
        material = credentials(link, role + ".test")
        directory = link / role
        directory.mkdir(mode=0o700)
        (directory / "identity.pem").write_bytes(material)
        (directory / "identity.pem").chmod(0o600)
    outsider = link / "grader/unknown-identity.pem"
    outsider.write_bytes(credentials(link, "outsider.test"))
    outsider.chmod(0o600)
    shutil.copyfile(link / "miner.test-ca.pem", link / "grader/peer-ca.pem")
    shutil.copyfile(link / "grader.test-ca.pem", link / "miner/peer-ca.pem")
    shutil.copyfile(link / "grader.test-ca.pem", link / "grader/untrusted-server-ca.pem")
    shutil.copyfile(template / "miner.cfg", link / "miner/haproxy.cfg")
    cfg = (template / "grader.cfg.in").read_text().replace("@MINER_HOST@", miner).replace("@MINER_CERT_NAME@", "miner.test")
    (link / "grader/haproxy.cfg").write_text(cfg)

    def ro(source, target):
        return f"type=bind,source={source},target={target},readonly"

    with ExitStack() as stack:
        docker("network", "create", "--internal", run)
        stack.callback(docker, "network", "rm", run)

        def start(name, network, *args):
            docker("run", "--pull=never", "-d", "--name", name, "--network", network, "--cap-drop", "ALL",
                   "--security-opt", "no-new-privileges", "--read-only", *args)
            stack.callback(docker, "rm", "-f", name)
        start(miner, run, "--mount", ro(app, "/work"), "--mount", ro(Path(__file__).resolve(), "/demo.py"),
              "--mount", f"type=bind,source={state},target=/state", "-e", "PYTHONPATH=/opt/silt/substrate/clients",
              app_image, "python3", "/demo.py", "/work")
        for name, role, network in ((miner + "-tls", "miner", "container:" + miner), (grader, "grader", run)):
            start(name, network, "--mount", ro(link / role, "/link"), proxy_image, "haproxy", "-db", "-f", "/link/haproxy.cfg")

        http = ("import sys,urllib.request; u='http://127.0.0.1:18080/'; d=sys.stdin.buffer.read(); "
                "print(urllib.request.urlopen(u+('job' if d else 'ready'),data=d or None,timeout=8).read().decode())")

        def ready():
            return subprocess.run(["docker", "exec", "-i", grader, "python3", "-c", http],
                                  input=b"", capture_output=True, timeout=12).returncode == 0

        wait("authenticated worker connection", ready, 35)
        direct = docker("exec", grader, "python3", "-c",
                        "import socket,sys; s=socket.socket(); s.settimeout(2); print(s.connect_ex((sys.argv[1],8080)))", miner)
        require(int(direct) != 0, "miner work port unexpectedly reachable across network")

        def probe(ca, client="identity.pem", group="X25519MLKEM768", hostname="miner.test"):
            cmd = ["docker", "exec", "-i", grader, "openssl", "s_client", "-connect", miner + ":8443",
                   "-tls1_3", "-groups", group, "-sigalgs", "mldsa65", "-verify_return_error", "-verify_hostname", hostname,
                   "-CAfile", "/link/" + ca, "-brief", "-ign_eof"]
            if client:
                cmd += ["-cert", "/link/" + client, "-key", "/link/" + client]
            p = subprocess.run(cmd, input="GET /ready HTTP/1.0\r\n\r\n", capture_output=True, text=True, timeout=12)
            return p.stdout + p.stderr
        ok = probe("peer-ca.pem")
        require("200 OK" in ok and "TLSv1.3" in ok and "X25519MLKEM768" in ok
                and "mldsa65" in ok.lower().replace("-", ""), "unexpected negotiated TLS session: " + ok)
        missing = probe("peer-ca.pem", client=None)
        outsider = probe("peer-ca.pem", client="unknown-identity.pem")
        wrong = probe("untrusted-server-ca.pem")
        wrong_name = probe("peer-ca.pem", hostname="different.test")
        fallback = probe("peer-ca.pem", group="X25519")
        for label, output, reason in (("missing grader credential", missing, "certificate required"),
                                      ("unenrolled grader CA", outsider, "unknown ca"),
                                      ("untrusted miner CA", wrong, "certificate verify failed"),
                                      ("wrong miner name", wrong_name, "hostname mismatch"),
                                      ("classical-only exchange", fallback, "handshake failure")):
            require("200 OK" not in output and reason in output.lower(), f"{label} did not fail as expected: {output}")

        data = json.dumps({"packet": packet, "task": task.decode("ascii")})
        response = json.loads(docker("exec", "-i", grader, "python3", "-c", http, input_text=data))
        return response["packet"], response["result"].encode("ascii"), {
            "protocol": "TLS 1.3", "keyAgreement": "X25519MLKEM768", "peerCertificates": "ML-DSA-65",
            "application": "HTTP over a mutually authenticated TLS link", "publiclyPublishedPorts": 0,
            "plaintextWorkerPortBlocked": True, "missingGraderCertificateRejected": True, "untrustedMinerCARejected": True,
            "unenrolledGraderCertificateRejected": True,
            "wrongMinerHostnameRejected": True, "classicalOnlyKeyAgreementRejected": True,
            "workerImage": app_image, "gatewayImage": proxy_image,
        }


if __name__ == "__main__":
    serve(Path(sys.argv[1]))
