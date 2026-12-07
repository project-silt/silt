"""Persistent pair-pinned peer and RPC gateways for the private Docker launcher."""
import base64
import hashlib
import json
import sys
import ssl
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


PROFILE = "pq-tls-v1"
ROLE_NAMES = ("v1", "v2", "v3", "v4", "observer")
SUITE = "ssl-min-ver TLSv1.3 ssl-max-ver TLSv1.3 curves X25519MLKEM768 sigalgs mldsa65"
DEFAULTS = """global
    maxconn 512
defaults
    mode tcp
    timeout connect 4s
    timeout client 1h
    timeout server 1h
"""


def hostname(role):
    return role + ".silt-private.test"


def leaf(folder, kind, role):
    host = hostname(role)
    # Only the RPC leaf is also expected to be contacted via Docker's host loopback publish.
    sans = "DNS:" + host + (",IP:127.0.0.1" if kind == "rpc" else "")
    cert = folder / (kind + ".crt")
    with tempfile.TemporaryDirectory(dir=folder) as work:
        key = Path(work) / "key"
        subprocess.run(["openssl", "req", "-x509", "-newkey", "ML-DSA-65", "-noenc", "-days", "365",
                        "-subj", "/CN=" + host, "-addext", "subjectAltName=" + sans,
                        "-addext", "basicConstraints=critical,CA:FALSE", "-addext", "keyUsage=critical,digitalSignature",
                        "-keyout", key, "-out", cert], check=True, capture_output=True)
        identity = folder / (kind + ".pem")
        encoded = key.read_bytes()
        if kind == "rpc":
            encoded = subprocess.run(["openssl", "pkey", "-in", key, "-provparam", "ml-dsa.output_formats=seed-only"],
                                     capture_output=True, check=True).stdout
        identity.write_bytes(cert.read_bytes() + encoded)
        identity.chmod(0o600)


def prepare_material(home, state, write_json):
    from cli_container import mount
    from sdk_docker import docker

    target = home / "transport"
    if not target.exists():
        if state.get("transport_pins") or state.get("genesis"):
            raise ValueError("Restore the original private transport identities before restarting.")
        with tempfile.TemporaryDirectory(prefix=".tls-", dir=home) as tmp:
            staged = Path(tmp) / "transport"
            staged.mkdir(mode=0o700)
            # The gateway ships the ML-DSA OpenSSL provider even on hosts with older OpenSSL.
            docker("run", "--rm", "--pull=never", "--network", "none", "--read-only",
                   "--cap-drop", "ALL", "--security-opt", "no-new-privileges",
                   "--user", f"{os.getuid()}:{os.getgid()}", *mount(staged, "/identities"),
                   *mount(Path(__file__).resolve(), "/bootstrap.py", True), state["transport_image"],
                   "python3", "/bootstrap.py")
            staged.rename(target)
    pins = {}
    for role in ROLE_NAMES:
        folder = target / role
        for kind in ("rpc", "peer"):
            cert = (folder / (kind + ".crt")).read_bytes()
            identity = folder / (kind + ".pem")
            if not identity.is_file() or not identity.read_bytes().startswith(cert):
                raise ValueError(f"Restore the matching private {role} {kind} key and certificate.")
            pins[role + ":" + kind] = hashlib.sha256(cert).hexdigest()
    if "transport_pins" in state and state["transport_pins"] != pins:
        raise ValueError("Private transport identity differs from pinned network metadata.")
    state["transport_pins"] = pins
    for role in ROLE_NAMES:
        public = home / (role + "-rpc.pem")
        cert = (target / role / "rpc.crt").read_bytes()
        if public.exists() and public.read_bytes() != cert:
            raise ValueError(f"{role} RPC trust anchor differs from the pinned private network")
        if not public.exists():
            public.write_bytes(cert)
    write_json(home / "network.json", state)


