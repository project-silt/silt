#!/usr/bin/env python3
"""set_key.py URL PUBLIC_HEX POP_HEX: Seats.set_validator_key from STASH_URI (add_key.sh).
STASH_URI is a dev URI (//A13-3): its fixed ML-DSA-65 dev key signs through silt_pq (../pq.py)."""
import os
import sys

from scalecodec.base import ScaleBytes
from substrateinterface import SubstrateInterface

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from pq import PqSigner  # noqa: E402

s = SubstrateInterface(url=sys.argv[1])
pub, pop = bytes.fromhex(sys.argv[2][2:]), bytes.fromhex(sys.argv[3][2:])
who = PqSigner(os.environ["STASH_URI"])
n = len(pub)
compact = bytes([n << 2]) if n < 64 else (n << 2 | 1).to_bytes(2, "little") if n < 2**14 else (n << 2 | 2).to_bytes(4, "little")
seats = 35  # Seats pallet index (runtime construct_runtime!)
call = bytes([seats, 7, 0]) + compact + pub + pop
r = who.submit_call(s.url, "0x" + call.hex())
print("Seats.set_validator_key:", "ok" if r["success"] else r.get("message"))
assert s.query("Session", "NextKeys", [who.ss58_address]).value, "no session keys"
sys.exit(0 if r["success"] else 1)
