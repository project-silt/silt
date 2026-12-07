"""Guide one offline Mac steward through creation, backup and recovery."""
import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

BIN = Path(__file__).resolve().parents[2] / "dist/mainnet-tools/bin"


def choose_folder(prompt):
    script = """on run argv
set promptText to (item 1 of argv) as text
set pickedFolder to (choose folder with prompt promptText)
return POSIX path of pickedFolder
end run"""
    result = subprocess.run(["/usr/bin/osascript", "-e", script, prompt], text=True,
                            stdout=subprocess.PIPE, check=True)
    return Path(result.stdout.rstrip("\n")).resolve(strict=True)


def wallet(home, name, action):
    # The reviewed CLI prompts directly in Terminal. This helper receives public JSON.
    env = os.environ.copy()
    env.pop("SILT_WALLET_PASSWORD_FD", None)
    result = subprocess.run([str(BIN / "siltcli"), "--wallet-bin", str(BIN / "silt-wallet"),
                             "--home", str(home), "--account", name, "--json", "wallet", action],
                            env=env, text=True, stdout=subprocess.PIPE, check=True)
    public = json.loads(result.stdout)
    return {field: public[field] for field in ("account", "address")}


def check_volumes(primary, backup):
    if primary.stat().st_dev == backup.stat().st_dev:
        raise ValueError("Those folders are on the same volume. Choose a separate physical backup drive.")


def run(name, primary, backup, public_dir):
    home = primary / "Silt Steward Keys"
    original = home / "accounts" / name
    stored = backup / "Silt Steward Backups" / "accounts" / name
    record = public_dir / f"{name}-public.json"
    if not original.exists() and (stored.exists() or record.exists()):
        raise ValueError("A backup or public record already exists. Select the original steward folder before retrying.")
    if original.exists():
        print("Using the existing steward. Enter its password to verify the original key.")
        identity = wallet(home, name, "verify-backup")
    else:
        print(f"Creating {name} in {home}. Enter a new wallet password twice in Terminal.", flush=True)
        identity = wallet(home, name, "create")
    if record.exists() and json.loads(record.read_text()) != identity:
        raise ValueError("The existing public record belongs to a different key. Keep both originals for inspection.")
    print(f"Original receiving address: {identity['address']}", flush=True)
    if not stored.exists():
        stored.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=stored.parent) as staging:
            copy = Path(staging) / name
            shutil.copytree(original, copy)
            copy.rename(stored)
    print(f"Backup on disk: {stored}")
    input("If the backup is removable, eject it in Finder and reconnect it. Press Return when it is mounted again. ")
    if not stored.is_dir():
        raise ValueError("The backup is unavailable at the displayed path. Reconnect it there and run again.")
    with tempfile.TemporaryDirectory(prefix=".restore-", dir=home) as clean:
        restored = Path(clean) / "accounts" / name
        shutil.copytree(stored, restored)
        print("Enter the saved password to unlock the restored copy.", flush=True)
        recovered = wallet(Path(clean), name, "verify-backup")
        if recovered != identity:
            raise ValueError("The restored key differs from the original.")
    public_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    # Publish exclusively and atomically, including on retries and concurrent runs.
    with tempfile.TemporaryDirectory(dir=public_dir) as staging:
        tmp = Path(staging) / "public.json"
        tmp.write_text(json.dumps(recovered, indent=2) + "\n")
        try:
            os.link(tmp, record)
        except FileExistsError:
            if json.loads(record.read_text()) != recovered:
                raise ValueError("A different public record already exists.")
    print(f"RESTORE VERIFIED — {name}\nRestored address: {recovered['address']}\nPublic record: {record}")


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("name", choices=["steward-1", "steward-2", "steward-3"])
    name = args.parse_args().name
    os.umask(0o077)
    try:
        if not sys.stdin.isatty() or not (BIN / "siltcli").is_file():
            raise ValueError("Run in Terminal on the Mac with the reviewed CLI installed.")
        print("Work offline. Select two folders on separate physical devices. Use the same folders if you retry.")
        primary = choose_folder(f"Choose the folder where the original {name} will live.")
        backup = choose_folder(f"Choose the backup folder for {name} on a separate physical device.")
        check_volumes(primary, backup)
        run(name, primary, backup, Path.home() / "silt-mainnet/steward-public")
    except (OSError, ValueError, EOFError, KeyboardInterrupt, subprocess.CalledProcessError) as error:
        sys.exit(f"Stopped: {error}. Check for RESTORE VERIFIED before using a public record for genesis.")
