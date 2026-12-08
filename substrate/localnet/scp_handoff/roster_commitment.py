"""Compute the genesis commitment before a private chain has a genesis or terminal hash."""

from base64 import b64decode, b64encode
from hashlib import sha256
import json
import re
from pathlib import Path
import sys


def roster(config):
    keys = config["publicKeys"]
    threshold = config["threshold"]
    if type(threshold) is not int or not len(keys) // 2 < threshold <= len(keys) <= 64:
        raise ValueError("invalid quorum size")
    digest = sha256(b"silt-scp/roster/v1\0")
    digest.update(threshold.to_bytes(2, "big") + len(keys).to_bytes(2, "big"))
    seen = set()
    for name in sorted(keys):
        label, key = name.encode("utf-8"), b64decode(keys[name], validate=True)
        if (
            not re.fullmatch(rb"[A-Za-z0-9_-]{1,64}", label)
            or len(key) != 1952
            or key in seen
            or b64encode(key).decode() != keys[name]
        ):
            raise ValueError("invalid or repeated validator key")
        seen.add(key)
        digest.update(len(label).to_bytes(2, "big") + label + key)
    return digest.digest()


def commitment(config):
    schedule = [config]
    previous = 400001
    while "successor" in schedule[-1]:
        next_roster = schedule[-1]["successor"]
        height = next_roster["startHeight"]
        if type(height) is not int or not previous < height < 2**32 or len(schedule) > 16:
            raise ValueError("invalid or oversized quorum rotation schedule")
        previous = height
        schedule.append(next_roster)
    digest = roster(schedule[-1])
    for old, new in reversed(list(zip(schedule, schedule[1:]))):
        digest = sha256(b"silt-scp/schedule/v1\0" + roster(old) + new["startHeight"].to_bytes(4,"big") + digest).digest()
    return digest.hex()


def bonded_founder(config):
    if set(config) != {"threshold", "publicKeys"} or config["threshold"] != 1 or set(config["publicKeys"]) != {"founder"}:
        raise ValueError("bonded bootstrap requires one founder and a threshold of one")
    return commitment(config)


def opening(config, height):
    before = []
    current = config
    while "successor" in current and current["successor"]["startHeight"] <= height:
        successor = current["successor"]
        before.append([roster(current).hex(), successor["startHeight"]])
        current = successor
    successor = current.get("successor")
    after = [successor["startHeight"], commitment(successor)] if successor else None
    return dict(threshold=current["threshold"], publicKeys=current["publicKeys"], before=before,
                after=after, start=current.get("startHeight"))


if __name__ == "__main__":
    print(commitment(json.loads(Path(sys.argv[1]).read_bytes())))
