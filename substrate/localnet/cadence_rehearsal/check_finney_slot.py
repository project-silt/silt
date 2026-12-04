"""Check two recorded public blocks. --online also verifies their bodies with curl against canonical history."""
import argparse
import hashlib
import json
import subprocess
from datetime import datetime, timezone
from pathlib import Path


def check(ok, message):
    if not ok:
        raise ValueError(message)


def raw(value):
    return bytes.fromhex(value.removeprefix("0x"))


def decode(block, slot_ms, network):
    header = block["header"]
    height = int(header["number"], 16)
    logs = [raw(log) for log in header["digest"]["logs"]]
    # Both recorded heights fit the four-byte SCALE compact form.
    check(16384 <= height < 2**30 and len(logs) < 64, "unexpected header format")
    encoded = (raw(header["parentHash"]) + (height * 4 + 2).to_bytes(4, "little")
               + raw(header["stateRoot"]) + raw(header["extrinsicsRoot"])
               + bytes([len(logs) * 4]) + b"".join(logs))
    check(hashlib.blake2b(encoded, digest_size=32).digest() == raw(block["hash"]), "header hash mismatch")
    if network == "finney":
        slot_logs = [log for log in logs if log.startswith(b"\x06aura\x20") and len(log) == 14]
        check(len(slot_logs) == 1, "expected one Aura preruntime slot digest")
        slot = int.from_bytes(slot_logs[0][6:], "little")
        timestamp_pallet = 2
    else:
        # Both recorded BABE pre-digests are SecondaryVRF: variant, u32 authority
        # index, u64 slot, and VRF signature. b5 01 encodes their 109-byte length.
        slot_logs = [log for log in logs if log.startswith(b"\x06BABE\xb5\x01\x03") and len(log) == 116]
        check(len(slot_logs) == 1, "expected one BABE SecondaryVRF preruntime digest")
        slot = int.from_bytes(slot_logs[0][12:20], "little")
        timestamp_pallet = 3
    extrinsic = raw(block["timestamp_extrinsic"])
    # Compact length, unsigned v5, Timestamp pallet, set call, six-byte compact moment.
    check(extrinsic[:5] == bytes([40, 5, timestamp_pallet, 0, 11]) and len(extrinsic) == 11,
          "invalid timestamp inherent")
    millis = int.from_bytes(extrinsic[5:], "little")
    check(millis // slot_ms == slot, "timestamp and header slot disagree")
    return height, slot, millis


def rpc(method, params, url):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    reply = subprocess.check_output(["curl", "--fail", "--silent", "--show-error", "--max-time", "15",
                                     "--header", "Content-Type: application/json", "--data-binary", "@-", url],
                                    input=body)
    return json.loads(reply)["result"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--online", action="store_true")
    parser.add_argument("--network", default="finney", choices=["finney", "polkadot"])
    args = parser.parse_args()
    sample = json.loads(Path(__file__).with_name(f"{args.network}-missed-slot.json").read_text())
    slot_ms = 12_000 if args.network == "finney" else 6_000
    check(sample["slot_duration_ms"] == slot_ms, "unexpected slot duration")
    parent, child = sample["blocks"]
    check(child["header"]["parentHash"] == parent["hash"], "blocks are not parent and child")
    url = sample["rpc"]
    if args.online:
        check(rpc("chain_getBlockHash", [0], url) == sample["genesis"], "unexpected genesis")
        finalized = rpc("chain_getFinalizedHead", [], url)
        tip = rpc("chain_getHeader", [finalized], url)
        check(int(tip["number"], 16) >= int(child["header"]["number"], 16), "sample not yet finalized")
    points = []
    for block in (parent, child):
        height, slot, ms = decode(block, slot_ms, args.network)
        if args.online:
            check(rpc("chain_getBlockHash", [height], url) == block["hash"], "canonical hash differs")
            signed = rpc("chain_getBlock", [block["hash"]], url)["block"]
            check(signed["header"] == block["header"] and signed["extrinsics"][0] == block["timestamp_extrinsic"],
                  "RPC header or timestamp differs from sample")
        print(height, slot, datetime.fromtimestamp(ms / 1000, tz=timezone.utc).isoformat())
        points.append((height, slot, ms))
    delta = tuple(b - a for a, b in zip(*points))
    check(delta == (1, 2, 2 * slot_ms), "expected consecutive heights spanning one missed slot")
    print(f'{sample["network"]}: block timestamps differ by {delta[2] // 1000} seconds, '
          f'with one skipped {slot_ms // 1000}-second slot.')


if __name__ == "__main__":
    main()
