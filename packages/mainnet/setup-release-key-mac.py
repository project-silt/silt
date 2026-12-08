"""Create the founding release key and prove recovery from a reconnected SSD."""
import argparse
import os
import plistlib
import secrets
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


OPENSSL = Path("/opt/homebrew/bin/openssl")
NODE = Path("/opt/homebrew/bin/node")
VERIFIER = Path(__file__).resolve().parents[1] / "silt-testnet/release_manifest.mjs"
PRIVATE = "release-private.pem"
PUBLIC = "release-public.pem"


def mounted_ssd(volume):
    if volume.parent != Path("/Volumes") or not volume.is_mount():
        raise ValueError("Mount your external SSD in Finder and check its name under /Volumes.")
    info = plistlib.loads(subprocess.check_output(["/usr/sbin/diskutil", "info", "-plist", volume]))
    if info.get("Internal") is not False or info.get("MountPoint") != str(volume) or not info.get("VolumeUUID"):
        raise ValueError("Choose the mounted external volume itself.")
    return info["VolumeUUID"]


def stage_pair(destination, source=None):
    """Install the whole pair together. Existing key directories are reused."""
    if destination.exists():
        return
    destination.parent.mkdir(mode=0o700, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination.parent) as temp:
        pair = Path(temp) / "key"
        pair.mkdir(mode=0o700)
        if source is None:
            print("Choose a new release passphrase. Enter it twice in Terminal.", flush=True)
            subprocess.run([OPENSSL, "genpkey", "-algorithm", "ML-DSA-65", "-aes-256-cbc",
                            "-out", pair / PRIVATE, "-outpubkey", pair / PUBLIC], check=True)
        else:
            for name in (PRIVATE, PUBLIC):
                shutil.copyfile(source / name, pair / name)
        with (pair / PRIVATE).open("rb") as key:
            if key.readline().strip() != b"-----BEGIN ENCRYPTED PRIVATE KEY-----":
                raise ValueError("Expected an encrypted private PEM.")
        # rename cannot replace a directory containing a prior key.
        pair.rename(destination)


def fingerprint(public):
    return subprocess.check_output([NODE, VERIFIER, "fingerprint", "--public-key", public],
                                   text=True).strip()


def setup(home, volume):
    volume_id = mounted_ssd(volume)
    original = home / "Silt Release Keys" / "founding"
    backup = volume / "Silt Release Backups" / "founding"
    record = home / "silt-mainnet" / "release-public" / PUBLIC
    if not original.exists() and (backup.exists() or record.exists()):
        raise ValueError("A release backup or public record already exists. Recover the original before creating a key.")
    stage_pair(original)
    pin = fingerprint(original / PUBLIC)
    if record.exists() and fingerprint(record) != pin:
        raise ValueError("The saved release fingerprint differs. Keep both keys for inspection.")
    stage_pair(backup, original)
    print(f"Encrypted backup: {backup / PRIVATE}", flush=True)
    input("Eject the SSD in Finder, reconnect it, and press Return when it appears again. ")
    if mounted_ssd(volume) != volume_id:
        raise ValueError("Reconnect the same backup volume and run the command again.")
    with tempfile.TemporaryDirectory(dir=original.parent) as temp:
        restored = Path(temp)
        shutil.copyfile(backup / PRIVATE, restored / PRIVATE)
        if fingerprint(backup / PUBLIC) != pin:
            raise ValueError("The backup public key differs from the original.")
        with (restored / PRIVATE).open("rb") as key:
            if key.readline().strip() != b"-----BEGIN ENCRYPTED PRIVATE KEY-----":
                raise ValueError("The restored private key must be encrypted.")
        if (restored / PRIVATE).read_bytes() != (original / PRIVATE).read_bytes():
            raise ValueError("The encrypted backup differs from the Mac original. Both copies have been preserved.")
        challenge = restored / "challenge"
        signature = restored / "proof.sig"
        challenge.write_bytes(b"Silt release-key recovery check\x00" + secrets.token_bytes(32))
        print("Unlock the restored SSD copy with your saved passphrase.", flush=True)
        subprocess.run([OPENSSL, "pkeyutl", "-sign", "-rawin", "-inkey", restored / PRIVATE,
                        "-in", challenge, "-out", signature], check=True)
        subprocess.run([OPENSSL, "pkeyutl", "-verify", "-rawin", "-pubin", "-inkey", original / PUBLIC,
                        "-in", challenge, "-sigfile", signature], check=True)
    record.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=record.parent) as temp:
        staged = Path(temp) / PUBLIC
        shutil.copyfile(original / PUBLIC, staged)
        try:
            os.link(staged, record)
        except FileExistsError:
            pass
    if fingerprint(record) != pin:
        raise ValueError("The public release record differs from the verified key.")
    print(f"RESTORE VERIFIED — release-signing key\nPublic fingerprint: {pin}\nPublic key: {record}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("volume", type=Path, help="mounted external SSD, e.g. /Volumes/MySSD")
    args = parser.parse_args()
    os.umask(0o077)
    try:
        if not sys.stdin.isatty():
            raise ValueError("Run this command interactively in Terminal while offline.")
        setup(Path.home(), args.volume.resolve(strict=True))
    except (OSError, ValueError, EOFError, KeyboardInterrupt, subprocess.CalledProcessError) as error:
        sys.exit(f"Stopped: {error}. Use the same command and SSD to retry.")
