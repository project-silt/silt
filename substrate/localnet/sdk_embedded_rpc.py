"""Check the shipped MV3 wallet in a separate container, with disposable identities."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import json
from pathlib import Path
import secrets
import tempfile
import time
from sdk_browser_rpc_transport import certificates, TEST_BROWSER
from sdk_docker import ROOT, docker, wait
from sdk_pq_public_network import EXT_ID, RPC, MAINNET
import base64
import hashlib
import os
import shlex
import ssl
import subprocess

CHECK = """
const {chromium} = require('/playwright');
const fs = require('node:fs/promises');
const { setTimeout: delay } = require('node:timers/promises');
(async () => {
 const {publicWalletPage,connectPreset} = await import('/browser_wallet_connect.mjs');
 const context = await chromium.launchPersistentContext('', {executablePath:process.argv[4],
 headless:true,ignoreDefaultArgs:['--disable-extensions'],
 args:['--headless=new','--disable-extensions-except=/extension','--load-extension=/extension']});
 try {
  const endpoint = new URL('https://rpc.silt.test/');
  const {dashboard,password,manifestSha256} = await publicWalletPage(context,'/extension',endpoint);
  dashboard.on('pageerror',e=>console.error(e));
  const result = await connectPreset(dashboard,endpoint,process.argv[2]).catch(async e=>{
    console.error((await dashboard.locator('body').innerText()).slice(-1800)); throw e; });
  const wrong = await dashboard.evaluate(async cert=>await new Promise((resolve,reject)=>{
    const probe = new Worker(chrome.runtime.getURL('silt-pq/worker.js'));
    probe.onerror = reject;
    probe.onmessage = ({data}) => { probe.terminate(); resolve(data.error); };
    probe.postMessage({id:0, endpoint:'https://rpc.silt.test/', cert, body:'{}'});
  }),process.argv[3]);
  if(!wrong || !/certificate|unknown authority/i.test(wrong)) throw Error('Wrong certificate control: '+wrong);
  const recipient = process.argv[5];
  if (recipient) {
    const sender = await dashboard.getByRole('combobox',{name:'Silt account'}).inputValue();
    if (!/^5[1-9A-HJ-NP-Za-km-z]{46,49}$/.test(sender)) throw Error('Invalid disposable account address');
    await fs.writeFile('/exchange/sender.tmp',sender);
    await fs.rename('/exchange/sender.tmp','/exchange/sender');
    const deadline = Date.now() + 120000;
    while (true) {
      if (Date.now() >= deadline) throw Error('Funding timed out');
      const files = await fs.readdir('/exchange');
      if (files.includes('aborted')) throw Error('Funding failed');
      if (files.includes('funded')) break;
      await delay(250);
    }
    await dashboard.reload();
    await dashboard.locator('#silt-send').click();
    await dashboard.locator('#silt-ticker').selectOption('SILT');
    await dashboard.locator('#silt-to').fill(recipient);
    await dashboard.locator('#silt-amount').fill('0.01');
    await dashboard.locator('#silt-review').click();
    await dashboard.locator('#silt-password').fill(password);
    await dashboard.locator('#silt-confirm').click();
    await dashboard.locator('#silt-receipt').filter({hasText:'Transaction finalized'}).waitFor({timeout:90000});
    const receipt = await dashboard.evaluate(async genesis => {
      const prefix = 'silt:receipt:' + genesis + ':';
      const keys = (await chrome.storage.local.getKeys()).filter(key => key.startsWith(prefix));
      if (keys.length !== 1) throw Error('Expected one finalized account receipt');
      const {hash,block,height,fee,error,kind} = (await chrome.storage.local.get(keys))[keys[0]];
      return {hash,block,height,fee,error,kind};
    }, process.argv[2]);
    result.transfer = {sender,recipient,amount:10000000,...receipt};
  }
  console.log(JSON.stringify({...result,manifestSha256,wrongIdentityRejected:true}));
 } finally { await context.close() }
})().catch(e=>{console.error(e);process.exitCode=1})
"""


def extension_files_sha256(folder):
    files = sorted(path for path in folder.rglob("*") if path.is_file())
    manifest = [(path.relative_to(folder).as_posix(), hashlib.sha256(path.read_bytes()).hexdigest()) for path in files]
    return hashlib.sha256(json.dumps(manifest, separators=(",", ":")).encode()).hexdigest()


def make_leaf(home, name):
    subprocess.run(["openssl", "req", "-x509", "-newkey", "ML-DSA-65", "-noenc", "-days", "1",
                    "-subj", "/CN=" + RPC, "-addext", "subjectAltName=DNS:" + RPC,
                    "-addext", "basicConstraints=critical,CA:FALSE", "-addext", "keyUsage=critical,digitalSignature",
                    "-keyout", home / (name + ".key"), "-out", home / (name + ".pem")], check=True, capture_output=True)


def start_pq_rpc(cleanup, directory, name, network, node_container, *, exercise_downgrades=False):
    """Start the public RPC routes around one node. Tests share its authenticated client and wallet."""
    home = Path(directory).resolve() / "authenticated-rpc"
    home.mkdir(mode=0o700)
    wallet = ROOT / "tools/silt-wallet"
    tools = Path(os.environ.get("SILT_PQ_TOOLS", home / "bin")).resolve()
    if "SILT_PQ_TOOLS" not in os.environ:
        arch = docker("version", "--format", "{{.Server.Arch}}")
        subprocess.run([wallet / "transport/build-native.sh", tools], check=True,
                       env={**os.environ, "GOOS": "linux", "GOARCH": arch})
    certificates(home)
    for name_leaf in ("rpc", "wrong"):
        make_leaf(home, name_leaf)
    private = home / "inner.pem"
    seed_key = subprocess.run(["openssl", "pkey", "-in", home / "rpc.key", "-provparam",
                               "ml-dsa.output_formats=seed-only"], check=True, capture_output=True).stdout
    private.write_bytes((home / "rpc.pem").read_bytes() + seed_key)
    private.chmod(0o600)
    outer = home / "carrier.cfg"
    outer.write_text((MAINNET / "browser-carrier.cfg.in").read_text().replace("@LISTEN@", "0.0.0.0").replace("@RPC_HOST@", RPC))
    volume = name + "-rpc-sockets"
    docker("volume", "create", volume)
    cleanup.callback(docker, "volume", "rm", volume)
    sockets = ["-v", volume + ":/run/silt-tls"]
    def start(role, namespace, mounts, cmd):
        cname = name + "-rpc-" + role
        docker("run", "-d", "--pull=never", "--name", cname, "--network", namespace,
               *mounts, "silt-test:transport", *cmd)
        cleanup.callback(docker, "rm", "-f", cname)
        return cname
    origin = start("origin", "container:" + node_container, [*sockets, "-v", f"{private}:/link/identity.pem:ro",
                   "-v", f"{tools/'silt-pq-origin'}:/origin:ro"], ["/origin", "-host", RPC])
    bridge = start("bridge", "none", [*sockets, "-v", f"{tools/'silt-pq-bridge'}:/bridge:ro"],
                   ["/bridge", "-extension-id", EXT_ID])
    edge = start("carrier", network, [*sockets, "--network-alias", RPC, "-v", f"{home/'identity.pem'}:/link/identity.pem:ro",
                 "-v", f"{outer}:/carrier.cfg:ro"], ["haproxy", "-db", "-f", "/carrier.cfg"])
    client = start("client", network, ["-v", f"{tools/'silt-pq-rpc'}:/client:ro", "-e", "SSL_CERT_FILE=/ca.pem",
                   "-v", f"{home/'ca.pem'}:/ca.pem:ro", "-v", f"{home/'rpc.pem'}:/rpc.pem:ro",
                   "-v", f"{home/'wrong.pem'}:/wrong.pem:ro"], ["sleep", "infinity"])
    for cname in (origin, bridge, edge, client):
        if docker("inspect", "-f", "{{.State.Running}}", cname) != "true":
            output = subprocess.run(["docker", "logs", cname], capture_output=True, text=True)
            raise RuntimeError(f"{cname} stopped: {output.stderr or output.stdout}")
    endpoint = "https://" + RPC + "/"
    command = ["exec", "-i", client, "/client", "--endpoint", endpoint, "--certificate"]
    request = '{"jsonrpc":"2.0","method":"chain_getBlockHash","params":[0],"id":1}'
    genesis = json.loads(docker(*command, "/rpc.pem", input_text=request))["result"]
    try:
        docker(*command, "/wrong.pem", input_text=request)
    except RuntimeError as e:
        if not any(reason in str(e) for reason in ("certificate", "unknown authority")):
            raise
    else:
        raise AssertionError("client accepted an unrelated ML-DSA certificate")
    helper = home / "rpc-client.sh"
    # The signing key never enters this container. Validate and translate the pin path.
    helper.write_text("#!/bin/sh\nset -eu\n" + "test \"$#\" = 4 && test \"$1\" = --endpoint && "
                      "test \"$3\" = --certificate && test \"$4\" = " + shlex.quote(str(home/"rpc.pem")) +
                      " || exit 2\nexec docker exec -i " + shlex.quote(client) +
                      " /client --endpoint \"$2\" --certificate /rpc.pem\n")
    helper.chmod(0o700)

    def browser(expected_genesis, *, fund=None, recipient=None):
        if genesis != expected_genesis:
            raise ValueError("Browser and CLI fixture genesis differ")
        extension_dir = home / "wallet-build"
        env = {**os.environ, "SILT_MAINNET_RPC": endpoint, "SILT_MAINNET_GENESIS": genesis,
               "SILT_MAINNET_RPC_CERT": str(home/"rpc.pem"), "SILT_BUILD_DIR": str(extension_dir)}
        built = subprocess.run(["node", wallet / "scripts/build-silt.mjs"], cwd=wallet, env=env, capture_output=True, text=True)
        if built.returncode:
            raise RuntimeError("Wallet release build failed: " + built.stderr[-2400:])
        extension = extension_dir / "chrome-mv3"
        inventory_path = extension / "silt-wxt-inventory.json"
        inventory = json.loads(inventory_path.read_bytes())["files"]
        for relative, digest in inventory.items():
            if hashlib.sha256((extension / relative).read_bytes()).hexdigest() != digest:
                raise ValueError(f"Installed wallet asset differs from its inventory: {relative}")
        licenses = json.loads((extension / "THIRD-PARTY-LICENSES.json").read_bytes())
        sanitizer, = [entry["version"] for entry in licenses if entry["name"] == "dompurify"]
        core = (wallet / "node_modules/playwright-core").resolve(strict=True)
        check = home / "check.cjs"
        check.write_text(CHECK)
        wrong = base64.b64encode(ssl.PEM_cert_to_DER_cert((home/"wrong.pem").read_text())).decode()
        if bool(fund) != bool(recipient):
            raise ValueError("Supply both a funding callback and a transfer recipient")
        exchange_args = []
        if fund:
            exchange = Path(tempfile.mkdtemp(prefix="public-address-exchange-", dir=home))
            exchange_args = ["-v", f"{exchange}:/exchange"]
        docker_args = ["run", "--rm", "--pull=never", "--network", network, "--shm-size=512m",
                        "-v", f"{extension}:/extension:ro", "-v", f"{core}:/playwright:ro",
                        "-v", f"{home/'ca.pem'}:/ca:ro", "-v", f"{check}:/check.cjs:ro",
                        "-v", f"{ROOT/'packages/silt-testnet/browser_wallet_connect.mjs'}:/browser_wallet_connect.mjs:ro",
                        *exchange_args, "silt-test:browser-rpc-v32", "sh", "-ec",
                        'mkdir -p /root/.pki/nssdb && certutil -N --empty-password -d sql:/root/.pki/nssdb && '
                        'certutil -A -d sql:/root/.pki/nssdb -n test -t "C,," -i /ca && exec node /check.cjs "$@"',
                        "check", genesis, wrong, TEST_BROWSER, *([recipient] if fund else [])]
        if fund:
            with ThreadPoolExecutor(max_workers=1) as pool:
                future = pool.submit(docker, *docker_args, timeout=270)
                try:
                    deadline = time.monotonic() + 105
                    while not (exchange / "sender").exists():
                        if future.done():
                            raise RuntimeError(f"Browser stopped before funding: {future.result()}")
                        if time.monotonic() >= deadline:
                            raise TimeoutError("Browser did not create its public funding address")
                        time.sleep(.25)
                    funding = fund((exchange / "sender").read_text())
                    if funding.get("finalized") is not True or funding["receipt"]["error"] is not None:
                        raise RuntimeError("Browser account funding did not finalize successfully")
                    (exchange / "funded").touch()
                    result = future.result()
                except BaseException:
                    (exchange / "aborted").touch()
                    raise
        else:
            result = docker(*docker_args, timeout=110)
        return {**json.loads(result), "extensionFilesSha256": extension_files_sha256(extension),
                "assetInventorySha256": hashlib.sha256(inventory_path.read_bytes()).hexdigest(),
                "inventoriedAssets": len(inventory), "bundledDOMPurify": sanitizer,
                "builtinTlsSha256": hashlib.sha256((extension/"silt-pq/client.wasm").read_bytes()).hexdigest()}

    controls = {}
    if exercise_downgrades:
        # Substitute only the inner TLS origin. The real outer HTTPS identity,
        # WebSocket carrier, bridge and native wallet client stay connected.
        docker("stop", "-t", "1", origin)
        marker = "silt-downgrade-probe-before-http"
        for role, cert, key, group, sig, expected in [
            ("classic-key-exchange", "rpc.pem", "rpc.key", "X25519", "mldsa65", "handshake failure"),
            ("classic-identity", "leaf.pem", "leaf.key", "X25519MLKEM768", "ecdsa_secp256r1_sha256", "certificate"),
        ]:
            weak = start(role, "none", [*sockets, "-v", f"{home/cert}:/cert:ro", "-v", f"{home/key}:/key:ro"],
                         ["openssl", "s_server", "-unix", "/run/silt-tls/inner-rpc.sock", "-unlink", "-quiet",
                          "-naccept", "1", "-tls1_3", "-groups", group, "-sigalgs", sig, "-cert", "/cert", "-key", "/key"])
            wait("substituted local TLS server", lambda: docker("exec", weak, "test", "-S", "/run/silt-tls/inner-rpc.sock") == "", 10)
            probe = subprocess.run(["docker", *command, "/rpc.pem"], input=marker, capture_output=True, text=True, timeout=24)
            if probe.returncode == 0 or expected not in probe.stderr.lower():
                raise AssertionError(f"{role} control: {probe.stderr}")
            docker("wait", weak, timeout=5)
            recorded = subprocess.run(["docker", "logs", weak], capture_output=True, check=True)
            if not recorded.stderr or recorded.stdout or marker.encode() in recorded.stderr:
                raise AssertionError(f"{role} received application data or missed the TLS handshake")
            controls[role] = {"refused": True, "receivedApplicationBytes": len(recorded.stdout)}
        docker("start", origin)
        readback = json.loads(docker(*command, "/rpc.pem", input_text=request))["result"]
        if readback != genesis:
            raise AssertionError("RPC node differs after restart")

    return {"endpoint": endpoint, "env": {"SILT_PQ_RPC_BIN": str(helper), "SILT_RPC_CERT": str(home / "rpc.pem")},
            "workerRpc": {"carrier": edge, "hostname": RPC, "endpoint": endpoint, "client": tools / "silt-pq-rpc",
                          "certificate": home / "rpc.pem", "outerCa": home / "ca.pem"},
            "genesis": genesis, "browser": browser, "downgrades": controls}


def browser_transfer(route, chain, fund, recipient, expected_version):
    """Sign in the installed wallet, then verify the finalized bytes and balance changes by RPC."""
    result = route["browser"](chain.genesis, fund=fund, recipient=recipient)
    return verify_browser_transfer(result, chain, recipient, expected_version)


def verify_browser_transfer(result, chain, recipient, expected_version):
    transfer = result["transfer"]
    height, block = transfer["height"], transfer["block"]
    if (transfer["error"] is not None or chain.head()[0] < height or
            chain.call("chain_getBlockHash", height) != block):
        raise AssertionError("Browser transfer is missing from finalized history")
    version = chain.call("state_getRuntimeVersion", block)
    if (version["specName"], version["specVersion"], version["transactionVersion"]) != ("silt-pq", expected_version, 1):
        raise AssertionError("Unexpected runtime at browser transfer inclusion")
    body = chain.call("chain_getBlock", block)["block"]
    hashes = ["0x" + hashlib.blake2b(bytes.fromhex(xt[2:]), digest_size=32).hexdigest() for xt in body["extrinsics"]]
    if hashes.count(transfer["hash"]) != 1:
        raise AssertionError("Signed browser extrinsic was not found in its finalized block")
    def balances(address):
        query = {"Account": {"account": chain.account(address)}}
        states = (chain.query(query, checkpoint) for checkpoint in (body["header"]["parentHash"], block))
        return [{key: state[key] for key in ("free", "nonce")} for state in states]
    sender, receiver = balances(transfer["sender"]), balances(recipient)
    if not (transfer["sender"] != recipient and transfer["recipient"] == recipient and
            sender[1]["nonce"] == sender[0]["nonce"] + 1 and
            sender[0]["free"] - sender[1]["free"] == 10_000_000 + int(transfer["fee"]) and
            receiver[1]["free"] - receiver[0]["free"] == 10_000_000):
        raise AssertionError("Finalized balances disagree with the browser transfer")
    transfer.update(specName=version["specName"], specVersion=expected_version, transactionVersion=1,
                    parent=body["header"]["parentHash"], senderBalances=sender, recipientBalances=receiver)
    return result


def run(home, args):
    name = "silt-embedded-" + secrets.token_hex(5)
    spec = ROOT / "packages/silt-testnet/sdk-testnet-spec.json"
    raw = home / "raw.json"
    raw.write_text(docker("run", "--rm", "--network", "none", "-i", args.image, "silt-sdk-node", "build-spec",
                          "--parameters", "/dev/stdin", "--runtime-wasm", "/usr/local/share/silt/runtime.wasm",
                          input_text=spec.read_text()))
    with ExitStack() as cleanup:
        docker("network", "create", "--internal", name)
        cleanup.callback(docker, "network", "rm", name)
        node = name + "-node"
        docker("run","-d","--name", node, "--network", "none","-v", f"{raw}:/raw:ro",args.image,
               "silt-sdk-node","--chain","/raw","--base-path","/tmp/node","--no-telemetry","--no-mdns",
               "--listen-addr","/ip4/127.0.0.1/tcp/30333", "--rpc-methods","safe")
        cleanup.callback(docker, "rm", "-f", node)
        wait("node ready", lambda: docker("exec", node, "python3", "-c",
                                "import socket;socket.create_connection(('127.0.0.1',9944),1);print('ok')"))
        route = start_pq_rpc(cleanup, home, name, name, node, exercise_downgrades=True)
        return {**route["browser"](route["genesis"]), "nativeClientDowngrades": route["downgrades"],
                "nativeWrongIdentityRejected": True, "nodeImage": args.image, "originRestarted": True}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True)
    with tempfile.TemporaryDirectory(prefix="silt-embedded-") as folder:
        print(json.dumps(run(Path(folder).resolve(), parser.parse_args()), indent=2))
