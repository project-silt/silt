"""Import a private launcher's certificate in Chromium, rotate it, and finalize a signed transfer."""
import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import ssl
import subprocess
import tempfile
import time

from sdk_browser_rpc_transport import TEST_BROWSER
from sdk_embedded_rpc import extension_files_sha256, verify_browser_transfer
from sdk_graded_work import Chain, ROOT


def check(home, extension, wallet):
    meta = json.loads((home / "network.json").read_bytes())
    profile_path = home / meta["browser_wallet_profile"]
    profile = json.loads(profile_path.read_bytes())
    endpoint = f"https://127.0.0.1:{meta['port']}/"
    if not meta["ready"] or not meta["chain_id"].startswith("silt_private_") or profile["endpoint"] != endpoint:
        raise ValueError("Use an initialized disposable private launcher")
    env = {**os.environ, "SILT_TESTNET_HOME": str(home)}
    os.environ.update(SILT_RPC_CERT=str(home / "observer-rpc.pem"), SILT_PQ_RPC_BIN=str(wallet.with_name("silt-pq-rpc")))
    chain = Chain(str(wallet), endpoint, profile["genesis"])
    browser_setup = ROOT / "packages/silt-testnet/browser_wallet_connect.mjs"
    browser_check = Path(__file__).with_name("private_browser_wallet.cjs")
    playwright = (ROOT / "tools/silt-wallet/node_modules/playwright-core").resolve(strict=True)
    # The separate recipient earns no finality reward and its key never enters the browser mount.
    with tempfile.TemporaryDirectory() as private, tempfile.TemporaryDirectory() as public, ThreadPoolExecutor(1) as pool:
        receiver_key = Path(private) / "receiver"
        subprocess.run([wallet, "keygen", receiver_key], capture_output=True, check=True)
        recipient = json.loads(subprocess.check_output([wallet, "address", receiver_key]))["address"]
        shared = Path(public).resolve()
        (shared / "profile.json").write_text(json.dumps(profile))
        other = ssl.PEM_cert_to_DER_cert((home / "v1-rpc.pem").read_text())
        (shared / "wrong.json").write_text(json.dumps(dict(profile, cert=base64.b64encode(other).decode())))
        command = [
            "docker", "run", "--rm", "--pull=never", "--network", "container:" + meta["nodes"]["observer"]["container"] + "-edge",
            "--shm-size=512m", "-v", f"{extension}:/extension:ro", "-v", f"{playwright}:/playwright:ro",
            "-v", f"{browser_setup}:/browser_wallet_connect.mjs:ro", "-v", f"{browser_check}:/check.cjs:ro",
            "-v", f"{shared}:/exchange", "silt-test:browser-rpc-v32", "node", "/check.cjs", TEST_BROWSER, recipient,
        ]
        future = pool.submit(subprocess.check_output, command, text=True, timeout=270)
        try:
            deadline = time.monotonic() + 115
            while not (shared / "sender").exists():
                if future.done():
                    raise RuntimeError("Browser ended before funding: " + future.result())
                if time.monotonic() > deadline:
                    raise TimeoutError("Browser did not reach secured dashboard")
                time.sleep(0.25)
            funding = json.loads(subprocess.check_output([
                ROOT / "silt-testnet", "cli", "--node", "v1", "--", "--json", "transfer", "0.05",
                "--to", (shared / "sender").read_text(), "--yes",
            ], text=True, env=env, timeout=120))
            if not (funding.get("state") == "finalized" or funding.get("finalized")):
                raise ValueError("Browser funding failed to finalize")
            subprocess.run([ROOT / "silt-testnet", "up", "--rotate-rpc-certificate", "--yes"],
                           env=env, check=True, timeout=145)
            rotated = json.loads(profile_path.read_bytes())
            (shared / "next.tmp").write_text(json.dumps(rotated))
            (shared / "next.tmp").rename(shared / "rotated.json")
            result = json.loads(future.result())
        except BaseException:
            (shared / "aborted").touch()
            raise
    verify_browser_transfer(result, chain, recipient, 37)
    result.update(
        operatorImage=meta["image"], gatewayImage=meta["transport_image"],
        observerRpcImage=meta.get("browser_rpc_image", meta["transport_image"]),
        runtimeCode=chain.call("state_getStorageHash", "0x3a636f6465", result["transfer"]["block"]),
        initialCertSha256=hashlib.sha256(base64.b64decode(profile["cert"])).hexdigest(),
        rotatedCertSha256=hashlib.sha256(base64.b64decode(rotated["cert"])).hexdigest(),
        extensionFilesSha256=extension_files_sha256(extension),
        builtinTlsSha256=hashlib.sha256((extension / "silt-pq/client.wasm").read_bytes()).hexdigest(),
    )
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("home", "extension", "wallet", "output"):
        parser.add_argument("--" + name, type=Path, required=True)
    args = parser.parse_args()
    result = check(args.home.resolve(), args.extension.resolve(), args.wallet.resolve())
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print("Private browser wallet finalized", result["transfer"]["hash"])
