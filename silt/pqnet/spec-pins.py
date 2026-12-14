#!/usr/bin/env python3
"""Add post-quantum key pins to a Silt chain spec, and check that every bootnode has one.

The launch node is PQ-only (silt/PQNET-N1.md): it refuses to start unless every boot, reserved
and sentry node is pinned. Bootnode pins ship inside the chain spec, as the property
`siltPqPeerPins` = {"<peer id>": ["<64-hex pin>", "<optional second pin>"]}, so a fresh node
needs nothing but the signed spec. Properties are not part of genesis: adding pins does not
change the genesis hash.

Each bootnode operator prints its node's pin with
    silt-node pq-pin --chain <spec> --base-path <base>      (or --network-dir <dir>)

Usage:
    spec-pins.py SPEC.json --pin PEER=PIN [--pin PEER=PIN ...] [-o OUT.json]
    spec-pins.py SPEC.json --check
Exit 1 if a pin is malformed, a peer has more than two pins, or a bootnode has none.
"""
import argparse
import json
import re
import sys

PROPERTY = "siltPqPeerPins"
HEX64 = re.compile(r"^[0-9a-f]{64}$")


def bootnode_peers(spec):
    peers = []
    for addr in spec.get("bootNodes") or []:
        parts = addr.strip("/").split("/")
        if "p2p" not in parts or parts.index("p2p") + 1 >= len(parts):
            sys.exit(f"bootnode without /p2p/<peer id>: {addr}")
        if any(p in ("ws", "wss", "quic", "quic-v1", "webrtc", "webrtc-direct") for p in parts):
            sys.exit(f"bootnode is not plain TCP (refused by the node): {addr}")
        peers.append((parts[parts.index("p2p") + 1], addr))
    return peers


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("spec")
    ap.add_argument("--pin", action="append", default=[], metavar="PEER=PIN")
    ap.add_argument("-o", "--out")
    ap.add_argument("--check", action="store_true", help="only check, write nothing")
    a = ap.parse_args()

    with open(a.spec) as f:
        spec = json.load(f)
    props = spec.setdefault("properties", {}) or {}
    spec["properties"] = props
    pins = props.get(PROPERTY, {})
    if not isinstance(pins, dict):
        sys.exit(f"{PROPERTY} must be an object")
    for item in a.pin:
        peer, sep, pin = item.partition("=")
        pin = pin.strip().lower()
        if not sep or not peer or not HEX64.match(pin):
            sys.exit(f"--pin {item!r}: expected <peer id>=<64 hex>")
        have = pins.setdefault(peer, [])
        if pin not in have:
            have.append(pin)
    bad = False
    for peer, have in pins.items():
        if not isinstance(have, list) or not 1 <= len(have) <= 2 or not all(
            isinstance(p, str) and HEX64.match(p) for p in have
        ):
            print(f"{peer}: needs one or two 64-hex pins, has {have!r}", file=sys.stderr)
            bad = True
    for peer, addr in bootnode_peers(spec):
        if peer not in pins:
            print(f"bootnode without a pin: {addr}", file=sys.stderr)
            bad = True
    if bad:
        sys.exit(1)
    props[PROPERTY] = pins
    for peer, have in sorted(pins.items()):
        print(f"{peer}: {', '.join(have)}")
    if a.check:
        print(f"ok: {len(bootnode_peers(spec))} bootnodes, all pinned")
        return
    out = a.out or a.spec
    with open(out, "w") as f:
        json.dump(spec, f, indent=2)
        f.write("\n")
    print(f"wrote {out}")


if __name__ == "__main__":
    main()
