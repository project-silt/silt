"""Verify the installed wheel in a fresh environment outside the checkout."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import secrets
import subprocess
import sys
import tempfile


def verify(wheel, rpc, genesis):
    with tempfile.TemporaryDirectory(prefix="silt-cli-install-") as tmp:
        home = Path(tmp)
        venv = home / "venv"
        env = {"HOME": str(home), "PATH": "/usr/bin:/bin", "SILTCLI_HOME": str(home / "client-home"),
               "PIP_DISABLE_PIP_VERSION_CHECK": "1"}
        subprocess.run([sys.executable, "-m", "venv", venv], cwd=home, env=env, check=True)
        python = venv / "bin/python"
        subprocess.run([python, "-m", "pip", "--isolated", "--disable-pip-version-check", "install",
                        "--no-cache-dir", "--no-index", "--no-deps", wheel], cwd=home, env=env, check=True,
                       stdout=sys.stderr)
        cli = venv / "bin/siltcli"

        def call(*args, password=None, expect_success=True):
            cmd = [cli, *args]
            if password is None:
                result = subprocess.run(cmd, env=env, cwd=home, capture_output=True, text=True)
            else:
                r, w = os.pipe()
                try:
                    with os.fdopen(w, "wb") as writer:
                        writer.write(password + b"\n")
                    result = subprocess.run(cmd, env={**env, "SILT_WALLET_PASSWORD_FD": str(r)},
                                            pass_fds=(r,), cwd=home, capture_output=True, text=True)
                finally:
                    os.close(r)
            if (result.returncode == 0) != expect_success:
                raise RuntimeError(f"unexpected exit {result.returncode} for {' '.join(map(str, args))}: {result.stderr}")
            return result.stdout

        if "nominate" not in call("--help") or "weights" not in call("subnet", "--help"):
            raise ValueError("missing expected staking or subnet commands")
        secret = secrets.token_urlsafe(30).encode()
        wallet = json.loads(call("--json", "wallet", "create", password=secret))
        record = json.loads(call("--json", "wallet", "show"))
        key = home / "client-home/accounts/operator/wallet.key"
        if wallet != record or wallet["scheme"] != "ML-DSA-65" or key.stat().st_mode & 0o077:
            raise ValueError("unexpected wallet identity or key permissions")
        proof = json.loads(call("--json", "wallet", "verify-backup", key, password=secret))
        if proof["account"] != wallet["account"] or proof["address"] != wallet["address"]:
            raise ValueError("encrypted backup does not restore the original address")
        call("--json", "wallet", "verify-backup", key, password=secrets.token_bytes(12).hex().encode(),
             expect_success=False)
        installed = Path(subprocess.check_output([python, "-I", "-c",
            "import pathlib, project_silt_cli as c; print(pathlib.Path(c.__file__).parent)"],
            cwd=home, env=env, text=True).strip())
        helpers = {n: hashlib.sha256((installed / "bin" / n).read_bytes()).hexdigest()
                   for n in ("silt-wallet", "silt-custody")}
        decoded = json.loads(subprocess.check_output([installed / "bin/silt-wallet", "decode-address",
                                                     wallet["address"]], cwd=home, env=env))
        prefixes = json.loads(subprocess.check_output([installed / "bin/silt-custody", "prefixes-v25"],
                                                     cwd=home, env=env))
        if decoded["account"] != wallet["account"] or not prefixes:
            raise ValueError("native helpers failed their account or storage decoding checks")
        report = dict(wheel=wheel.name, sha256=hashlib.sha256(wheel.read_bytes()).hexdigest(),
                      host=platform.machine(), macOS=platform.mac_ver()[0], python=platform.python_version(),
                      nativeSha256=helpers, offlineInstallation=True, encryptedRestore=True,
                      incorrectPasswordRejected=True, addressRoundTrip=True, custodyDecoder=True)
        if rpc:
            status = json.loads(call("--rpc", rpc, "--genesis", genesis, "--json", "status"))
            report["network"] = {key: status[key] for key in ("chain", "genesis", "finalized", "phase")}
            validators = json.loads(call("--rpc", rpc, "--genesis", genesis, "--json", "validators"))
            if status.get("genesis") != genesis or validators["genesis"] != genesis:
                raise ValueError("installed client saw a different genesis")
            report["network"].update(specVersion=validators["specVersion"], signingRule=validators["signingRule"],
                                     seats=len(validators["validators"]))
            wrong_genesis = genesis[:-1] + ("0" if genesis[-1] != "0" else "1")
            call("--rpc", rpc, "--genesis", wrong_genesis, "--json", "status", expect_success=False)
            report["network"]["wrongGenesisRejected"] = True
        return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("wheel", type=Path)
    parser.add_argument("--rpc")
    parser.add_argument("--genesis")
    args = parser.parse_args()
    if bool(args.rpc) != bool(args.genesis):
        parser.error("--rpc and --genesis must be provided together")
    print(json.dumps(verify(args.wheel.resolve(), args.rpc, args.genesis), indent=2))
