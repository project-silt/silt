#!/usr/bin/env python3
"""set_key.py URL PUBLIC_HEX POP_HEX: Seats.set_validator_key from STASH_URI (add_key.sh)."""
import os
import sys

from scalecodec.base import ScaleBytes
from substrateinterface import Keypair, SubstrateInterface

s = SubstrateInterface(url=sys.argv[1])
pub, pop = bytes.fromhex(sys.argv[2][2:]), bytes.fromhex(sys.argv[3][2:])
who = Keypair.create_from_uri(os.environ["STASH_URI"])
n = len(pub)
compact = bytes([n << 2]) if n < 64 else (n << 2 | 1).to_bytes(2, "little") if n < 2**14 else (n << 2 | 2).to_bytes(4, "little")
seats = 35  # Seats pallet index (runtime construct_runtime!)
call = s.create_scale_object("Call", data=ScaleBytes(bytes([seats, 7, 0]) + compact + pub + pop))
call.decode()
r = s.submit_extrinsic(s.create_signed_extrinsic(call=call, keypair=who), wait_for_inclusion=True)
print("Seats.set_validator_key:", "ok" if r.is_success else r.error_message)
assert s.query("Session", "NextKeys", [who.ss58_address]).value, "no session keys"
sys.exit(0 if r.is_success else 1)
