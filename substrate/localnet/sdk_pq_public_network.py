"""Exercise strict wallet, relay and peer routes with disposable keys and no host ports."""
import argparse
import hashlib
import json
from contextlib import ExitStack
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile

from sdk_docker import ROOT, docker, wait
from sdk_browser_rpc_transport import TEST_BROWSER
from sdk_relay_tunnel import command

MAINNET = ROOT / "packages/mainnet"
sys.path.insert(0, str(MAINNET))
from pq_transport import config

RPC = "rpc.silt.test"
BOOT = "boot.silt.test"
RELAY = "relay.silt.test"
ORIGIN = "origin.silt.test"
VALIDATOR = "validator.silt.test"
PARTNER = "partner.silt.test"
# Chromium derives the unpacked extension ID from its absolute installation path.
EXT_ID = "".join(chr(97 + int(n, 16)) for n in hashlib.sha256(b"/extension").hexdigest()[:32])
BROWSER_CHECK = """
const {chromium} = require('/playwright');
(async () => {
  const {publicWalletPage,connectPreset} = await import('/browser_wallet_connect.mjs');
  const context = await chromium.launchPersistentContext('', {
    executablePath: process.argv[1], headless:true, ignoreDefaultArgs:['--disable-extensions'],
    args:['--headless=new','--disable-extensions-except=/extension','--load-extension=/extension']
  });
  try {
    const url = new URL('http://127.0.0.1:19946/');
    const {dashboard} = await publicWalletPage(context,'/extension',url,true);
    console.log(JSON.stringify(await connectPreset(dashboard,url,process.argv[2])));
  } finally { await context.close(); }
})().catch(e => {console.error(e);process.exitCode=1});
"""


