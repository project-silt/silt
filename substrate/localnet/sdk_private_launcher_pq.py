"""Check the ordinary private launcher, every enrolled peer route and the wallet endpoint."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import http.client
import json
import os
from pathlib import Path
import subprocess
import sys
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "substrate/clients"))
from cli_container import mount
ROLES = ("v1", "v2", "v3", "v4", "observer")
GROUP = "X25519MLKEM768"
SIGNATURE = "mldsa65"


def require(ok, message):
    if not ok:
        raise ValueError(message)


def run(args, stdin="", success=True, env=None):
    result = subprocess.run(args, input=stdin, text=True, capture_output=True, env=env, timeout=90)
    output = result.stdout + result.stderr
    require((result.returncode == 0) == success, f"{args[0]} returned {result.returncode}: {output}")
    return result.stdout if success else output


def negotiated(args):
    result = subprocess.run(args, input="", text=True, capture_output=True, timeout=12)
    evidence = result.stdout + result.stderr
    required = ("TLSv1.3", f"Signature type: {SIGNATURE}", f"Negotiated TLS1.3 group: {GROUP}", "Verification: OK")
    require(result.returncode == 0 and all(s in evidence for s in required), evidence)


def refused(args, reason):
    output = run(args, success=False)
    require(reason.lower() in output.lower(), output)
    return reason


def verify(home, helper, reference_operator=None, installed_operator=None):
    state = json.loads((home / "network.json").read_text())
    require(state["transport"] == "pq-tls-v1" and state["ready"], "start a ready v37 private launcher first")
    host = urlsplit(state["endpoint"])
    require(host.scheme == "https" and host.hostname == "127.0.0.1", "requires the dedicated host loopback port")
    nodes = state["nodes"]
    env = dict(os.environ, SILT_TESTNET_HOME=str(home))
    status = json.loads(run([ROOT / "silt-testnet", "status", "--json"], env=env))
    require(all(x["running"] and x["peers"] == len(ROLES)-1 for x in status["nodes"]), "incomplete mesh")
    cli = json.loads(run([ROOT / "silt-testnet", "cli", "--node", "v1", "--", "--json", "status"], env=env))
    require(cli["genesis"] == state["genesis"] and cli["electedCount"] == 4, "wrong wallet chain or election")

    def rpc(method, params, pin="observer", success=True):
        body = json.dumps(dict(id=1, jsonrpc="2.0", method=method, params=params))
        result = run([helper, "--endpoint", state["endpoint"], "--certificate", home / (pin + "-rpc.pem")],
                     body, success=success)
        return json.loads(result)["result"] if success else result

    runtime = rpc("state_getRuntimeVersion", [])
    require((runtime["specName"], runtime["specVersion"]) == ("silt-pq", 37), "wrong runtime")
    require(rpc("chain_getBlockHash", [0]) == state["genesis"], "wrong authenticated genesis")
    require("certificate" in rpc("chain_getBlockHash", [0], "v1", False).lower(), "wrong RPC identity accepted")
    def hashes(image, files):
        output = run(["docker", "run", "--rm", "--pull=never", "--network", "none", image, "sha256sum", *files])
        return {filename: digest for digest, filename in (line.split(None, 1) for line in output.splitlines())}

    files = ["/usr/local/bin/silt-sdk-node", "/usr/local/share/silt/runtime.wasm", "/usr/local/bin/silt-wallet"]
    binaries = hashes(state["image"], files)
    deployed = rpc("state_getStorage", ["0x3a636f6465"])
    require(binaries[files[1]] == hashlib.sha256(bytes.fromhex(deployed.removeprefix("0x"))).hexdigest(),
            "runtime on chain differs from the operator's Wasm")
    if reference_operator:
        reference_operator = run(["docker", "image", "inspect", "-f", "{{.Id}}", reference_operator]).strip()
        require(hashes(reference_operator, files) == binaries, "reference operator artifacts differ")
    binaries.update(hashes(state["image"], ["/usr/local/bin/silt-pq-rpc"]))
    installed = None
    if installed_operator:
        installed_image = run(["docker", "image", "inspect", "-f", "{{.Id}}", installed_operator]).strip()
        require(hashes(installed_image, list(binaries)) == binaries, "installed operator binaries differ")
        current = json.loads(run(["docker", "run", "--rm", "--pull=never", "--network", state["docker_network"],
                                  *mount(home / "observer-rpc.pem", "/rpc.pem", True), "-e", "SILT_RPC_CERT=/rpc.pem",
                                  installed_image, "siltcli", "--rpc", state["docker_endpoint"], "--genesis", state["genesis"],
                                  "--json", "status"]))
        require(current["genesis"] == state["genesis"] and current["electedCount"] == 4, "installed CLI queried wrong chain")
        installed = dict(image=installed_image, sourceMounts=0, phase=current["phase"], finalized=current["finalized"])
    gateway = state["transport_image"]
    origin = hashes(gateway, ["/usr/local/bin/silt-pq-origin"])
    versions = {tool: run(["docker", "run", "--rm", "--pull=never", "--network", "none", gateway, tool, option]).splitlines()[0]
                for tool, option in (("haproxy", "-v"), ("openssl", "version"))}
    peer_opts = ["-cert", "/id/peer.pem", "-key", "/id/peer.pem"]
    def peer_probe(sender, target, enrolled=None):
        receiver = nodes[target]["ip"] + ":" + str(31000 + ROLES.index(enrolled or sender))
        dns = target + ".silt-private.test"
        return ["docker", "exec", "-i", nodes[sender]["container"] + "-edge", "openssl", "s_client",
                "-connect", receiver, "-servername", dns, "-verify_hostname", dns, "-CAfile", f"/id/trust-{target}.crt",
                "-verify_return_error", "-tls1_3", "-brief"]

    routes = [(source, target) for source in ROLES for target in ROLES if source != target]
    both = ["-groups", GROUP, "-sigalgs", SIGNATURE]
    with ThreadPoolExecutor(max_workers=8) as pool:
        list(pool.map(lambda pair: negotiated(peer_probe(*pair) + peer_opts + both), routes))

    peer = peer_probe("v1", "v2")
    reject = dict(
        peerClassicalExchange=refused(peer + peer_opts + ["-groups", "X25519", "-sigalgs", SIGNATURE], "handshake failure"),
        peerClassicalSignature=refused(peer + peer_opts + ["-groups", GROUP, "-sigalgs", "ecdsa_secp256r1_sha256"], "handshake failure"),
        peerNoClientIdentity=refused(peer + both + ["-ign_eof"], "certificate required"),
        peerWrongEnrolledIdentity=refused(peer_probe("v3", "v2", "v1") + peer_opts + both + ["-ign_eof"], "unknown ca"))
    rpc_tls = ["openssl", "s_client", "-connect", host.netloc, "-verify_ip", host.hostname, "-CAfile",
               home / "observer-rpc.pem", "-verify_return_error", "-tls1_3", "-brief"]
    negotiated(rpc_tls + both)
    reject.update(walletClassicalExchange=refused(rpc_tls + ["-groups", "X25519", "-sigalgs", SIGNATURE], "handshake failure"),
                  walletClassicalSignature=refused(rpc_tls + ["-groups", GROUP, "-sigalgs", "ecdsa_secp256r1_sha256"], "handshake failure"),
                  walletWrongPin="certificate verification failed")
    raw = http.client.HTTPConnection(host.hostname, host.port, timeout=5)
    try:
        raw.request("POST", "/", '{"jsonrpc":"2.0","id":1,"method":"system_chain","params":[]}', {"Content-Type":"application/json"})
        reply = raw.getresponse()
        require(reply.status == 400 and b"HTTPS" in reply.read(), "cleartext RPC request was not rejected")
        reject["walletPlainHTTP"] = reply.status
    finally:
        raw.close()

    def interfaces(role):
        name = nodes[role]["container"]
        node, ns, edge = json.loads(run(["docker", "inspect", name, name+"-ns", name+"-edge"]))
        check = lambda cmd: run(["docker", "exec", name, "python3", "-c", cmd]).strip()
        ifaces = json.loads(check("import socket,json,pathlib; "
                                  "print(json.dumps([name for _,name in socket.if_nameindex() "
                                  "if int(pathlib.Path('/sys/class/net', name, 'flags').read_text(),16) & 1]))"))
        require(ifaces == ["lo"] and ns["HostConfig"]["NetworkMode"] == "none", "unexpected native interface")
        require(not node["HostConfig"]["PortBindings"] and node["HostConfig"]["NetworkMode"] in
                ("container:"+ns["Id"], "container:"+name+"-ns"), "native node reachable on an additional interface")
        require(check("import os; print(len(os.listdir('/launch/transport')))") == "0", "node can read gateway secret keys")
        bindings = edge["HostConfig"]["PortBindings"] or {}
        expected = {f"{host.port}/tcp":[{"HostIp":host.hostname, "HostPort":str(host.port)}]} if role == "observer" else {}
        require(bindings == expected and edge["HostConfig"]["NetworkMode"] == state["docker_network"], "extra publication")
        return dict(role=role, activeNativeInterfaces=ifaces, published=bindings)

    with ThreadPoolExecutor(max_workers=5) as pool:
        topology = list(pool.map(interfaces, ROLES))
    ports = [9944, 30333]
    raw_probe = """import json,socket,sys