def rotate_rpc(home, state, owned, save, write_json):
    """Finish one serialized rotation; up retries any interruption using the same candidate."""
    from cli_container import mount
    from sdk_docker import docker

    if not state.get("browser_wallet_profile") or not state["ready"]:
        raise ValueError("Rotate an initialized browser-capable private network")
    folder = home / "transport" / "observer"
    pending = home / ".observer-rpc-rotation"
    if not pending.exists():
        prepare_material(home, state, write_json)
        with tempfile.TemporaryDirectory(dir=home) as tmp:
            candidate = Path(tmp) / "candidate"
            candidate.mkdir(mode=0o700)
            docker("run", "--rm", "--pull=never", "--network", "none", "--read-only",
                   "--cap-drop", "ALL", "--security-opt", "no-new-privileges",
                   "--user", f"{os.getuid()}:{os.getgid()}", *mount(candidate, "/identities"),
                   *mount(Path(__file__).resolve(), "/bootstrap.py", True), state["transport_image"],
                   "python3", "/bootstrap.py", "--observer-rpc")
            write_json(candidate / "rotation.json", {
                "genesis": state["genesis"], "previous": state["transport_pins"]["observer:rpc"],
                "next": hashlib.sha256((candidate / "rpc.crt").read_bytes()).hexdigest(),
            })
            candidate.rename(pending)
    rotation = json.loads((pending / "rotation.json").read_bytes())
    cert = (pending / "rpc.crt").read_bytes()
    identity = (pending / "rpc.pem").read_bytes()
    if (rotation["genesis"] != state["genesis"] or state["transport_pins"]["observer:rpc"] not in
            (rotation["previous"], rotation["next"]) or not identity.startswith(cert) or
            hashlib.sha256(cert).hexdigest() != rotation["next"]):
        raise ValueError("Pending RPC rotation differs from the pinned private network")
    name = state["nodes"]["observer"]["container"] + "-rpc"
    if owned(state, "container", name):
        docker("rm", "-f", name)
    save(folder / "rpc.crt", cert)
    save(folder / "rpc.pem", identity)
    save(home / "observer-rpc.pem", cert)
    state["transport_pins"]["observer:rpc"] = rotation["next"]
    write_json(home / "network.json", state)


def browser_profile(endpoint, genesis, cert):
    return {
        "format": "silt-private-wallet-v1", "endpoint": endpoint, "genesis": genesis,
        "cert": base64.b64encode(ssl.PEM_cert_to_DER_cert(cert.decode("ascii"))).decode("ascii"),
    }


def wallet_profile(home, state, write_json):
    cert = (home / "observer-rpc.pem").read_bytes()
    if hashlib.sha256(cert).hexdigest() != state["transport_pins"]["observer:rpc"]:
        raise ValueError("Private observer RPC certificate differs from its pinned identity")
    profile = browser_profile(state["endpoint"], state["genesis"], cert)
    if state.get("wallet_scp_anchor"):
        profile["scp"] = state["wallet_scp_anchor"]
        if state.get("wallet_consensus"):
            profile["consensus"] = state["wallet_consensus"]
    write_json(home / state["browser_wallet_profile"], profile)


