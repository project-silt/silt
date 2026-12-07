"""Export a Silt founder's public identity for review, without submitting a transaction."""
import argparse
import base64
import getpass
import hashlib
import json
import subprocess
from pathlib import Path

from roster_commitment import bonded_founder


def export(directory, wallet):
    record = json.loads((directory / "account.json").read_text())
    public = record.get("public_key")
    if not public:
        password = getpass.getpass("Passphrase for the founding validator account: ")
        response = subprocess.run([wallet, "export-ml-public", directory / "wallet.key"],
                                  input=json.dumps({"password": password}), text=True,
                                  capture_output=True, check=True)
        public = json.loads(response.stdout)["public_key"]
    raw = bytes.fromhex(public)
    account = hashlib.sha384(b"silt-ml-dsa-65-account-v9\0" + raw).digest()[:32].hex()
    if record["scheme"] != "ML-DSA-65" or account != record["account"]:
        raise ValueError("public key does not match this account")
    roster = {"threshold": 1, "publicKeys": {"founder": base64.b64encode(raw).decode()}}
    bonded_founder(roster)
    output = directory / "founder-public.json"
    if output.exists():
        if json.loads(output.read_text()) != roster:
            raise ValueError("a different public founding key is already present")
    else:
        with output.open("x") as f:
            json.dump(roster,f,indent=2)
            f.write("\n")
    return output


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--account-dir", type=Path, default=Path.home()/"silt-mainnet/keys/accounts/founding-validator")
    p.add_argument("--create", action="store_true", help="create a dedicated encrypted account in your terminal if absent")
    p.add_argument("--cli", type=Path, default="siltcli", help="installed Silt CLI for creating a new encrypted account")
    p.add_argument("--wallet-bin", type=Path, required=True)
    args = p.parse_args()
    directory = args.account_dir.expanduser()
    if args.create and not directory.exists():
        if directory.parent.name != "accounts":
            p.error("choose an account under the wallet home's accounts directory")
        subprocess.run([args.cli, "--home", directory.parent.parent, "--account", directory.name,
                        "--wallet-bin", args.wallet_bin, "wallet", "create", "--yes"], check=True)
    print(export(directory, args.wallet_bin))
