#!/usr/bin/env python3
"""Staking flow on the single-validator test chain (Dec 19 test 1), run in the silt-sg-py
image on network silt-npos:

  docker run --rm --network silt-npos -v "$PWD/..:/w:ro" -v silt-npos-target:/target:ro \\
      -e SILT_PQ=/target/release/examples/silt_pq silt-sg-py:1 python /w/npos/staking.py URL

Bob bonds 100 SILT and nominates One; after his nomination is in an era's exposure and that
era ends, anyone pays it out; Bob then unbonds 40 SILT and must have it free at once.
Test keys and dev accounts only: fixed ML-DSA-65 dev keys signed through silt_pq (../pq.py);
Silt refuses classical signers.
"""
import os
import sys
import time

from substrateinterface import SubstrateInterface

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from pq import PqSigner, submit as pq_submit  # noqa: E402

RAO = 10**9
URL = sys.argv[1] if len(sys.argv) > 1 else "ws://silt-npos-v1:9944"
s = SubstrateInterface(url=URL)
bob = PqSigner("//Bob")
one = PqSigner("//One")


def submit(who, module, fn, params):
    return pq_submit(s, who, module, fn, params)


def free(addr):
    return s.query("System", "Account", [addr]).value["data"]["free"]


def era():
    v = s.query("Staking", "ActiveEra").value
    return v["index"] if v else 0


def wait_era(n):
    while era() < n:
        time.sleep(6)
    print(f"era {era()}", flush=True)


print("validators:", s.query("Session", "Validators").value, flush=True)
assert s.query("Session", "Validators").value == [one.ss58_address]
submit(bob, "Staking", "bond", {"value": 100 * RAO, "payee": "Stash"})
submit(bob, "Staking", "nominate", {"targets": [one.ss58_address]})
e0 = era()
target = e0 + 2  # the election at the end of era e0+1 includes Bob
wait_era(target)
others = s.query("Staking", "ErasStakersPaged", [target, one.ss58_address, 0]).value
print("exposure page:", others, flush=True)
assert others and any(o["who"] == bob.ss58_address for o in others["others"]), "Bob not exposed"
wait_era(target + 1)
before = free(bob.ss58_address)
ledger_before = s.query("Staking", "Ledger", [bob.ss58_address]).value["active"]
submit(one, "Staking", "payout_stakers", {"validator_stash": one.ss58_address, "era": target})
after = free(bob.ss58_address)
ledger_after = s.query("Staking", "Ledger", [bob.ss58_address]).value["active"]
reward = (after - before) + (ledger_after - ledger_before)
print(f"Bob's reward for era {target}: {reward} rao", flush=True)
assert reward > 0, "nominator not paid"

before = free(bob.ss58_address)
submit(bob, "Staking", "unbond", {"value": 40 * RAO})
after = free(bob.ss58_address)
ledger = s.query("Staking", "Ledger", [bob.ss58_address]).value
print(f"unbond 40 SILT: free +{(after - before) / RAO:.4f} SILT (fee paid), unlocking {ledger['unlocking']}", flush=True)
assert after - before > 39 * RAO and not ledger["unlocking"], "not instant"
print("PASS staking", flush=True)
