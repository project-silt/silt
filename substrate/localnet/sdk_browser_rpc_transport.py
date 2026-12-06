"""Run the wallet's own RPC handshake in Chromium against a Silt node behind the hybrid TLS gateway."""
import argparse
import json
from contextlib import ExitStack
from pathlib import Path
import secrets
import subprocess
import tempfile

from sdk_docker import docker, ROOT, wait

PACKAGE = ROOT / "packages/silt-testnet"
WALLET_MODULE = Path("apps/extension/src/ui/domains/Silt/chain/network.js")
DNS = "rpc.silt.test"
TEST_BROWSER = "/ms-playwright/chromium-1194/chrome-linux/chrome"


def certificates(home):
    def openssl(*args):
        subprocess.run(["openssl", *args], check=True, cwd=home, capture_output=True)
    ec = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-noenc", "-days", "1"]
    openssl("req", "-new", "-x509", *ec, "-subj", "/CN=Silt temporary transport CA",
            "-addext", "basicConstraints=critical,CA:TRUE", "-addext", "keyUsage=critical,keyCertSign",
            "-keyout", "ca.key", "-out", "ca.pem")
    openssl("req", "-new", *ec, "-subj", "/CN=" + DNS, "-keyout", "leaf.key", "-out", "leaf.csr")
    (home / "leaf.ext").write_text("subjectAltName=DNS:" + DNS + "\nbasicConstraints=critical,CA:FALSE\n"
                                    "keyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\n")
    openssl("x509", "-req", "-in", "leaf.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
            "-set_serial", "2", "-days", "1", "-extfile", "leaf.ext", "-out", "leaf.pem")
    (home / "identity.pem").write_bytes((home / "leaf.pem").read_bytes() + (home / "leaf.key").read_bytes())


