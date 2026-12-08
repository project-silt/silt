"""Use the installed private extension and siltcli through their pinned TLS transports."""

from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import base64
import hashlib
import json
from pathlib import Path
import shutil
import ssl
import subprocess
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
PORT = 18443
ENDPOINT = f"https://127.0.0.1:{PORT}/"
CARRIER = """global
    maxconn 64
defaults
    mode tcp
    timeout connect 3s
    timeout client 2m
    timeout server 2m
frontend local_clients
    bind 127.0.0.1:18443
    tcp-request inspect-delay 2s
    tcp-request content accept if HTTP
    tcp-request content accept if { req.ssl_hello_type 1 }
    use_backend websocket if HTTP
    default_backend tls
backend websocket
    server browser /tmp/browser.sock
backend tls
    server client /tmp/inner.sock
"""


def run(node, extension, tools, cli_wallet, work, genesis, local, query, step, rpc, keys, *, bonded_funding=None):
    area = work / ("browser-flow" if bonded_funding is None else f"bonded-browser-{time.time_ns()}")
    area.mkdir()
    exchange = area / "exchange"
    exchange.mkdir()
    certs = area / "certs"
    certs.mkdir(mode=0o700)
    cli_home = area / "cli"
    owner = cli_home / "accounts/owner"
    owner.mkdir(parents=True)
    shutil.copy2(keys / "owner", owner / "wallet.key")
    identity = local("address", keys / "owner")
    (owner / "account.json").write_text(
        json.dumps(dict(name="owner", scheme="ML-DSA-65", **identity))
    )
    recipient = local("address", keys / "miner")["address"]

    def issue(label):
        key = certs / (label + ".key")
        pem = certs / (label + ".pem")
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
                "/CN=127.0.0.1",
                "-addext",
                "subjectAltName=IP:127.0.0.1",
                "-addext",
                "basicConstraints=critical,CA:FALSE",
                "-addext",
                "keyUsage=critical,digitalSignature",
                "-keyout",
                key,
                "-out",
                pem,
            ],
            check=True,
            capture_output=True,
        )
        seed_key = subprocess.check_output(
            [
                "openssl",
                "pkey",
                "-in",
                key,
                "-provparam",
                "ml-dsa.output_formats=seed-only",
            ]
        )
        combined = certs / (label + ".combined")
        combined.touch(mode=0o600)
        combined.write_bytes(pem.read_bytes() + seed_key)
        return dict(
            format="silt-private-wallet-v1",
            endpoint=ENDPOINT,
            genesis=genesis,
            cert=base64.b64encode(ssl.PEM_cert_to_DER_cert(pem.read_text())).decode(),
        )

    first, second, wrong = (issue(i) for i in ("a", "b", "wrong"))
    if rpc("state_getRuntimeVersion")["specVersion"] >= 41:
        import sys
        sys.path.insert(0, str(HERE.parent))
        sys.path.insert(0, str(ROOT / "substrate/clients"))
        from private_launcher_tls import pin_wallet_scp_anchor, wallet_profile

        state = dict(endpoint=ENDPOINT, genesis=genesis, browser_wallet_profile="browser-wallet.json")
        pin_wallet_scp_anchor(work / "anchor.json", state, rpc)
        for label, profile in (("a", first), ("b", second), ("wrong", wrong)):
            pem = (certs / (label + ".pem")).read_bytes()
            (area / "observer-rpc.pem").write_bytes(pem)
            state["transport_pins"] = {"observer:rpc": hashlib.sha256(pem).hexdigest()}
            wallet_profile(area, state, lambda path, value: path.write_text(json.dumps(value)))
            profile.update(json.loads((area / "browser-wallet.json").read_bytes()))
    for filename, p in (("profile", first), ("wrong", wrong)):
        (exchange / (filename + ".json")).write_text(json.dumps(p))
    cfg = area / "carrier.cfg"
    cfg.write_text(CARRIER)

    def command(args, **kw):
        return subprocess.check_output(
            ["docker", *map(str, args)], text=True, **kw
        ).strip()

    gateway = node + "-wallet"

    def gateway_up(label):
        command(
            [
                "run",
                "-d",
                "--rm",
                "--pull=never",
                "--name",
                gateway + "-" + label,
                "--network",
                "container:" + node,
                "-v",
                f"{tools / 'silt-pq-origin'}:/origin:ro",
                "-v",
                f"{certs / (label + '.combined')}:/identity:ro",
                "-v",
                f"{cfg}:/carrier.cfg:ro",
                "--entrypoint",
                "sh",
                "silt-test:transport",
                "-ec",
                "/origin -listen /tmp/inner.sock -private-browser-socket /tmp/browser.sock -host 127.0.0.1 -private-port 18443 -identity /identity & exec haproxy -db -f /carrier.cfg",
            ]
        )

    def stop(name):
        subprocess.run(
            ["docker", "stop", "-t", "1", name],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )

    playwright = (ROOT / "tools/silt-wallet/node_modules/playwright-core").resolve(
        strict=True
    )
    browser = node + "-browser"

    def browser_run():
        scenario = HERE / "bonded_browser_wallet.cjs" if bonded_funding else HERE.parent / "private_browser_wallet.cjs"
        return json.loads(
            command(
                [
                    "run",
                    "--rm",
                    "--pull=never",
                    "--name",
                    browser,
                    "--network",
                    "container:" + node,
                    "--shm-size=512m",
                    "-v",
                    f"{extension}:/extension:ro",
                    "-v",
                    f"{playwright}:/playwright:ro",
                    "-v",
                    f"{ROOT / 'packages/silt-testnet/browser_wallet_connect.mjs'}:/browser_wallet_connect.mjs:ro",
                    "-v",
                    f"{scenario}:/check.cjs:ro",
                    "-v",
                    f"{exchange}:/exchange",
                    "silt-test:browser-rpc-v32",
                    "node",
                    "/check.cjs",
                    "/ms-playwright/chromium-1194/chrome-linux/chrome",
                    recipient,
                ],
                timeout=240,
            )
        )

    def cli(*args):
        return json.loads(
            command(
                [
                    "run",
                    "--rm",
                    "--pull=never",
                    "--network",
                    "container:" + node,
                    "-v",
                    f"{ROOT / 'substrate/clients'}:/cli:ro",
                    *(["-v", f"{cli_wallet.resolve()}:/private-wallet:ro", "-e", "SILT_WALLET_BIN=/private-wallet"] if cli_wallet else []),
                    "-v",
                    f"{cli_home}:/home",
                    "-v",
                    f"{certs / 'a.pem'}:/cert:ro",
                    "-v",
                    f"{tools / 'silt-pq-rpc'}:/pq-rpc:ro",
                    "-e",
                    "SILT_RPC_CERT=/cert",
                    "-e",
                    "SILT_PQ_RPC_BIN=/pq-rpc",
                    "--entrypoint",
                    "python3",
                    "silt-sdk:private-pq-v37",
                    "/cli/siltcli",
                    "--json",
                    "--home",
                    "/home",
                    "--account",
                    "owner",
                    "--rpc",
                    ENDPOINT,
                    "--genesis",
                    genesis,
                    *args,
                ],
                timeout=120,
                stderr=subprocess.PIPE,
            )
        )

    def until(future, condition, seconds, produce=False):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if future.done():
                return future.result()
            if condition():
                return
            if produce and rpc("author_pendingExtrinsics"):
                step()
            else:
                time.sleep(0.15)
        raise TimeoutError("private wallet flow timed out")

    with ThreadPoolExecutor(2) as pool, ExitStack() as cleanup:
        gateway_up("a")
        cleanup.callback(stop, gateway + "-a")
        future = pool.submit(browser_run)
        cleanup.callback(stop, browser)
        until(future, lambda: (exchange / "sender").exists(), 90)
        sender = (exchange / "sender").read_text()
        if bonded_funding is not None:
            funding = bonded_funding(sender)
            if funding["state"] != "finalized":
                raise ValueError("funding the private browser account did not finalize")
            (exchange / "funded").touch()
            return future.result(timeout=210)
        status = cli("status")
        if status.get("phase") != "SCP" or status.get("handoff") != "SCP":
            raise ValueError("CLI did not recognize SCP finality")
        if cli_wallet:
            retired = [
                ("bond", "1", "--dry-run"), ("stake", "bond", "1", "--dry-run"),
                ("nominate", "1", recipient, "--dry-run"),
                ("stake", "add", "--chain-stake", "--amount", "1", "--validator", recipient, "--dry-run"),
                ("set-payee", "staked", "--dry-run"), ("stake", "set-payee", "staked", "--dry-run"),
                ("rotate-session", "--dry-run"),
            ]
            refused = []
            for argv in retired:
                try:
                    cli(*argv)
                except subprocess.CalledProcessError as error:
                    if "Native NPoS elections and restaking are closed on SCP" not in error.stderr:
                        raise ValueError(f"unexpected result for retired command {argv}: {error.stderr}") from error
                    refused.append(" ".join(argv).replace(recipient, "ADDRESS"))
                else:
                    raise ValueError(f"obsolete NPoS command passed v41 preflight: {argv}")
            preview = cli("participate","--dry-run")
            assert preview["state"] == "preview" and preview["total_grains"] == 10000100000
            plan = cli("subnet","set-buy-plan","SCPT","25","--max-price","3","--max-spend","0.1","--dry-run")
            assert "SCP attendance" in plan["effect"]
        funding = pool.submit(cli, "transfer", "10.1" if cli_wallet else "0.05", "--to", sender, "--yes")
        until(funding, lambda: False, 90, True)
        funded = funding.result()
        if not (funded.get("state") == "finalized" or funded.get("finalized")):
            raise ValueError("CLI funding did not finalize")
        stop(gateway + "-a")
        gateway_up("b")
        cleanup.callback(stop, gateway + "-b")
        tmp = exchange / "next"
        tmp.write_text(json.dumps(second))
        tmp.rename(exchange / "rotated.json")
        result = until(future, lambda: False, 95, True)
    if cli_wallet:
        result["cliParticipationPreview"] = preview
        result["cliAttendancePlanPreview"] = plan
        result["retiredNativeCommandsRejected"] = refused
        browser_account = local("decode-address", sender)["account"]
        joins, plans = result["scpActions"]
        if (joins["kind"], plans["kind"]) != ("stake", "plan"):
            raise ValueError("expected independent browser enrollment and purchase receipts")
        for row in (joins, plans):
            if rpc("chain_getBlockHash", int(row["height"])) != row["block"] or int(row["fee"]) != 100000:
                raise ValueError("browser attendance receipt differs from the certified chain")
        at = plans["block"]
        wire = rpc("state_call", "SiltScpApi_wallet_state", "0x"+browser_account, at)
        encoded = bytes.fromhex(wire.removeprefix("0x"))
        if (len(encoded) != 8 or encoded[:3] != bytes([1,0,1]) or encoded[7] != 1
                or int.from_bytes(encoded[3:7], "little") != int(joins["height"])):
            raise ValueError(f"unexpected browser enrollment and purchase state at {at}: {wire}, receipts {result['scpActions']}")
        result["attendanceStateAtPlan"] = wire
    transfer = result["transfer"]
    body = rpc("chain_getBlock", transfer["block"])["block"]
    parent = body["header"]["parentHash"]
    if rpc("chain_getBlockHash", int(transfer["height"])) != transfer["block"]:
        raise ValueError("noncanonical browser receipt")
    if transfer.get("error") or int(transfer["fee"]) != 100_000:
        raise ValueError("unexpected browser dispatch result or fee")
    extrinsics = [bytes.fromhex(xt.removeprefix("0x")) for xt in body["extrinsics"]]
    if (
        sum(
            "0x" + hashlib.blake2b(xt, digest_size=32).hexdigest() == transfer["hash"]
            for xt in extrinsics
        )
        != 1
    ):
        raise ValueError(
            "browser transaction does not occur exactly once in the finalized block"
        )
    for addr, delta in (
        (sender, -10_000_000 - int(transfer["fee"])),
        (recipient, 10_000_000),
    ):
        account = local("decode-address", addr)["account"]
        q = {"Account": {"account": list(bytes.fromhex(account.removeprefix("0x")))}}
        before, after = query(q, parent), query(q, transfer["block"])
        if after["free"] - before["free"] != delta or after["nonce"] - before[
            "nonce"
        ] != int(addr == sender):
            raise ValueError("browser receipt disagrees with finalized funds")
    result.update(
        cliFunding=funded,
        cliConsensus=status["phase"],
        runtime=rpc("state_getRuntimeVersion", transfer["block"])["specVersion"],
        gatewaySha256=hashlib.sha256(
            (tools / "silt-pq-origin").read_bytes()
        ).hexdigest(),
        initialCertSha256=hashlib.sha256(base64.b64decode(first["cert"])).hexdigest(),
        rotatedCertSha256=hashlib.sha256(base64.b64decode(second["cert"])).hexdigest(),
        walletTransportSha256=hashlib.sha256(
            (extension / "silt-pq/client.wasm").read_bytes()
        ).hexdigest(),
    )
    return result
