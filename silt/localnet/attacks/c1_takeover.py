#!/usr/bin/env python3
"""Review P-1 (C1 takeover) live check; run by c1_takeover.sh. Test keys only."""
import sys
import time

from scalecodec.base import ScaleBytes
from substrateinterface import Keypair, SubstrateInterface

RAO = 10**9
URL, PUB, POP = sys.argv[1], bytes.fromhex(sys.argv[2][2:]), bytes.fromhex(sys.argv[3][2:])
s = SubstrateInterface(url=URL)
alice, one = Keypair.create_from_uri("//Alice"), Keypair.create_from_uri("//One")
keyed, keyless = Keypair.create_from_uri("//Keyed"), Keypair.create_from_uri("//Keyless")
noms = [Keypair.create_from_uri(f"//C1Nom{i}") for i in range(10)]


def submit(who, module=None, fn=None, params=None, call=None):
    call = call or s.compose_call(call_module=module, call_function=fn, call_params=params)
    r = s.submit_extrinsic(s.create_signed_extrinsic(call=call, keypair=who), wait_for_inclusion=True)
    name = f"{call.call_module['name']}.{call.call_function['name']}"
    print(f"  {name}: {'ok' if r.is_success else r.error_message}", flush=True)
    if not r.is_success:
        sys.exit(1)


def era():
    v = s.query("Staking", "ActiveEra").value
    return v["index"] if v else 0


def wait_eras(n):
    target = era() + n
    while era() < target:
        time.sleep(6)


def validators():
    return s.query("Session", "Validators").value


def compact(n):
    return bytes([n << 2]) if n < 64 else (n << 2 | 1).to_bytes(2, "little") if n < 2**14 else (n << 2 | 2).to_bytes(4, "little")


print("guaranteed:", s.query("Seats", "GuaranteedValidator").value, flush=True)
assert s.query("Seats", "GuaranteedValidator").value == one.ss58_address
assert validators() == [one.ss58_address]
print("phase 1: keyed (3,000 SILT) and keyless (4,000 SILT) candidates, 10 nominators x 500 SILT")
for who, amount in [(keyed, 3_010), (keyless, 4_010)] + [(n, 510) for n in noms]:
    submit(alice, "Balances", "transfer_keep_alive", {"dest": who.ss58_address, "value": amount * RAO})
for who, amount in [(keyed, 3_000), (keyless, 4_000)]:
    submit(who, "Staking", "bond", {"value": amount * RAO, "payee": "Stash"})
    submit(who, "Staking", "validate", {"prefs": {"commission": 0, "blocked": False}})
raw = bytes([35, 7, 0]) + compact(len(PUB)) + PUB + POP  # Seats.set_validator_key(key, pop)
call = s.create_scale_object("Call", data=ScaleBytes(raw))
call.decode()
submit(keyed, call=call)
assert s.query("Session", "NextKeys", [keyed.ss58_address]).value, "keyed candidate has keys"
assert not s.query("Session", "NextKeys", [keyless.ss58_address]).value
for n in noms:
    submit(n, "Staking", "bond", {"value": 500 * RAO, "payee": "Stash"})
    submit(n, "Staking", "nominate", {"targets": [keyed.ss58_address, keyless.ss58_address]})
wait_eras(2)
print(f"era {era()}: validators {validators()}", flush=True)
assert validators() == [one.ss58_address], "TAKEOVER: the guaranteed seat was lost"
print("PASS phase 1: guaranteed seat held against richer keyed and keyless candidates", flush=True)

print("phase 2: keyed candidate chills; One ends its guarantee")
submit(keyed, "Staking", "chill", {})
submit(one, "Seats", "end_guaranteed_seat", {})
assert s.query("Seats", "GuaranteedValidator").value is None
wait_eras(2)
print(f"era {era()}: validators {validators()}", flush=True)
assert validators() == [one.ss58_address], "a keyless candidate was elected"
print("PASS phase 2: keyless candidate never elected, the set is never empty", flush=True)
print("PASS c1_takeover", flush=True)
