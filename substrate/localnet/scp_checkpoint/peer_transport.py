"""Fetch a shadow SCP certificate through Silt's private peer gateways and verify it offline."""

import argparse
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from docker_handoff import docker
from sdk_private_peer_tls import credentials

TEMPLATE = HERE.parents[2] / "packages/silt-testnet/private-peer-tls.cfg.in"


def sha(data):
    return hashlib.sha256(data).hexdigest()


def run(home, gateway_image, app_image):
    gateway = docker("image", "inspect", "--format", "{{.Id}}", gateway_image)
    app = docker("image", "inspect", "--format", "{{.Id}}", app_image)
    template = TEMPLATE.read_bytes()
    archive = home / "archive"
    archive.mkdir()
    certificate = HERE / "verified-certificate.json"
    trust = HERE / "verified-trust.json"  # The transport supplies no trust roots for consensus.
    shutil.copyfile(certificate, archive / "checkpoint.json")
    altered = json.loads(certificate.read_bytes())
    altered["envelopes"] = altered["envelopes"][:4]
    (archive / "insufficient.json").write_text(json.dumps(altered))
    roles = ("reader", "publisher")
    identity = {r: credentials(home, r) for r in roles}
    name = "silt-scp-read-" + secrets.token_hex(5)
    namespace = {r: name + "-" + r for r in roles}
    with ExitStack() as cleanup:
        docker("network", "create", "--internal", name)
        cleanup.callback(docker, "network", "rm", name)

        def start(container, *args):
            docker(
                "run",
                "-d",
                "--pull=never",
                "--read-only",
                "--cap-drop=ALL",
                "--security-opt=no-new-privileges",
                "--name",
                container,
                *args,
            )
            cleanup.callback(docker, "rm", "-f", container)

        for role in roles:
            args = ["--network", name]
            if role == "publisher":
                args += [
                    "-v",
                    f"{archive}:/archive:ro",
                    app,
                    "python",
                    "-m",
                    "http.server",
                    "30333",
                    "--bind",
                    "127.0.0.1",
                    "--directory",
                    "/archive",
                ]
            else:
                args += [app, "sleep", "infinity"]
            start(namespace[role], *args)
        ips = {
            r: docker("inspect", "--format", "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}", n)
            for r, n in namespace.items()
        }
        for role, peer in (roles, roles[::-1]):
            link = home / role
            link.mkdir()
            (link / "identity.pem").write_bytes(identity[role])
            shutil.copyfile(home / f"{peer}-ca.pem", link / "peer-ca.pem")
            config = template.decode().replace("@LISTEN_IP@", ips[role]).replace("@REMOTE_IP@", ips[peer])
            (link / "haproxy.cfg").write_text(config.replace("@REMOTE_CERT_NAME@", peer))
            start(
                namespace[role] + "-edge",
                "--network",
                "container:" + namespace[role],
                "-v",
                f"{link}:/link:ro",
                gateway,
                "haproxy",
                "-db",
                "-f",
                "/link/haproxy.cfg",
            )

        def fetch(path):
            code = (
                "import sys,urllib.request; "
                "sys.stdout.buffer.write(urllib.request.urlopen('http://127.0.0.1:30335/'+sys.argv[1],timeout=3).read())"
            )
            return subprocess.run(
                ["docker", "exec", namespace["reader"], "python", "-c", code, path],
                capture_output=True,
                timeout=12,
            )

        for attempt in range(15):
            received = fetch("checkpoint.json")
            if received.returncode == 0:
                break
            if attempt == 14:
                raise RuntimeError(received.stderr.decode())
            time.sleep(0.25)
        if received.stdout != certificate.read_bytes():
            raise ValueError("received checkpoint differs from archived bytes")
        path = home / "received.json"
        path.write_bytes(received.stdout)

        def verify():
            return subprocess.run(["node", HERE / "verify.mjs", trust, path], capture_output=True, timeout=10)

        checked = verify()
        checked.check_returncode()
        insufficient = fetch("insufficient.json")
        insufficient.check_returncode()
        path.write_bytes(insufficient.stdout)
        refusal = verify()
        if refusal.returncode == 0 or b"five distinct votes required" not in refusal.stderr:
            raise ValueError(
                "authenticated server supplied too few genuine votes without the expected refusal"
            )

        def probe(*, group="X25519MLKEM768", signature="mldsa65", client=True, ca="/link/peer-ca.pem"):
            args = [
                "docker",
                "exec",
                "-i",
                namespace["reader"] + "-edge",
                "openssl",
                "s_client",
                "-brief",
                "-ign_eof",
                "-connect",
                ips["publisher"] + ":30334",
                "-verify_hostname",
                "publisher",
                "-CAfile",
                ca,
                "-tls1_3",
                "-verify_return_error",
                "-groups",
                group,
                "-sigalgs",
                signature,
            ]
            if client:
                args += ["-cert", "/link/identity.pem", "-key", "/link/identity.pem"]
            return subprocess.run(
                args, input=b"GET /checkpoint.json HTTP/1.0\r\n\r\n", capture_output=True, timeout=12
            )

        good = probe()
        good.check_returncode()
        expected = [
            "TLSv1.3",
            "Signature type: mldsa65",
            "Negotiated TLS1.3 group: X25519MLKEM768",
            "Verification: OK",
        ]
        if any(x not in good.stderr.decode() for x in expected) or not good.stdout.endswith(received.stdout):
            raise ValueError(good.stderr.decode())
        refusals = {}
        for label, kwargs, reason in (
            ("classicalKeyExchange", dict(group="X25519"), "handshake failure"),
            ("classicalSignature", dict(signature="ecdsa_secp256r1_sha256"), "handshake failure"),
            ("missingClientIdentity", dict(client=False), "certificate required"),
            ("wrongServerAnchor", dict(ca="/link/identity.pem"), "certificate verify failed"),
        ):
            result = probe(**kwargs)
            if not result.returncode or reason not in result.stderr.decode().lower():
                raise ValueError(f"{label}: {result.stderr.decode()}")
            refusals[label] = reason
    return dict(
        scope="Two isolated Linux namespaces on one private Docker bridge. SCP voting took place separately.",
        gatewayImage=gateway,
        httpImage=app,
        gatewayTemplateSha256=sha(template),
        archiveReadViaLocalPeerGateway=True,
        tlsNegotiation=expected,
        trustAnchorSha256=sha(trust.read_bytes()),
        certificateSha256=sha(received.stdout),
        certificateBytes=len(received.stdout),
        offlineVerification=json.loads(checked.stdout),
        rejectedAtHandshake=refusals,
        insufficientVotesFromAuthenticatedArchiveRejected=True,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gateway-image", default="silt-test:transport")
    parser.add_argument("--app-image", default="python:3.12-slim-bookworm")
    parser.add_argument("--output", type=Path, required=True)
    opts = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-scp-checkpoint-link-") as temp:
        result = run(Path(temp), opts.gateway_image, opts.app_image)
    opts.output.write_text(json.dumps(result, indent=2) + "\n")