def exercise(home, args):
    wallet = args.wallet_root.resolve()
    module = wallet / WALLET_MODULE
    core = (wallet / "node_modules/playwright-core").resolve(strict=True)
    if not module.is_file():
        raise ValueError("provide the Silt wallet source and installed playwright-core dependency")
    operator, proxy, browser = [docker("image", "inspect", "--format", "{{.Id}}", image)
                                for image in (args.image, args.proxy_image, args.browser_image)]
    certificates(home)
    params = (PACKAGE / "sdk-testnet-spec.json").read_text()
    raw = home / "raw.json"
    raw.write_text(docker("run", "--pull=never", "--rm", "--network", "none", "-i", operator, "silt-sdk-node",
                          "build-spec", "--parameters", "/dev/stdin", "--runtime-wasm", "/usr/local/share/silt/runtime.wasm",
                          input_text=params))
    name = "silt-browser-tls-" + secrets.token_hex(5)
    node = name + "-node"
    label = "org.silt.localnet.run=" + name
    gateway_template = (PACKAGE / "wallet-rpc-tls.cfg.in").read_text().replace("@LISTEN@", "0.0.0.0").replace("@RPC_HOST@", DNS)
    # One shared network namespace keeps the backend RPC loopback-only.
    with ExitStack() as stack:
        docker("network", "create", "--internal", "--label", label, name)
        stack.callback(docker, "network", "rm", name)
        docker("run", "--pull=never", "-d", "--name", node, "--network", name, "--label", label,
               "--network-alias", DNS, "--network-alias", "other.silt.test", "-v", f"{raw}:/spec/raw.json:ro",
               operator, "silt-sdk-node", "--chain", "/spec/raw.json", "--base-path", "/tmp/observer",
               "--no-telemetry", "--no-mdns", "--reserved-only", "--database", "paritydb",
               "--rpc-port", "9944", "--rpc-methods", "safe", "--rpc-cors", "https://" + DNS + ",https://polkadot.js.org")
        stack.callback(docker, "rm", "-f", node)

        def rpc(method, params):
            return json.loads(docker("exec", node, "python3", "-c",
                              "import sys,json;sys.path.insert(0,'/opt/silt/substrate/clients');from sdk_wallet import rpc;"
                              "print(json.dumps(rpc('http://127.0.0.1:9944',sys.argv[1],json.loads(sys.argv[2]))))",
                              method, json.dumps(params)))

        genesis = wait("loopback genesis", lambda: rpc("chain_getBlockHash", [0]))
        version = rpc("state_getRuntimeVersion", [genesis])
        if version["specName"] != "silt-pq" or version["specVersion"] not in (32, 33):
            raise ValueError("this rehearsal needs a supported quantum-only Silt runtime")

        def probe(host=DNS, pin=genesis, trust=True, rejected=None, installed=False):
            setup = ('mkdir -p /root/.pki/nssdb && certutil -N --empty-password -d sql:/root/.pki/nssdb && '
                     'certutil -A -d sql:/root/.pki/nssdb -n silt-test-ca -t "C,," -i /public/ca.pem && ') if trust else ''
            cmd = ["docker", "run", "--pull=never", "--rm", "--network", name, "--label", label, "--shm-size=512m",
                   "-v", f"{PACKAGE / 'check_browser_rpc.mjs'}:/probe.mjs:ro",
                   "-v", f"{PACKAGE / 'check_explorer_rpc.mjs'}:/check_explorer_rpc.mjs:ro",
                   "-v", f"{PACKAGE / 'browser_wallet_connect.mjs'}:/browser_wallet_connect.mjs:ro",
                   *(["-v", f"{args.extension.resolve()}:/extension:ro"] if installed else []),
                   "-v", f"{home / 'ca.pem'}:/public/ca.pem:ro", "-v", f"{module}:/wallet/{WALLET_MODULE}:ro",
                   "-v", f"{core}:/wallet/node_modules/playwright-core:ro",
                   browser, "sh", "-ec", setup + 'exec node /probe.mjs "$@"', "probe", "--wallet-root", "/wallet",
                   "--browser", TEST_BROWSER, "--endpoint", "https://" + host, "--genesis", pin, "--explorer",
                   *(["--extension", "/extension"] if installed else [])]
            done = subprocess.run(cmd, text=True, capture_output=True, timeout=75)
            if rejected:
                if done.returncode == 0 or rejected not in done.stderr:
                    raise ValueError(f"expected {rejected}, got {done.returncode}: {done.stderr}")
                return rejected
            if done.returncode:
                raise ValueError(done.stderr)
            return json.loads(done.stdout)

        def with_gateway(group, work):
            config = home / ("gateway-" + group + ".cfg")
            config.write_text(gateway_template.replace("curves X25519MLKEM768", "curves " + group))
            gateway = name + "-tls"
            docker("run", "--pull=never", "-d", "--name", gateway, "--network", "container:" + node, "--label", label,
                   "-v", f"{config}:/link/listener.cfg:ro", "-v", f"{home / 'identity.pem'}:/link/identity.pem:ro",
                   proxy, "haproxy", "-W", "-db", "-f", "/link/listener.cfg")
            try:
                wait("gateway listening", lambda: docker("exec", node, "python3", "-c",
                     "import socket;socket.create_connection(('127.0.0.1',443),1).close();print('ready')"))
                return work()
            finally:
                docker("rm", "-f", gateway)

        def hybrid():
            client = subprocess.run(["docker", "exec", name + "-tls", "openssl", "s_client", "-brief", "-tls1_3",
                                     "-groups", "X25519", "-connect", "127.0.0.1:443", "-servername", DNS],
                                    stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=5)
            if client.returncode == 0 or "handshake failure" not in client.stderr:
                raise ValueError("gateway must refuse a TLS client offering only X25519: "+client.stderr)
            return (probe(), probe(installed=True) if args.extension else None,
                    {"classicalOnlyClientAtHybridGateway": "TLS handshake refused", "untrustedCa": probe(trust=False, rejected="ERR_CERT_AUTHORITY_INVALID"),
                              "wrongHostname": probe(host="other.silt.test", rejected="ERR_CERT_COMMON_NAME_INVALID"),
                              "wrongGenesis": probe(pin="0x" + "99" * 32, rejected="Genesis mismatch")})
        accepted, installed, denied = with_gateway("X25519MLKEM768", hybrid)
        denied["classicalOnly"] = with_gateway("X25519", lambda: probe(rejected="Browser did not negotiate TLS 1.3 with X25519MLKEM768"))
        return {"scope": "One Docker host, isolated Linux Chromium with a temporary private CA, no public endpoint",
                "operatorImage": operator, "gatewayImage": proxy, "browserImage": browser,
                "runtime": {"specName": version["specName"], "specVersion": version["specVersion"]},
                "accepted": accepted, "installedExtension": installed, "rejections": denied}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="silt:launch-operator")
    parser.add_argument("--proxy-image", default="silt-test:transport")
    parser.add_argument("--browser-image", default="silt-test:browser-rpc-v32")
    parser.add_argument("--extension", type=Path, help="unpacked Silt public-profile wallet built for this DNS and genesis")
    parser.add_argument("--wallet-root", type=Path, default=ROOT / "tools/silt-wallet")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as temp:
        result = exercise(Path(temp), args)
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print("Chromium verified the hybrid TLS gateway, Silt genesis, and the rejection cases.")