def pin_wallet_scp_anchor(path, state, rpc):
    from scp_handoff.roster_commitment import commitment
    from sdk_wallet import SCP_ROSTER_STORAGE
    if path.stat().st_size > 1_048_576:
        raise ValueError("SCP trust profile exceeds 1 MiB")
    anchor = json.loads(path.read_bytes())
    old = state.get("wallet_scp_anchor")
    if old is not None and old != anchor:
        raise ValueError("The founding quorum or terminal differs from the saved wallet trust profile")
    if "0x" + anchor["genesis"] != state["genesis"]:
        raise ValueError("The SCP wallet profile belongs to a different chain")
    terminal = rpc("chain_getBlockHash", 400000)
    if terminal != "0x" + anchor["terminal"] or rpc("state_getRuntimeVersion", terminal).get("specName") != "silt-scp-lab":
        raise ValueError("The SCP wallet profile differs from the terminal checkpoint")
    expected = commitment(anchor)
    roster = rpc("state_getStorage", SCP_ROSTER_STORAGE, state["genesis"])
    if roster is None:
        storage_key = "0x" + b"silt/private-scp/pow-transition/v1".hex()
        record = bytes.fromhex((rpc("state_getStorage", storage_key, terminal) or "").removeprefix("0x"))
        height = int.from_bytes(record[32:36], "little")
        if (len(record) != 132 or record[:32].hex() != anchor["genesis"] or height >= 400000 or
                rpc("chain_getBlockHash", height) != "0x" + record[36:68].hex()):
            raise ValueError("The private PoW transition record does not identify this chain")
        roster = "0x" + record[-32:].hex()
    if roster != "0x" + expected:
        raise ValueError("The SCP wallet profile differs from the authorized roster")
    if rpc("state_getRuntimeVersion", terminal).get("specVersion") == 45:
        from scp_handoff.roster_commitment import bonded_founder
        bonded_founder({key: anchor[key] for key in ("threshold", "publicKeys")})
        if "successor" in anchor:
            raise ValueError("bonded wallet profile cannot include static successors")
        state["wallet_consensus"] = "bonded-v45"
    state["wallet_scp_anchor"] = anchor


def wallet_rpc_config(port, browser):
    if not browser:
        return f"""listen wallet_rpc
    bind :{port}
    server origin /link/rpc-tls.sock"""
    return f"""frontend wallet_rpc
    bind :{port}
    tcp-request inspect-delay 3s
    tcp-request content accept if {{ req.len ge 4 }}
    use_backend browser_carrier if {{ req.payload(0,4) -m bin 47455420 }}
    default_backend native_tls
backend browser_carrier
    server browser /link/rpc-browser.sock
backend native_tls
    server origin /link/rpc-tls.sock"""


def gateway_configs(folder, role, state, subnet):
    i = ROLE_NAMES.index(role)
    inner = [DEFAULTS, "listen native_peer\n    bind /link/in.sock mode 660\n    server node 127.0.0.1:30333"]
    edge = [DEFAULTS, wallet_rpc_config(state["port"], role == "observer" and state.get("browser_wallet_profile"))]
    for j, other in enumerate(ROLE_NAMES):
        if i == j:
            continue
        pin = "trust-" + other + ".crt"
        shutil.copyfile(folder.parent / other / "peer.crt", folder / pin)
        ip = subnet.network_address + j + 10
        peer = hostname(other)
        inner.append(f"""listen dial_{other}
    bind 127.0.0.1:{32000+j}
    server edge /link/to-{other}.sock""")
        edge.append(f"""listen accept_{other}
    bind :{31000+j} ssl crt /id/peer.pem ca-file /id/{pin} verify required {SUITE} client-sigalgs mldsa65
    server node /link/in.sock
listen dial_{other}
    bind /link/to-{other}.sock mode 660
    server peer {ip}:{31000+i} ssl crt /id/peer.pem ca-file /id/{pin} verify required verifyhost {peer} sni str({peer}) {SUITE}""")
    (folder / "edge.cfg").write_text("\n".join(edge) + "\n")
    (folder / "inner.cfg").write_text("\n".join(inner) + "\n")


