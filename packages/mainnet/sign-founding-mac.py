"""Review and sign the founding release interactively with the founder's offline key."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def sign(folder, key, verifier, pin, expected_digest, genesis, release):
    node = "/opt/homebrew/bin/node"
    openssl = "/opt/homebrew/bin/openssl"
    public = folder / "release-public.pem"
    manifest = folder / "release.json"
    signature = folder / "release.sig"
    actual_pin = subprocess.check_output([node, verifier, "fingerprint", "--public-key", public], text=True).strip()
    if actual_pin != pin or not re.fullmatch(r"[0-9a-f]{64}", expected_digest):
        raise ValueError("Check the release public-key fingerprint and the expected manifest SHA-256.")
    exact = manifest.read_bytes()
    if hashlib.sha256(exact).hexdigest() != expected_digest:
        raise ValueError("The manifest differs from the fingerprint of the inventory you reviewed.")
    common = ["--mainnet-genesis", "--bundle", folder / "artifacts", "--release", release]
    rebuilt = subprocess.check_output([node, verifier, "prepare", *common, "--genesis-hash", genesis,
                                       "--node", "operator.tar", "--runtime", "runtime.wasm",
                                       "--wallet", "wallet", "--genesis", "silt-mainnet.raw.json"])
    if rebuilt != exact:
        raise ValueError("The files or founding network changed after review.")
    print(f"Release: {release}\nGenesis: {genesis}\nManifest SHA-256: {expected_digest}"
          f"\nVerified {len(json.loads(exact)['files'])} release files.", flush=True)
    def verify(path):
        subprocess.run([node, verifier, "verify", *common, "--manifest", manifest,
                        "--signature", path, "--public-key", public, "--pin", pin,
                        "--expected-genesis", genesis], check=True)
    if not signature.exists():
        with tempfile.TemporaryDirectory(dir=folder) as temporary:
            message = Path(temporary) / "reviewed.json"
            message.write_bytes(exact)
            proof = Path(temporary) / "signature"
            print("Enter your release-signing passphrase at the OpenSSL prompt.", flush=True)
            subprocess.run([openssl, "pkeyutl", "-sign", "-rawin", "-inkey", key,
                            "-in", message, "-out", proof], check=True)
            verify(proof)
            os.link(proof, signature)
    verify(signature)
    print("SIGNATURE VERIFIED")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest_sha256", help="expected SHA-256 of the independently reviewed inventory")
    args = parser.parse_args()
    os.umask(0o077)
    try:
        sign(Path.home() / "silt-mainnet/downloads",
             Path.home() / "Silt Release Keys/founding/release-private.pem",
             Path(__file__).resolve().parents[1] / "silt-testnet/release_manifest.mjs",
             "f0dc3f1501c613848a95a58f9f47e10e823f700362b638d9bd172ce37bac690f",
             args.manifest_sha256, "0x3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b",
             "silt-mainnet-v1-linux-arm64")
    except (OSError, ValueError, KeyboardInterrupt, subprocess.CalledProcessError) as error:
        sys.exit(f"Stopped: {error}")
