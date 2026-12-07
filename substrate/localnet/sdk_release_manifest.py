"""Verify a disposable signed release using the accepted v32 image and unpacked wallet."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
PACKAGES = HERE.parents[1] / "packages/silt-testnet"
TOOL = ["node", str(PACKAGES / "release_manifest.mjs")]


def check(ok, message):
    if not ok:
        raise ValueError(message)


def sha256(path):
    with path.open("rb") as stream:
        digest = hashlib.sha256()
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
        return digest.hexdigest()


def rehearse(wallet_dir, image, root, wallet_inventory_sha256, release):
    case = json.loads((HERE / "verified-sdk-v32-quantum-accounts.json").read_text())["cases"][-1]
    actual_image = subprocess.check_output(["docker", "image", "inspect", "--format", "{{.Id}}", image], text=True).strip()
    check(case["runtime"] == {"specName": "silt-pq", "specVersion": 32}
          and actual_image == case["operatorImage"], "Use the accepted v32 operator image")
    offline = ["docker", "run", "--pull=never", "--rm", "--network", "none", "-i", actual_image]
    bundle = root / "artifacts"
    bundle.mkdir()
    for name, source in (("silt-sdk-node", "/usr/local/bin/silt-sdk-node"), ("runtime.wasm", "/usr/local/share/silt/runtime.wasm")):
        with (bundle / name).open("xb") as dest:
            subprocess.run([*offline, "cat", source], stdout=dest, check=True)
    check(sha256(bundle / "runtime.wasm") == case["wasmSha256"], "Runtime differs from acceptance")
    params = json.loads((PACKAGES / "sdk-testnet-spec.json").read_text())
    params.update(difficulty=600_000, min_launch_validators=4)
    raw = subprocess.check_output([*offline, "silt-sdk-node", "build-spec", "--parameters", "/dev/stdin",
                                  "--runtime-wasm", "/usr/local/share/silt/runtime.wasm"], input=json.dumps(params).encode())
    (bundle / "silt-raw.json").write_bytes(raw.strip() + b"\n")
    check(sha256(bundle / "silt-raw.json") == case["launch"]["rawSpecSha256"], "Genesis differs from acceptance")
    shutil.copytree(wallet_dir, bundle / "wallet", symlinks=True)
    inventory = bundle / "wallet/silt-wxt-inventory.json"
    check(sha256(inventory) == wallet_inventory_sha256, "Wallet inventory differs from browser acceptance")
    expected = json.loads(inventory.read_text())["files"]
    manifest = root / "manifest.json"
    manifest.write_bytes(subprocess.check_output([*TOOL, "prepare", "--bundle", str(bundle), "--release", release,
        "--genesis-hash", case["launch"]["genesis"], "--node", "silt-sdk-node", "--runtime", "runtime.wasm",
        "--wallet", "wallet", "--genesis", "silt-raw.json"]))
    entries = json.loads(manifest.read_text())["files"]
    wallet_entries = {e["path"].removeprefix("wallet/"): e["sha256"] for e in entries if e["path"].startswith("wallet/")}
    check(wallet_entries == {**expected, inventory.name: wallet_inventory_sha256}, "Wallet bytes or completeness differ")
    private, public, signature = (root / name for name in ("disposable.pem", "release-public.pem", "release.sig"))
    subprocess.run(["openssl", "genpkey", "-algorithm", "ML-DSA-65", "-out", private], check=True)
    subprocess.run(["openssl", "pkey", "-in", private, "-pubout", "-out", public], check=True)
    subprocess.run(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", private, "-in", manifest, "-out", signature], check=True)
    pin = subprocess.check_output([*TOOL, "fingerprint", "--public-key", public], text=True).strip()
    verify = [*TOOL, "verify", "--bundle", bundle, "--release", release, "--manifest", manifest, "--public-key", public,
              "--pin", pin, "--signature", signature, "--expected-genesis", case["launch"]["genesis"]]
    subprocess.run(verify, check=True)
    with (bundle / "wallet/background.js").open("ab") as stream:
        stream.write(b"\n")
    denied = subprocess.run(verify, capture_output=True, text=True)
    check(denied.returncode != 0 and "inventory differs" in denied.stderr, "Changed wallet file was accepted")
    return dict(scope="Local disposable artifacts and signing key; no public release or production trust anchor.",
                release=release, imageId=actual_image, genesisHash=case["launch"]["genesis"],
                manifestSha256=sha256(manifest), nodeSha256=sha256(bundle / "silt-sdk-node"), runtimeSha256=case["wasmSha256"],
                rawSpecSha256=case["launch"]["rawSpecSha256"], walletInventorySha256=wallet_inventory_sha256,
                files=len(entries), walletFiles=len(wallet_entries), algorithm="ML-DSA-65",
                opensslSignedNodeVerified=True, changedWalletRejected=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wallet-dir", required=True, type=Path)
    parser.add_argument("--image", default="silt-sdk:quantum-accounts-v32")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-release-rehearsal-") as temporary:
        browser = json.loads((HERE / "verified-browser-quantum-accounts-v32.json").read_text())
        result = rehearse(args.wallet_dir, args.image, Path(temporary), browser["inventorySha256"],
                          "silt-v32-rehearsal-linux-arm64")
    args.output.write_text(json.dumps(result, indent=2) + "\n")
