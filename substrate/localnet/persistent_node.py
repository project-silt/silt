"""Validate a persistent private node's spec and history before execing the SDK."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys


def checked_command(config, volume, role):
    state = json.loads((config / "network.json").read_text())
    node = state["nodes"][role]
    if hashlib.sha256((config / "chain.json").read_bytes()).hexdigest() != state["raw_sha256"]:
        raise ValueError("The raw chain specification differs from the pinned network.")
    options = json.loads((config / (role + ".json")).read_text())
    if options[:5] != ["silt-sdk-node", "--chain", "/launch/chain.json", "--base-path", "/silt/chain"]:
        raise ValueError("The saved startup command selects another executable, spec, or database.")
    if role == "observer" and ("--validator-key" in options or "--mine-to" in options):
        raise ValueError("The observer must have no signing or mining role.")
    chains = volume / "chain/chains" / state["chain_id"]
    if state.get("genesis") and not any(p.is_file() for p in (chains / "paritydb").rglob("*")):
        raise ValueError("Missing persistent chain database. Restore this node's volume.")
    anchored = "--election-anchor" in options
    if state.get("ready") and not anchored:
        raise ValueError("The saved startup command is missing the verified election anchor.")
    if anchored and options[options.index("--election-anchor") + 1] != state.get("anchor"):
        raise ValueError("The saved startup command disagrees with the verified election anchor.")
    if role != "observer" and anchored:
        # A crash during first signing can predate the host's 'ready' write.
        # Fence that window in the validator volume itself before starting.
        account = node["account"]
        genesis = state["genesis"][2:]
        key = volume / "cli/accounts/operator/wallet.key"
        if (
            "--validator-key" not in options
            or options[options.index("--validator-key") + 1] != "/silt/cli/accounts/operator/wallet.key"
        ):
            raise ValueError("The saved signer key location changed.")
        public = json.loads(subprocess.check_output(["silt-wallet", "address", str(key)]))
        if public["account"] != account:
            raise ValueError("This signer key differs from the bonded validator account.")
        history = volume / "vote-history-required"
        witness = state["genesis"] + " " + account + "\n"
        if history.exists() or state.get("ready"):
            if history.exists() and history.read_text() != witness:
                raise ValueError("The original signing volume belongs to a different chain or account.")
            marker = chains / "silt-votes" / account / (genesis + "-" + account + "-closed-v1")
            if not marker.is_file():
                raise ValueError("Missing signing history. Restore the latest matching journal and database.")
            data = marker.read_bytes()
            if len(data) != 100 or data[:64].hex() != genesis + account:
                raise ValueError("Signing history does not match this chain and validator.")
        if not history.exists():
            with history.open("x") as stream:
                stream.write(witness)
                stream.flush()
                os.fsync(stream.fileno())
            directory = os.open(volume, os.O_RDONLY)
            try:
                os.fsync(directory)
            finally:
                os.close(directory)
    return options


if __name__ == "__main__":
    try:
        command = checked_command(Path("/launch"), Path("/silt"), sys.argv[1])
    except (OSError, ValueError, KeyError, IndexError, subprocess.CalledProcessError) as error:
        sys.exit(f"Private node startup stopped: {error}")
    os.execvp(command[0], command)
