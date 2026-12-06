"""Exercise the checkout's default private v42 launcher from the host loopback port."""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import socket
import ssl
import subprocess
import tempfile

from personal_rehearsal import wait_for

ROOT = Path(__file__).resolve().parents[2]


def run(home, port, default_port=False):
    env = dict(os.environ, SILT_LOCALNET_HOME=str(home), SILT_LOCALNET_PORT=str(port))
    for option in (
        "SILT_LOCALNET_IMAGE",
        "SILT_LOCALNET_HISTORICAL_WALLET_IMAGE",
        "SILT_RPC",
        "SILT_RPC_CERT",
        "SILT_GENESIS",
    ):
        env.pop(option, None)

    if default_port:
        env.pop("SILT_LOCALNET_PORT")
    commands = []

    def cli(*words, check=True):
        result = subprocess.run(
            [ROOT / "siltcli", "localnet", *words],
            env=env,
            text=True,
            capture_output=True,
            check=check,
            timeout=240,
        )
        row = {
            "command": ["localnet", *words],
            "exitCode": result.returncode,
            "outputSha256": hashlib.sha256(result.stdout.encode()).hexdigest(),
        }
        if result.returncode:
            row["reason"] = result.stderr.strip()
        else:
            row["kind"] = (
                "read"
                if words[0] in ("status", "container") or words[:2] == ("wallet", "balance")
                else "local"
            )
        if row not in commands:
            commands.append(row)
        return result

    def status():
        return json.loads(cli("status", "--json").stdout)

    def inspect(kind, name):
        return json.loads(subprocess.check_output(["docker", kind, "inspect", name]))[0]

    name = cli("container").stdout.strip()
    cert = home / "rpc-identity/rpc.crt"
    payload = json.dumps(dict(jsonrpc="2.0", method="chain_getBlockHash", params=[0], id=1)).encode()
    http = (
        f"POST / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n"
        f"Content-Type: application/json\r\nContent-Length: {len(payload)}\r\n\r\n"
    ).encode() + payload

    def tls(pin, group="X25519MLKEM768", signature="mldsa65"):
        return subprocess.run(
            [
                "openssl",
                "s_client",
                "-connect",
                f"127.0.0.1:{port}",
                "-tls1_3",
                "-groups",
                group,
                "-sigalgs",
                signature,
                "-verify_return_error",
                "-verify_ip",
                "127.0.0.1",
                "-CAfile",
                pin,
                "-no-CApath",
                "-no-CAstore",
                "-brief",
                "-ign_eof",
            ],
            input=http,
            capture_output=True,
            timeout=12,
        )

    try:
        cli("up", "--yes")
        meta = json.loads((home / "localnet.json").read_text())
        assert (meta["spec_name"], meta["genesis_version"], meta["transport"]) == (
            "silt-scp-lab",
            42,
            "pq-tls-v1",
        )
        node, edge = (inspect("container", name + suffix) for suffix in ("", "-edge"))
        assert node["HostConfig"]["NetworkMode"] == "none" and not node["HostConfig"]["PortBindings"]
        published = edge["HostConfig"]["PortBindings"]
        assert published == {f"{port}/tcp": [{"HostIp": "127.0.0.1", "HostPort": str(port)}]}
        assert (
            inspect("network", name + "-net")["Options"]["com.docker.network.bridge.host_binding_ipv4"]
            == "127.0.0.1"
        )
        profile = json.loads((home / "browser-wallet.json").read_text())
        assert profile["endpoint"] == f"https://127.0.0.1:{port}/" and profile["genesis"] == meta["genesis"]
        assert base64.b64decode(profile["cert"]) == ssl.PEM_cert_to_DER_cert(cert.read_text())
        result = tls(cert)
        details = result.stderr.decode()
        if result.returncode or any(
            value not in details for value in ("TLSv1.3", "X25519MLKEM768", "mldsa65", "Verification: OK")
        ):
            raise ValueError("Unexpected host TLS handshake: " + details)
        assert json.loads(result.stdout.split(b"\r\n\r\n", 1)[1])["result"] == meta["genesis"]
        with socket.create_connection(("127.0.0.1", port), timeout=5) as conn:
            conn.sendall(http)
            try:
                raw = conn.recv(4096)
            except ConnectionResetError:
                raw = b""
            assert b"200 OK" not in raw and meta["genesis"].encode() not in raw
        wrong = home / "unrelated.crt"
        subprocess.run(
            [
                "openssl",
                "req",
                "-x509",
                "-newkey",
                "ML-DSA-65",
                "-noenc",
                "-days",
                "1",
                "-subj",
                "/CN=unrelated",
                "-out",
                wrong,
                "-keyout",
                home / "unrelated.key",
            ],
            capture_output=True,
            check=True,
        )
        for response, reason in (
            (tls(cert, group="X25519"), "handshake failure"),
            (tls(cert, signature="ecdsa_secp256r1_sha256"), "handshake failure"),
            (tls(wrong), "certificate verify failed"),
        ):
            assert response.returncode and reason in response.stderr.decode().lower(), response.stderr
        refused = cli("status", "--rpc", f"http://127.0.0.1:{port}", check=False)
        assert refused.returncode == 2 and "endpoint and genesis" in refused.stderr
        commands[-1]["observation"] = "CLI parser refusal"
        wallet = json.loads(cli("wallet", "create", "--unencrypted", "--json").stdout)
        assert wallet["scheme"] == "ML-DSA-65"
        cli("mine", "--until", "4", "--yes")
        mined = wait_for(status, lambda s: s["best"]["height"] == 4, "four mined blocks")
        balance = json.loads(cli("wallet", "balance", "--json").stdout)
        if not balance:
            raise ValueError("missing localnet wallet balance")
        cli("pause", "--yes")
        cli("stop", "--yes")
        cli("up", "--yes")
        resumed = status()
        assert (mined["best"], mined["genesis"], mined["account"]) == (
            resumed["best"],
            resumed["genesis"],
            resumed["account"],
        )
        assert meta["rpc_certificate_sha256"] == hashlib.sha256(cert.read_bytes()).hexdigest()
        assert (
            resumed["account"]["freeGrains"] == 750000000
            and resumed["account"]["immatureGrains"] == 250000000
        )
        return dict(
            scope="private loopback on one physical host",
            runtime=42,
            genesis=meta["genesis"],
            image=meta["image"],
            gateway=meta["gateway_image"],
            certificateSha256=meta["rpc_certificate_sha256"],
            wasmSha256=hashlib.sha256(
                bytes.fromhex(
                    json.loads((home / "chain.json").read_text())["genesis"]["raw"]["top"]["0x3a636f6465"][2:]
                )
            ).hexdigest(),
            rpcTls="TLSv1.3 / ML-DSA-65 / X25519MLKEM768",
            verifiedHostGenesis=True,
            rejected=[
                "plain HTTP RPC",
                "classical key exchange",
                "classical signature",
                "untrusted certificate",
                "CLI HTTP override",
            ],
            rawNodeNetwork="none",
            onlyPublishedHost="127.0.0.1",
            publishedPort=port,
            usedDefaultPort=default_port,
            browserProfilePinVerified=True,
            walletScheme=wallet["scheme"],
            mined=mined["best"],
            afterRestart=resumed["best"],
            spendableGrains=resumed["account"]["freeGrains"],
            commands=commands,
            launcherSha256=hashlib.sha256((ROOT / "silt-localnet").read_bytes()).hexdigest(),
        )
    finally:
        # These labels bind each disposable test resource to this new temporary directory.
        for kind, resource in [("container", name + s) for s in ("-edge", "-origin", "")] + [
            ("network", name + "-net"),
            ("volume", name + "-sockets"),
        ]:
            try:
                info = inspect(kind, resource)
            except subprocess.CalledProcessError:
                continue
            labels = info["Config"]["Labels"] if kind == "container" else info["Labels"]
            if (labels or {}).get("org.silt.personal.home") != str(home):
                raise ValueError("foreign resource: " + resource)
            subprocess.run(
                ["docker", kind, "rm", *(["-f"] if kind == "container" else []), resource],
                check=True,
                stdout=subprocess.DEVNULL,
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--default-port", action="store_true", help="exercise the default 9944 if free")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="personal-v42-") as tmp:
        with socket.socket() as available:
            available.bind(("127.0.0.1", 9944 if args.default_port else 0))
            selected = available.getsockname()[1]
        report = run(Path(tmp).resolve(), selected, args.default_port)
    args.output.write_text(json.dumps(report, indent=2) + "\n")