for address in sys.argv[1:]:
    for port in (9944,30333):
        with socket.socket() as s:
            s.settimeout(2)
            if s.connect_ex((address,port)) == 0: raise SystemExit('native port reachable')
"""
    run(["docker", "exec", nodes["v1"]["container"]+"-edge", "python3", "-c", raw_probe, *[nodes[r]["ip"] for r in ROLES]])
    return dict(scope="Ordinary local silt-testnet up; native CLI, host RPC and enrolled peer TLS", genesis=state["genesis"],
                runtime={"specName":runtime["specName"], "specVersion":runtime["specVersion"]}, image=state["image"],
                verifiedReferenceOperator=reference_operator, artifactSha256=binaries, gatewayOriginSha256=origin,
                installedOperatorCli=installed,
                gatewayVersions=versions, deployedWasmSha256=binaries[files[1]],
                gatewayImage=state["transport_image"], genesisRawSpecSha256=state["raw_sha256"], electedCount=cli["electedCount"],
                firstStaking=state["first_staking_block"], nodes=status["nodes"], authenticatedCliFinalized=cli["finalized"],
                walletEndpoint=state["endpoint"], walletPinPemSha256=hashlib.sha256((home/"observer-rpc.pem").read_bytes()).hexdigest(),
                negotiated=dict(tls="1.3", exchange=GROUP, signature=SIGNATURE, authenticatedPeerDirections=routes),
                refusals=reject, nativePortsRefusedFromBridge=ports, topology=topology)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--home", type=Path, required=True)
    parser.add_argument("--host-helper", type=Path, required=True)
    parser.add_argument("--reference-operator", help="compare node, wallet and Wasm against a locally available reference image")
    parser.add_argument("--installed-operator", help="verify a frozen operator's installed CLI using just the public RPC pin")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    result = verify(args.home.resolve(), args.host_helper, args.reference_operator, args.installed_operator)
    args.output.write_text(json.dumps(result, indent=2) + "\n")
