#!/usr/bin/env python3
"""A13 multi-validator checks (silt/localnet/a13/README.md). Run in the silt-sg-py image:

  docker run --rm --network <net> -v "$PWD:/w:ro" -e SUDO_URI -e STASH_URI silt-sg-py:1 \\
      python /w/a13.py URL COMMAND [ARGS]

Commands:
  status                      era, validators, count, guaranteed stash, best/finalized
  validate                    STASH_URI bonds MIN (or BOND env) and validates (keys: see add_key.sh)
  grow N                      sudo sets ValidatorCount N; waits 2 eras; asserts N validators,
                              the guaranteed stash among them, and finality moving
  handover OUT_URI            OUT chills; waits 2 eras; asserts OUT left, count kept, finality moving
  liveness MINUTES            asserts blocks and finality keep moving for MINUTES (one node down)
  slash STASH                 asserts a deferred slash for STASH is pending (after a double-sign)
  cancel-slash STASH          sudo cancels STASH's pending slash; asserts it is gone
Keys and seeds come from the environment; test accounts only.
"""
import os
import sys
import time

from substrateinterface import Keypair, SubstrateInterface

RAO = 10**9
URL, CMD, ARGS = sys.argv[1], sys.argv[2], sys.argv[3:]
s = SubstrateInterface(url=URL)


def kp(var):
    return Keypair.create_from_uri(os.environ[var]) if not var.startswith("//") else Keypair.create_from_uri(var)


def submit(who, module, fn, params, sudo=False):
    call = s.compose_call(call_module=module, call_function=fn, call_params=params)
    if sudo:
        call = s.compose_call(call_module="Sudo", call_function="sudo", call_params={"call": call})
    r = s.submit_extrinsic(s.create_signed_extrinsic(call=call, keypair=who), wait_for_inclusion=True)
    ok = r.is_success
    if ok and sudo:  # Sudo.sudo succeeds as a transaction even if the inner call fails
        ok = any(e.value["event"]["event_id"] == "Sudid" and "Ok" in str(e.value["event"]["attributes"])
                 for e in r.triggered_events)
    print(f"  {'sudo ' if sudo else ''}{module}.{fn}: {'ok' if ok else (r.error_message or 'inner call failed')}", flush=True)
    if not ok:
        sys.exit(1)


def era():
    v = s.query("Staking", "ActiveEra").value
    return v["index"] if v else 0


def heads():
    best = s.get_block_header()["header"]["number"]
    fin = s.get_block_header(s.get_chain_finalised_head())["header"]["number"]
    return best, fin


def wait_eras(n):
    target = era() + n
    while era() < target:
        time.sleep(6)


def validators():
    return s.query("Session", "Validators").value


def finality_moving(seconds=60):
    _, f0 = heads()
    time.sleep(seconds)
    _, f1 = heads()
    return f1 > f0


def status():
    best, fin = heads()
    print(f"era {era()}  best #{best}  finalized #{fin}")
    print(f"ValidatorCount {s.query('Staking', 'ValidatorCount').value}  "
          f"guaranteed {s.query('Seats', 'GuaranteedValidator').value}")
    for v in validators():
        print("  validator", v)


if CMD == "status":
    status()
elif CMD == "validate":
    who = kp("STASH_URI")
    bond = int(os.environ.get("BOND", "1000"))
    submit(who, "Staking", "bond", {"value": bond * RAO, "payee": "Stash"})
    submit(who, "Staking", "validate", {"prefs": {"commission": 0, "blocked": False}})
    if not s.query("Session", "NextKeys", [who.ss58_address]).value:
        print("  note: no session keys yet; run add_key.sh for this stash (keyless candidates are never elected)")
elif CMD == "grow":
    n = int(ARGS[0])
    submit(kp("SUDO_URI"), "Staking", "set_validator_count", {"new": n}, sudo=True)
    wait_eras(2)
    status()
    vs, g = validators(), s.query("Seats", "GuaranteedValidator").value
    assert len(vs) == n, f"expected {n} validators, got {len(vs)}"
    assert g is None or g in vs, "guaranteed stash missing"
    assert finality_moving(), "finality stalled"
    print(f"PASS grow {n}")
elif CMD == "handover":
    out = kp("OUT_URI") if ARGS and ARGS[0] == "env" else Keypair.create_from_uri(ARGS[0])
    before = len(validators())
    submit(out, "Staking", "chill", {})
    wait_eras(2)
    status()
    vs = validators()
    assert out.ss58_address not in vs, "chilled validator still in the set"
    assert len(vs) == before, f"set size changed {before} -> {len(vs)} (a standby candidate must be ready)"
    assert finality_moving(), "finality stalled"
    print("PASS handover")
elif CMD == "liveness":
    end = time.time() + 60 * float(ARGS[0])
    b0, f0 = heads()
    while time.time() < end:
        time.sleep(30)
        b, f = heads()
        print(f"  best #{b} finalized #{f}", flush=True)
    b1, f1 = heads()
    assert b1 > b0 and f1 > f0, "chain or finality stalled"
    print(f"PASS liveness: +{b1 - b0} blocks, +{f1 - f0} finalized")
elif CMD in ("slash", "cancel-slash"):
    stash = ARGS[0]
    pending = [(k.value, i) for k, v in s.query_map("Staking", "UnappliedSlashes") for i, x in enumerate(v.value)
               if x["validator"] == stash]
    print(f"  pending slashes for {stash}: {pending}")
    assert pending, "no pending slash"
    if CMD == "cancel-slash":
        at, i = pending[0]
        submit(kp("SUDO_URI"), "Staking", "cancel_deferred_slash", {"era": at, "slash_indices": [i]}, sudo=True)
        left = [x for x in (s.query("Staking", "UnappliedSlashes", [at]).value or []) if x["validator"] == stash]
        assert not left, "slash still pending"
    print(f"PASS {CMD}")
else:
    print(__doc__)
    sys.exit(2)
