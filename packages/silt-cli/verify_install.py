"""Verify the installed wheel in a fresh environment outside the checkout."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import secrets
import subprocess
import sys
import tempfile


def verify(wheel, rpc, genesis, *, index_url=None, version=None, sha256=None, rpc_cert=None):
    with tempfile.TemporaryDirectory(prefix="silt-cli-install-") as tmp:
        home = Path(tmp)
        venv = home / "venv"
        env = {"HOME": str(home), "PATH": "/usr/bin:/bin", "SILTCLI_HOME": str(home / "client-home"),
               "PIP_DISABLE_PIP_VERSION_CHECK": "1", "PIP_CONFIG_FILE": os.devnull}
        if rpc_cert:
            env["SILT_RPC_CERT"] = str(Path(rpc_cert).resolve(strict=True))
        subprocess.run([sys.executable, "-m", "venv", venv], cwd=home, env=env, check=True)
        python = venv / "bin/python"
        install = [python, "-m", "pip", "--isolated", "--disable-pip-version-check", "install",
                   "--no-cache-dir", "--no-deps", "--only-binary=:all:"]
        if index_url:
            if not re.fullmatch(r"[A-Za-z0-9.+!]+", version or "") or not re.fullmatch(r"[a-f0-9]{64}", sha256 or ""):
                raise ValueError("index installs require a release version and a lowercase SHA-256 digest")
            requirement = home / "release.txt"
            requirement.write_text(f"project-silt-cli=={version} --hash=sha256:{sha256}\n")
            install += ["--index-url", index_url, "--require-hashes", "-r", requirement]
        else:
            install += ["--no-index", wheel]
        subprocess.run(install, cwd=home, env=env, check=True, stdout=sys.stderr)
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

        help_text = call("--help")
        if "nominate" not in help_text or "weights" not in call("subnet", "--help"):
            raise ValueError("missing expected staking or subnet commands")
        if json.loads(call("--json", "wallet", "list")) != []:
            raise ValueError("expected an empty wallet list on a fresh installation")
        secret = secrets.token_urlsafe(30).encode()
        wallet = json.loads(call("--json", "wallet", "create", password=secret))
        record = json.loads(call("--json", "wallet", "show"))
        if json.loads(call("--json", "wallet", "list")) != [record]:
            raise ValueError("the wallet list differs from the selected account")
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
                   for n in ("silt-wallet", "silt-custody", "silt-pq-rpc")}
        decoded = json.loads(subprocess.check_output([installed / "bin/silt-wallet", "decode-address",
                                                     wallet["address"]], cwd=home, env=env))
        prefixes = json.loads(subprocess.check_output([installed / "bin/silt-custody", "prefixes-v25"],
                                                     cwd=home, env=env))
        if decoded["account"] != wallet["account"] or not prefixes:
            raise ValueError("native helpers failed their account or storage decoding checks")
        if "set-payee" in help_text:
            query = {"StakePayee": {"account": list(bytes.fromhex(wallet["account"]))}}
            wire = json.loads(subprocess.check_output([installed / "bin/silt-wallet", "query-encode"],
                                                      input=json.dumps(query).encode(), cwd=home, env=env))
            if wire != "0x65" + wallet["account"]:
                raise ValueError("the bundled wallet cannot encode the staking reward destination query")
        if venv.resolve() not in installed.resolve().parents:
            raise ValueError("CLI package loaded from outside the fresh environment")
        source = (dict(indexURL=index_url, requirement=f"project-silt-cli=={version}", sha256=sha256)
                  if index_url else dict(wheel=wheel.name, sha256=hashlib.sha256(wheel.read_bytes()).hexdigest()))
        report = dict(**source, host=platform.machine(), macOS=platform.mac_ver()[0], python=platform.python_version(),
                      nativeSha256=helpers, offlineInstallation=not index_url, encryptedRestore=True,
                      incorrectPasswordRejected=True, addressRoundTrip=True, custodyDecoder=True)
        if rpc:
            status = json.loads(call("--rpc", rpc, "--genesis", genesis, "--json", "status"))
            report["network"] = {key: status[key] for key in ("chain", "genesis", "finalized", "phase")}
            validators = json.loads(call("--rpc", rpc, "--genesis", genesis, "--json", "validators"))
            if status.get("genesis") != genesis or validators["genesis"] != genesis:
                raise ValueError("installed client saw a different genesis")
            if status["account"]["id"] != wallet["account"] or status["account"]["freeGrains"] != 0:
                raise ValueError("network status did not show the new unfunded account")
            report["network"].update(specVersion=validators["specVersion"], signingRule=validators["signingRule"],
                                     seats=len(validators["validators"]), newWalletFreeGrains=status["account"]["freeGrains"])
            wrong_genesis = genesis[:-1] + ("0" if genesis[-1] != "0" else "1")
            call("--rpc", rpc, "--genesis", wrong_genesis, "--json", "status", expect_success=False)
            report["network"]["wrongGenesisRejected"] = True
        return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("wheel", type=Path, nargs="?", help="install directly from a local wheel")
    parser.add_argument("--index-url", help="install by project name using this package index")
    parser.add_argument("--version", help="exact published version for an index install")
    parser.add_argument("--sha256", help="trusted digest of the published wheel for this platform")
    parser.add_argument("--rpc")
    parser.add_argument("--genesis")
    parser.add_argument("--rpc-cert", type=Path, help="release-pinned public ML-DSA certificate for HTTPS RPC")
    args = parser.parse_args()
    if bool(args.rpc) != bool(args.genesis):
        parser.error("--rpc and --genesis must be provided together")
    if bool(args.wheel) == bool(args.index_url):
        parser.error("supply either a local wheel or --index-url")
    if not args.index_url and (args.version or args.sha256):
        parser.error("--version and --sha256 apply to index installs")
    print(json.dumps(verify(args.wheel.resolve() if args.wheel else None, args.rpc, args.genesis,
                            index_url=args.index_url, version=args.version, sha256=args.sha256, rpc_cert=args.rpc_cert), indent=2))