def run(home, extension):
    name = "silt-pq-" + secrets.token_hex(5)
    proxy = "silt-test:transport"
    ssh = "silt-test:relay-ssh-local"
    node = "sha256:33aa4cc1d25eb8f870e76f9dcabe3f8e36ba76b5e1913b2bc2e3b0b3cae91fcb"
    for identity in (RPC, BOOT, RELAY, ORIGIN, VALIDATOR, PARTNER):
        command("openssl", "req", "-x509", "-newkey", "ML-DSA-65", "-noenc", "-days", "1",
                "-subj", "/CN=" + identity, "-addext", "subjectAltName=DNS:" + identity,
                "-addext", "basicConstraints=critical,CA:FALSE", "-addext", "keyUsage=critical,digitalSignature",
                "-keyout", home / (identity + ".key"), "-out", home / (identity + ".pem"))
    for key in ("sshd", "client"):
        command("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", home / key)
    (home / "authorized").write_text('from="127.0.0.1",restrict,port-forwarding ' + (home / "client.pub").read_text())
    (home / "known").write_text(RELAY + " " + (home / "sshd.pub").read_text())
    spec = ROOT / "packages/silt-testnet/sdk-testnet-spec.json"
    raw = home / "raw.json"
    raw.write_text(docker("run", "--rm", "--pull=never", "--network", "none", "-i", node, "silt-sdk-node",
                          "build-spec", "--parameters", "/dev/stdin", "--runtime-wasm",
                          "/usr/local/share/silt/runtime.wasm", input_text=spec.read_text()))
    nodespec = ["-v", f"{raw}:/raw:ro"]
    flags = ["silt-sdk-node", "--chain", "/raw", "--base-path", "/tmp/silt-peer", "--no-mdns", "--no-telemetry",
             "--listen-addr", "/ip4/127.0.0.1/tcp/30333", "--rpc-cors", "chrome-extension://" + EXT_ID]
    with ExitStack() as stack:
        def start(role, network, options, image, *args):
            cname = name + "-" + role
            docker("run", "--pull=never", "--cpus=1", "-d", "--name", cname, "--network", network, *options, image, *args)
            stack.callback(docker, "rm", "-f", cname)
            return cname

        docker("network", "create", "--internal", name)
        stack.callback(docker, "network", "rm", name)
        docker("volume", "create", name)
        stack.callback(docker, "volume", "rm", name)
        sockets = ["-v", name + ":/run/silt-link"]
        def gateway(role, ns, host=None, identity=None, trusted=None, variant=None):
            folder = home / (variant or role)
            folder.mkdir()
            if identity:
                (folder / "identity.pem").write_bytes((home / (identity + ".pem")).read_bytes() +
                                                       (home / (identity + ".key")).read_bytes())
            if trusted:
                (folder / "remote.pem").write_bytes((home / (trusted + ".pem")).read_bytes())
            (folder / "gateway.cfg").write_text(config(role, host, EXT_ID if role == "wallet" else None))
            return start(variant or role, "container:" + ns, [*sockets, "-v", f"{folder}:/link:ro"],
                         proxy, "haproxy", "-C", "/link", "-db", "-f", "/link/gateway.cfg")

        def rpc(container, method, params, port=9944):
            script = ("import json,sys,urllib.request;print(json.load(urllib.request.urlopen(urllib.request.Request("
                      "'http://127.0.0.1:'+sys.argv[1], data=sys.argv[2].encode(),"
                      "headers={'Content-Type':'application/json'}),timeout=3))['result'])")
            return docker("exec", container, "python3", "-c", script, str(port),
                          json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params)))

        seed = start("seed", "none", nodespec, node, *flags, "--mine-to", "5GwWXehDKRCMM2cG8CfvZyYpsqXzcrdqF8vir7d7HKhWHTpT", "--mine-until", "4")
        genesis = wait("origin genesis", lambda: rpc(seed, "chain_getBlockHash", [0]), 30)
        peer_id = rpc(seed, "system_localPeerId", [])
        gateway("rpc-origin", seed, RPC, RPC)
        gateway("peer-origin", seed, identity=BOOT)
        edge = start("edge", name, ["--network-alias", RPC, "--network-alias", RELAY, "--network-alias", BOOT,
                     "-v", f"{home/'sshd'}:/host-key:ro", "-v", f"{home/'authorized'}:/authorized:ro"], ssh,
                     "sh", "-ec", "mkdir -p /run/sshd && exec /usr/sbin/sshd -De -h /host-key "
                     "-o PermitRootLogin=prohibit-password -o AuthorizedKeysFile=/authorized "
                     "-o PasswordAuthentication=no -o StrictModes=no -o AllowTcpForwarding=remote")
        start("forward", "container:" + edge, ["-v", f"{MAINNET/'relay-public.cfg'}:/cfg:ro"],
              proxy, "haproxy", "-db", "-f", "/cfg")
        gateway("relay", edge, identity=RELAY, trusted=ORIGIN)
        dial_ns = start("outbound", name, [], ssh, "sleep", "600")
        gateway("tunnel", dial_ns, RELAY, ORIGIN, RELAY)
        ssh_args = ["ssh", "-F", "/dev/null", "-o", "HostKeyAlias=" + RELAY, "-o", "UserKnownHostsFile=/known",
                    "-o", "StrictHostKeyChecking=yes", "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes",
                    "-o", "ExitOnForwardFailure=yes", "-i", "/client-key"]
        identity_mounts = ["-v", f"{home/'client'}:/client-key:ro", "-v", f"{home/'known'}:/known:ro"]
        tunnel = start("ssh", "container:" + dial_ns, [*sockets, *identity_mounts], ssh, *ssh_args,
                       "-nNT", "-o", "ConnectionAttempts=8", "-p", "12222",
                       "-R", "127.0.0.1:18443:/run/silt-link/rpc.sock",
                       "-R", "127.0.0.1:13033:/run/silt-link/peer.sock", "root@127.0.0.1")
        witness = start("witness", name, ["--network-alias", VALIDATOR], node, "sleep", "600")
        gateway("wallet", witness, RPC, trusted=RPC)
        gateway("peer", witness, BOOT, trusted=BOOT)
        wait("wallet RPC", lambda: rpc(witness, "chain_getBlockHash", [0], 19946) == genesis, 35)
        follower = start("follower", "container:" + witness, nodespec, node, *flags,
                         "--reserved-only", "--reserved-nodes", "/ip4/127.0.0.1/tcp/30335/p2p/" + peer_id)
        block = wait("mined block", lambda: (h if (h := rpc(seed, "chain_getBlockHash", [4])) != "None" else None), 90)
        wait("peer synchronized block 4", lambda: rpc(follower, "chain_getBlockHash", [4]) == block, 60)
        # Check the actual public listeners. These attempts only exercise TLS
        # negotiation with disposable credentials against the isolated fixture.
        probe = start("probe", name, ["-v", f"{home}:/fixture:ro"], proxy, "sleep", "900")

        def refuses(host, port, *options, expected):
            args = ["docker", "exec", "-i", probe, "openssl", "s_client", "-brief", "-verify_return_error",
                    "-connect", f"{host}:{port}", "-tls1_3", "-no_ign_eof", *options]
            proc = subprocess.run(args, input="test\n", capture_output=True, text=True, timeout=25)
            if proc.returncode == 0 or expected not in proc.stderr.lower():
                raise RuntimeError(f"expected {expected} at {host}:{port}: {proc.stderr}")
        def check_endpoint(host, port):
            pin = "/fixture/" + host + ".pem"
            refuses(host, port, "-CAfile", pin, "-verify_hostname", "wrong.silt.test", expected="hostname mismatch")
            refuses(host, port, "-CAfile", "/fixture/" + ORIGIN + ".pem", expected="self-signed")
            refuses(host, port, "-CAfile", pin, "-groups", "X25519", expected="handshake failure")
            refuses(host, port, "-CAfile", pin, "-sigalgs", "ecdsa_secp256r1_sha256", expected="handshake failure")

        for host, port in ((RPC, 443), (BOOT, 30333), (RELAY, 30443)):
            check_endpoint(host, port)
        # With TLS 1.3 a client can complete its side before a server rejects its
        # certificate. Check that no SSH banner is delivered in either case.
        for identity in (None, RPC):
            opts = ["-cert", "/fixture/"+identity+".pem", "-key", "/fixture/"+identity+".key"] if identity else []
            output = subprocess.run(["docker", "exec", "-i", probe, "openssl","s_client","-quiet","-connect",RELAY+":30443","-verify_return_error",
                                     "-CAfile","/fixture/"+RELAY+".pem",*opts],input=b"",capture_output=True,timeout=25)
            if output.returncode == 0 or b"SSH-" in output.stdout or b"alert" not in output.stderr:
                raise RuntimeError("relay client authentication failed its negative control")
        bypass = subprocess.run(["docker", "run", "--rm", "--network", name, *identity_mounts, ssh, *ssh_args,
                                 "root@" + RELAY, "true"], capture_output=True, text=True, timeout=25)
        if bypass.returncode != 255 or "Permission denied" not in bypass.stderr:
            raise RuntimeError("dedicated SSH key must be rejected on the public SSH path")
        profile = None
        if extension:
            core = (ROOT / "tools/silt-wallet/node_modules/playwright-core").resolve(strict=True)
            profile = json.loads(docker("run", "--rm", "--pull=never", "--network", "container:"+witness,
                "--shm-size=512m", "-v", f"{extension.resolve()}:/extension:ro", "-v", f"{core}:/playwright:ro",
                "-v", f"{ROOT/'packages/silt-testnet/browser_wallet_connect.mjs'}:/browser_wallet_connect.mjs:ro",
                "silt-test:browser-rpc-v32", "node", "-e", BROWSER_CHECK, TEST_BROWSER, genesis, timeout=100))
        docker("stop", "-t", "1", tunnel)
        try:
            rpc(witness, "chain_getBlockHash", [0], 19946)
        except RuntimeError:
            pass
        else:
            raise RuntimeError("wallet RPC still available after the tunnel stopped")
        docker("start", tunnel)
        wait("wallet RPC after reconnect", lambda: rpc(witness, "chain_getBlockHash", [0], 19946) == genesis, 30)
        # Release the two bootstrap nodes before starting the enrolled pair.
        docker("stop", "-t", "5", follower, seed)
        # Enroll two additional identities for a separate native peer session.
        validator_ns = start("validator-node", name, ["--network-alias", PARTNER, *nodespec], node, *flags)
        partner_id = wait("enrolled peer identity", lambda: rpc(validator_ns, "system_localPeerId", []), 30)
        gateway("validator-listen", validator_ns, identity=PARTNER, trusted=VALIDATOR)
        gateway("validator-dial", witness, PARTNER, VALIDATOR, PARTNER)
        # A new peer uses an independent database, native listener and RPC port.
        peer_flags = ["/ip4/127.0.0.1/tcp/31333" if arg == "/ip4/127.0.0.1/tcp/30333" else arg for arg in flags]
        enrolled = start("enrolled-node", "container:" + witness, nodespec, node, *peer_flags,
                         "--rpc-port", "19947", "--no-prometheus", "--reserved-only", "--reserved-nodes",
                         "/ip4/127.0.0.1/tcp/31301/p2p/" + partner_id)

        def enrolled_connected():
            return partner_id in rpc(enrolled, "system_peers", [], 19947)

        wait("mutually authenticated native peer", enrolled_connected, 45)
        check_endpoint(PARTNER, 30334)
        return dict(scope="isolated Docker network with disposable identities", genesis=genesis, syncedBlock4=block,
                    enrolledNativePeer=partner_id,
                    tls="TLS 1.3 / X25519MLKEM768 / ML-DSA-65", wallet=profile,
                    refused=["wrong pin", "wrong hostname", "classical group", "classical signature",
                             "missing relay client", "untrusted relay client", "direct public SSH tunnel key"],
                    rpcRecoveredAfterTunnelRestart=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--extension", type=Path, help="unpacked connector build pinned to the fixture genesis")
    parser.add_argument("--output", type=Path, help="save the completed local verification record")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as temp:
        record = json.dumps(run(Path(temp), args.extension), indent=2)
    if args.output:
        args.output.write_text(record + "\n")
    print(record)
