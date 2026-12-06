"""Check challenge selection and wallet TLS renewal using separate, offline Docker containers."""
import argparse
import json
import secrets
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LAUNCHER = ROOT / "packages/mainnet/start-tls-gateway.py"
IMAGE = "sha256:ecff0ce60aaed4505a272e7c487d0eecfd025d3af9ae7b6f339ad9be915d2233"
NAME = "rpc.siltnetwork.org"


def command(*args, data=None, check=True):
    result = subprocess.run(args, input=data, capture_output=True, text=True, timeout=30)
    if check and result.returncode:
        raise RuntimeError(f"{args[0]} exited with {result.returncode}: {result.stderr[-800:]}")
    return result


def check():
    prefix = "silt-tls-fixture-" + secrets.token_hex(6)
    with tempfile.TemporaryDirectory() as directory, ExitStack() as cleanup:
        folder = Path(directory)
        for suffix in ("tls", "link", "tls-socket", "acme-link"):
            volume = prefix + "-" + suffix
            command("docker", "volume", "create", volume)
            cleanup.callback(command, "docker", "volume", "rm", volume, check=False)
        for cn in ("initial", "renewed", "validation"):
            command("openssl", "req", "-x509", "-days", "1", "-newkey", "ec", "-nodes",
                    "-pkeyopt", "ec_paramgen_curve:P-256", "-subj", "/CN=" + cn,
                    "-keyout", str(folder / (cn + ".key")), "-out", str(folder / (cn + ".crt")))
        mount = ["--mount", f"type=bind,src={folder},dst=/fixture,readonly"]

        def install_certificate(cn):
            command("docker", "run", "--rm", "--network", "none", *mount,
                    "-v", prefix + "-tls:/tls", "--entrypoint", "sh", IMAGE, "-ec",
                    'umask 077; cat "/fixture/$1.crt" "/fixture/$1.key" > /tls/next; mv /tls/next /tls/identity.pem',
                    "install", cn)

        install_certificate("initial")
        def service(name, args, entry, *params):
            container = prefix + "-" + name
            command("docker", "run", "-id", "--name", container, "--network", "none",
                    *args, "--entrypoint", entry, IMAGE, *params)
            cleanup.callback(command, "docker", "rm", "-f", container, check=False)
            return container

        witness = service("client", ["-v", prefix + "-link:/link:ro"], "sleep", "600")
        service("responder", [*mount, "-v", prefix + "-acme-link:/acme"], "openssl",
                "s_server", "-unix", "/acme/challenge.sock", "-alpn", "acme-tls/1",
                "-cert", "/fixture/validation.crt", "-key", "/fixture/validation.key", "-www")
        for role, name in [("ingress", "tls-ingress"), ("https", "tls-gateway")]:
            command(sys.executable, str(LAUNCHER), role, "--prefix", prefix)
            cleanup.callback(command, "docker", "rm", "-f", prefix + "-" + name, check=False)

        def tls(*options, request=""):
            result = command("docker", "exec", "-i", witness, "openssl", "s_client", "-unix",
                             "/link/rpc.sock", "-servername", NAME, "-tls1_3", *options,
                             data=request, check=False)
            return result.stdout + result.stderr

        def wait_cert(cn, *options):
            for _ in range(40):
                handshake = tls(*options)
                if f"subject=CN={cn}" in handshake or f"subject=CN = {cn}" in handshake:
                    return handshake
                time.sleep(0.2)
            raise RuntimeError(f"TLS failed to serve the disposable {cn} certificate")

        first = wait_cert("initial")
        if "X25519MLKEM768" not in first:
            raise RuntimeError("Hybrid key exchange missing")
        challenge = wait_cert("validation", "-alpn", "acme-tls/1")
        if "ALPN protocol: acme-tls/1" not in challenge:
            raise RuntimeError("ACME ALPN negotiation failed")
        response = tls("-quiet", request=f"POST / HTTP/1.1\r\nHost: {NAME}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        if "503 Service Unavailable" not in response:
            raise RuntimeError("Prelaunch RPC response was unexpected")
        if "no peer certificate available" not in tls("-groups", "X25519"):
            raise RuntimeError("A classical-only client was accepted")
        install_certificate("renewed")
        wait_cert("renewed")
        return {"scope": "Isolated Docker, disposable certificates; no public CA contacted",
                "acmeAlpn": "acme-tls/1", "walletTlsGroup": "X25519MLKEM768",
                "rpcBeforeGenesis": 503, "classicalOnlyRefused": True,
                "observedRenewedCertificate": True}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="new JSON receipt path")
    args = parser.parse_args()
    report = json.dumps(check(), indent=2) + "\n"
    if args.output:
        with args.output.open("x") as destination:
            destination.write(report)
    print(report, end="")
