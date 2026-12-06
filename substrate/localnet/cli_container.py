"""Checkout client code and terminal handling for the Docker practice networks."""
import csv
import hashlib
import io
import os
from pathlib import Path
import subprocess
import sys

from sdk_wallet import wallet_password
from silt_subnet import READS


BACKUP_GUARD = """import os, sys
from pathlib import Path
vault, target = map(Path, sys.argv[1:3])
try:
    parent = target.parent.resolve(strict=True)
except OSError as error:
    sys.exit(f"Cannot access the backup directory: {error}")
if not parent.is_relative_to(vault):
    sys.exit("backup directory resolves outside the persistent wallet vault")
os.execvp(sys.argv[3], sys.argv[3:])
"""


def mount(src, dest, readonly=False):
    spec = io.StringIO()
    fields = ["type=bind", f"src={src}", f"dst={dest}"]
    csv.writer(spec).writerow([*fields, "readonly"] if readonly else fields)
    return ["--mount", spec.getvalue().rstrip("\r\n")]


def timed_wallet_image(wallet, root, docker):
    # Keep the selected native wallet codec and add only the pinned Quicknet binding.
    base = docker("image", "inspect", "--format", "{{.Id}}", wallet)
    recipe = root / "packages/silt-testnet/docker/TimedRelay.Dockerfile"
    dockerfile = recipe.read_bytes()
    revision = hashlib.sha256(base.encode() + dockerfile).hexdigest()
    tag = "silt-localnet:timed-" + revision
    if subprocess.run(["docker", "image", "inspect", tag], stdout=subprocess.DEVNULL,
                      stderr=subprocess.DEVNULL).returncode:
        base_tag = "silt-localnet:wallet-" + base.removeprefix("sha256:")
        docker("image", "tag", base, base_tag)
        subprocess.run(["docker", "build", "--build-arg", "SILT_SDK_IMAGE=" + base_tag, "-t", tag, "-"],
                       input=dockerfile, stdout=sys.stderr, check=True)
    return tag


def client_mounts():
    clients = Path(__file__).resolve().parents[1] / "clients"
    mounts = []
    for source in (clients / "siltcli", *sorted(clients.glob("*.py"))):
        mounts.extend(mount(source, "/opt/silt/substrate/clients/" + source.name, True))
    return mounts


def wallet_paths(options, words, vault, host_vault=None):
    """Resolve explicit wallet files before a short-lived container consumes any unlock."""
    grade_output = options is not None and getattr(options, "weights_command", False) and getattr(options, "save_reveal", None)
    if not grade_output and (options is None or options.command != "wallet"):
        return words, [], []
    action = "save-reveal" if grade_output else options.wallet_action
    path = getattr(options, {"encrypt-backup": "output", "verify-backup": "file", "save-reveal": "save_reveal"}.get(action, "request"), None)
    if path is None:
        return words, [], []
    vault = Path(vault)
    output = action in ("encrypt-backup", "save-reveal")
    path = Path(path).expanduser()
    host_request = action in ("approve-release", "accept-steward") and path.is_file()
    if ".." in path.parts and not path.is_absolute() and not host_request:
        raise ValueError(f"use a path inside {vault} without '..', or an absolute input filename")
    target = Path(os.path.normpath(path))
    mounts = []
    if target.is_absolute() and target.is_relative_to(vault):
        pass
    elif host_vault and target.is_absolute() and target.is_relative_to(host_vault):
        target = vault / target.relative_to(host_vault)
    elif not target.is_absolute() and not host_request:
        target = vault / target
    elif grade_output:
        raise ValueError(f"write the private reveal under {vault} in the persistent wallet vault")
    elif output:
        raise ValueError(f"write Docker wallet backups under {vault} or use a relative name there; "
                         "omit --output to save beside the spending key")
    elif vault == Path("/silt/cli") and target.is_relative_to("/launch"):
        pass  # The private network's launch directory is already mounted read-only.
    else:
        source = path.resolve(strict=True)
        if not source.is_file():
            raise ValueError(f"expected a wallet input file: {source}")
        target = Path("/silt-wallet-input")
        mounts = mount(source, target, True)
    # These three offline input operations each accept one file and no action-specific flags.
    # Rebuild the positional argument without accidentally changing an identically named account.
    if not output:
        forwarded = ["--account", options.account, "--wallet-bin", options.wallet_bin, "--timeout", str(options.timeout),
                     "wallet", action, str(target)]
        return [*forwarded, *(["--json"] if options.json else []), *(["--yes"] if getattr(options, "yes", False) else [])], mounts, []
    # Resolve inside the real container too, so a symlink in the vault cannot send the backup
    # into its disposable filesystem. The native wallet exclusively creates and verifies the file.
    flag = "--save-reveal" if grade_output else "--output"
    return [*words, flag, str(target)], [], ["python3", "-c", BACKUP_GUARD, str(vault), str(target)]


def may_unlock(options):
    if getattr(options, "dry_run", False):
        return False
    if options.command == "wallet":
        return options.wallet_action not in (None, "show", "list", "balance") and not getattr(options, "unencrypted", False)
    if options.command == "subnet":
        return options.op not in READS and options.op != "prepare-reveal"
    if options.command == "legacy-wallet":
        return options.wallet_action == "import-bittensor"
    return options.command not in ("election", "market", "mine", "rewards", "stake", "status", "validate", "validators")


def wallet_stdio(options, capture=False):
    if capture:
        return [], [], None
    if "SILT_WALLET_PASSWORD_FD" in os.environ and may_unlock(options):
        if options.command == "legacy-wallet" and options.wallet_action == "import-bittensor":
            raise ValueError("use a terminal for a Bittensor import through Docker, or use standalone siltcli")
        # Forward the unlock over stdin. Keep the secret out of Docker's stored configuration.
        return (["--interactive", "--env", "SILT_WALLET_PASSWORD_FD=3"],
                ["sh", "-c", 'exec 3<&0; exec "$@"', "silt-wallet-unlock"], wallet_password() + "\n")
    terminal = ["--interactive", "--tty"] if sys.stdin.isatty() and sys.stdout.isatty() else []
    return terminal, [], None