def ensure_companions(home, state, role, network, subnet, owned, label_key, retry_flags):
    from cli_container import mount
    from sdk_docker import docker

    base = state["nodes"][role]["container"]
    label = label_key + "=" + state["instance"]
    proxy = state["transport_image"]
    folder = home / "transport" / role
    gateway_configs(folder, role, state, subnet)
    volume = base + "-link"
    if not owned(state, "volume", volume):
        docker("volume", "create", "--label", label, volume)
    link = ["--mount", f"type=volume,source={volume},target=/link"]
    ns = base + "-ns"
    published = {}
    ports = []
    if role == "observer":
        port = str(state["port"])
        published[port + "/tcp"] = [{"HostIp": "127.0.0.1", "HostPort": port}]
        ports = ["-p", f"127.0.0.1:{port}:{port}"]

    def ensure(name, image, net, args, command, bindings=None):
        info = owned(state, "container", name)
        if not info:
            docker("create", "--pull=never", "--name", name, "--label", label, "--restart", "unless-stopped",
                   "--network", net, "--cap-drop", "ALL", "--security-opt", "no-new-privileges", *args, image, *command)
            info = owned(state, "container", name)
        host = info["HostConfig"]
        expected_net = "container:" + owned(state, "container", ns)["Id"] if net == "container:" + ns else net
        if (info["Image"] != image or host["NetworkMode"] not in {net, expected_net}
                or (host.get("PortBindings") or {}) != (bindings or {}) or info["Config"]["Cmd"] != command):
            raise ValueError(f"Private gateway {name} differs from its pinned image, network or command.")
        if not info["State"]["Running"]:
            docker("start", name)

    ensure(ns, proxy, "none", retry_flags, ["sleep", "infinity"])
    ensure(base + "-inner", proxy, "container:" + ns, [*link, *mount(folder / "inner.cfg", "/cfg", True)],
           ["haproxy", "-db", "-f", "/cfg"])
    origin_command = ["silt-pq-origin", "-listen", "/link/rpc-tls.sock", "-host", hostname(role),
                      "-identity", "/identity.pem", "-private-port", str(state["port"])]
    origin_image = proxy
    upgrading = role == "observer" and state.get("browser_upgrade_pending")
    if role == "observer" and state.get("browser_wallet_profile"):
        origin_image = state.get("browser_rpc_image", proxy)
        if upgrading:
            prior = owned(state, "container", base + "-rpc")
            if prior and prior["Image"] == proxy and prior["Config"]["Cmd"] == origin_command:
                docker("rm", "-f", base + "-rpc")
        origin_command += ["-private-browser-socket", "/link/rpc-browser.sock"]
    ensure(base + "-rpc", origin_image, "container:" + ns, [*link, *mount(folder / "rpc.pem", "/identity.pem", True)],
           origin_command)
    ensure(base + "-edge", proxy, network,
           ["--network-alias", hostname(role), "--ip", str(subnet.network_address + 10 + ROLE_NAMES.index(role)),
            *retry_flags, *ports, *link, *mount(folder, "/id", True)], ["haproxy", "-db", "-f", "/id/edge.cfg"], published)
    if upgrading:
        # A running HAProxy reads its listener configuration only on startup.
        docker("restart", "--time", "3", base + "-edge")


def start_existing(state, role, owned):
    from sdk_docker import docker

    base = state["nodes"][role]["container"]
    for suffix in ("-ns", "-inner", "-rpc", "-edge"):
        name = base + suffix
        info = owned(state, "container", name)
        if not info:
            raise ValueError(f"Missing private gateway {name}; run silt-testnet up to restore it.")
        if not info["State"]["Running"]:
            docker("start", name)


def stop_companions(state, role, owned):
    from sdk_docker import docker

    base = state["nodes"][role]["container"]
    for suffix in ("-edge", "-rpc", "-inner", "-ns"):
        info = owned(state, "container", base + suffix)
        if info and info["State"]["Running"]:
            docker("stop", "--time", "3", base + suffix)


if __name__ == "__main__":
    os.umask(0o077)
    if sys.argv[1:] == ["--observer-rpc"]:
        leaf(Path("/identities"), "rpc", "observer")
        raise SystemExit(0)
    for role in ROLE_NAMES:
        folder = Path("/identities") / role
        folder.mkdir(mode=0o700)
        for kind in ("rpc", "peer"):
            leaf(folder, kind, role)
