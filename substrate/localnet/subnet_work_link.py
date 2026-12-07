"""Transport for the private subnet rehearsal. Both endpoints see the signed job in plaintext."""
import json
from pathlib import Path
import re
import sys


def serve(directory):
    from http.server import BaseHTTPRequestHandler, HTTPServer
    from silt_work import WorkChannel

    scope = json.loads((directory / "scope.json").read_text())
    if "delegation" in scope:
        from sdk_wallet import Chain
        from silt_work import DelegatedGrading
        chain = Chain("silt-wallet", scope.pop("rpc"), scope["genesis"])
        scope["delegation"] = DelegatedGrading(chain, **scope["delegation"])
    channel = WorkChannel("/state/worker.sqlite", **scope)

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
            except ValueError as error:
                if str(error) == "no current finalized grant for this work signer":
                    self.send_error(400, "Grading grant is no longer active")
                else:
                    self.send_error(400, "Invalid job")
                return
            except (KeyError, TypeError, OSError):
                self.send_error(400, "Invalid job")
                return
            self.send_response(200)
            self.end_headers()
            self.wfile.write(json.dumps({"packet": answer, "result": result.decode()}).encode())

        def log_message(self, *args):
            pass

    HTTPServer(("127.0.0.1", 8080), Handler).serve_forever()


def exchange(home, genesis, netuid, roles, keys, packet, task, *, on_enroll=None, wrong_request=None,
             delegation=None, worker_rpc=None, after_answer=None):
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
    scope = dict(genesis=genesis, netuid=netuid, validator=roles["grader"], miner=roles["miner"])
    if delegation:
        scope.update(delegation=delegation, rpc=worker_rpc["endpoint"])
    (app / "scope.json").write_text(json.dumps(scope))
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
    def ro(source, target):
        return f"type=bind,source={source},target={target},readonly"

    with ExitStack() as stack:
        docker("network", "create", "--internal", run)
        stack.callback(docker, "network", "rm", run)

        def start(name, network, *args):
            docker("run", "--pull=never", "-d", "--name", name, "--network", network, "--cap-drop", "ALL",
                   "--security-opt", "no-new-privileges", "--read-only", *args)
            stack.callback(docker, "rm", "-f", name)
        rpc_options = []
        if delegation:
            docker("network", "connect", "--alias", worker_rpc["hostname"], run, worker_rpc["carrier"])
            stack.callback(docker, "network", "disconnect", run, worker_rpc["carrier"])
            rpc_options = ["--mount", ro(worker_rpc["certificate"], "/rpc.pem"),
                           "--mount", ro(worker_rpc["outerCa"], "/ca.pem"), "-e", "SSL_CERT_FILE=/ca.pem",
                           "--mount", ro(worker_rpc["client"], "/rpc-client"), "-e", "SILT_PQ_RPC_BIN=/rpc-client",
                           "-e", "SILT_RPC_CERT=/rpc.pem"]
        start(miner, run, *rpc_options, "--mount", ro(app, "/work"), "--mount", ro(Path(__file__).resolve(), "/demo.py"),
              "--mount", f"type=bind,source={state},target=/state", "-e", "PYTHONPATH=/opt/silt/substrate/clients",
              app_image, "python3", "/demo.py", "/work")
        endpoint_host = miner
        endpoint_port = 8443
        enrollment = None
        if on_enroll:
            info = json.loads(docker("inspect", miner))[0]
            local_ip = info["NetworkSettings"]["Networks"][run]["IPAddress"]
            enrollment = on_enroll(link, local_ip, endpoint_port)
            endpoint_host, endpoint_port = enrollment["endpoint"]
        cfg = (template / "grader.cfg.in").read_text().replace("@MINER_HOST@:8443", f"{endpoint_host}:{endpoint_port}")
        (link / "grader/haproxy.cfg").write_text(cfg.replace("@MINER_CERT_NAME@", "miner.test"))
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

        def probe(ca, client="identity.pem", group="X25519MLKEM768", hostname="miner.test", sigalgs="mldsa65"):
            cmd = ["docker", "exec", "-i", grader, "openssl", "s_client", "-connect", miner + ":8443",
                   "-tls1_3", "-groups", group, "-sigalgs", sigalgs, "-verify_return_error", "-verify_hostname", hostname,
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
        classical_auth = probe("peer-ca.pem", sigalgs="ecdsa_secp256r1_sha256")
        for label, output, reason in (("missing grader credential", missing, "certificate required"),
                                      ("unenrolled grader CA", outsider, "unknown ca"),
                                      ("untrusted miner CA", wrong, "certificate verify failed"),
                                      ("wrong miner name", wrong_name, "hostname mismatch"),
                                      ("classical-only exchange", fallback, "handshake failure"),
                                      ("classical-only signature", classical_auth, "handshake failure")):
            require("200 OK" not in output and reason in output.lower(), f"{label} did not fail as expected: {output}")

        if wrong_request is not None:
            # Check the application rejects a validly signed job from a different
            # role even when the TLS client is an enrolled grader.
            invalid = subprocess.run(
                ["docker", "exec", "-i", grader, "python3", "-c", http],
                input=json.dumps({"packet": wrong_request, "task": task.decode("ascii")}),
                text=True, capture_output=True, timeout=12)
            require(invalid.returncode != 0 and "HTTP Error 400" in invalid.stderr,
                    "incorrect enrolled work identity was not rejected by the miner")
        data = json.dumps({"packet": packet, "task": task.decode("ascii")})
        response = json.loads(docker("exec", "-i", grader, "python3", "-c", http, input_text=data))
        if after_answer:
            other = after_answer(response)
            denied = subprocess.run(["docker", "exec", "-i", grader, "python3", "-c", http],
                                    input=json.dumps({"packet": other, "task": task.decode("ascii")}),
                                    text=True, capture_output=True, timeout=20)
            require(denied.returncode != 0 and "HTTP Error 400: Grading grant is no longer active" in denied.stderr,
                    "miner accepted a queued job after its finalized delegation ended")
        return response["packet"], response["result"].encode("ascii"), {
            "protocol": "TLS 1.3", "keyAgreement": "X25519MLKEM768", "peerCertificates": "ML-DSA-65",
            "application": "HTTP over a mutually authenticated TLS link", "publiclyPublishedPorts": 0,
            "plaintextWorkerPortBlocked": True, "missingGraderCertificateRejected": True, "untrustedMinerCARejected": True,
            "unenrolledGraderCertificateRejected": True,
            "wrongMinerHostnameRejected": True, "classicalOnlyKeyAgreementRejected": True,
            "classicalOnlySignatureRejected": True,
            **({"wrongJobSignerRejected": True} if wrong_request is not None else {}),
            **({"enrollment": enrollment} if enrollment is not None else {}),
            **({"minerVerifiedFinalizedGrantOverPinnedRpc": True} if delegation else {}),
            **({"staleGrantJobRejectedByMiner": True} if after_answer else {}),
            "workerImage": app_image, "gatewayImage": proxy_image,
        }


if __name__ == "__main__":
    serve(Path(sys.argv[1]))
