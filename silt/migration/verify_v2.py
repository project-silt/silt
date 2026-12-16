#!/usr/bin/env python3
"""Check a running v2 node against the export it was built from (V2-MIGRATION.md 11-12).

    python3 -I verify_v2.py --rpc http://127.0.0.1:9944 --export export.json \
        --params params.json --report out/genesis-report.json

Reads the node's state at block 0 and checks every rule: the genesis hash, every account's
balance (free + held), that no other account exists, the validator (1,000 SILT bonded,
session key, engine seat and key), the total issuance, `SiltMinted`, `SiltHeightOffset`,
the predecessor record, the legacy ML-DSA records of every old account, the sudo key and
staking's chill threshold, every approved genesis value, that subnet registration is
open from block 1, and that the boot nodes are the approved ones. Then reports the best
and finalized heights and the SILT minted since genesis. Standard library only.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from genesis import (  # noqa: E402
    CHILL_THRESHOLD_KEY,
    CHILL_THRESHOLD_PERCENT,
    MAINNET_BOOT_NODES,
    mainnet_boot_node_problems,
    PREDECESSOR_KEY,
    SUBNET_REGISTRATION_START_KEY,
    GenesisError,
    DRAND_LAST_KEY,
    DRAND_OLDEST_KEY,
    approved_writes,
    drand_writes,
    check_boot_nodes,
    spec_properties,
    SILT_MINTED_KEY,
    decode_predecessor,
    genesis_hash_of,
    plan_genesis,
    raw_top,
    unknown_storage,
)
from siltstate import Reader, Rpc, account_hex, blake2_128, h, ss58_decode, storage_prefix, twox64, unhex  # noqa: E402


def state_diff(chain_keys: list[bytes], get, rebuilt: dict[bytes, bytes]) -> list[str]:
    """Keys (hex) where the chain's genesis state and the rebuilt spec differ: missing on
    either side, or with another value (R-M2)."""
    out = sorted(h(k) for k in set(chain_keys) ^ set(rebuilt))
    out += sorted(h(k) for k in chain_keys if k in rebuilt and get(k) != rebuilt[k])
    return out


def spec_fields_problems(spec: dict, params: dict) -> list[str]:
    """W7 sweep (low): the spec fields outside the genesis hash. Telemetry must be off (no
    node should report to a third party by default), the protocol id must be the one in the
    params, and the boot nodes must pass genesis.py's checks (no Bittensor host, a peer id)."""
    out = []
    if spec.get("telemetryEndpoints") is not None:
        out.append(f"telemetryEndpoints is {spec.get('telemetryEndpoints')!r}, not null")
    if spec.get("protocolId") != params.get("protocol_id"):
        out.append(f"protocolId is {spec.get('protocolId')!r}, not {params.get('protocol_id')!r}")
    try:
        check_boot_nodes(spec.get("bootNodes"))
    except GenesisError as e:
        out.append(str(e))
    # The boot nodes are exactly the approved list in the signed params (W6's nodes on mainnet).
    if spec.get("bootNodes") != params.get("boot_nodes"):
        out.append(f"bootNodes are {spec.get('bootNodes')!r}, not the params' {params.get('boot_nodes')!r}")
    if params.get("network") == "mainnet":
        # GV-1 (W7): an empty approved list fails the check; it never waives it.
        problems = mainnet_boot_node_problems(MAINNET_BOOT_NODES)
        if problems:
            out += problems
        elif spec.get("bootNodes") != MAINNET_BOOT_NODES:
            out.append("bootNodes are not the approved MAINNET_BOOT_NODES")
    return out


def pin_problems(spec: dict, params: dict) -> list[str]:
    """N1: the spec's properties, including siltPqPeerPins, are exactly what genesis.py writes for
    these params (one pin per boot node peer id, checked by genesis.boot_pins)."""
    try:
        want = spec_properties(params)
    except GenesisError as e:
        return [str(e)]
    have = spec.get("properties")
    if have != want:
        return [f"properties are {have!r}, not {want!r} from the params (boot_pins)"]
    return []


def approved_value_problems(get) -> list[str]:
    """Every value Lee approved for genesis (genesis.APPROVED_GENESIS_VALUES) is in the state
    with exactly its approved SCALE bytes."""
    out = []
    for name, key, value in approved_writes():
        have = get(key)
        if have != value:
            out.append(f"{name} is {None if have is None else h(have)}, not {h(value)}")
    return out


def drand_problems(get, params: dict) -> list[str]:
    """The drand anchor is exactly params.drand_round (LastStoredRound and OldestStoredRound),
    or absent when the params pin none."""
    want = {key: value for _, key, value in drand_writes(params)}
    out = []
    for name, key in (("Drand::LastStoredRound", DRAND_LAST_KEY), ("Drand::OldestStoredRound", DRAND_OLDEST_KEY)):
        have = get(key)
        if have != want.get(key):
            out.append(f"{name} is {None if have is None else int.from_bytes(have, 'little')}, not "
                       f"{params.get('drand_round')}")
    return out


def registration_problems(get) -> list[str]:
    """Subnet registration is open from the first v2 block: the start block is written as 0."""
    start = get(SUBNET_REGISTRATION_START_KEY)
    if start != (0).to_bytes(8, "little"):
        return [f"SubnetRegistrationStartBlock is {None if start is None else h(start)}, not 0"]
    return []


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--rpc", required=True)
    ap.add_argument("--rpc-host")
    ap.add_argument("--export", required=True)
    ap.add_argument("--params", required=True)
    ap.add_argument("--report", required=True)
    # G-M1: the expected genesis hash and runtime come from the verifier, not from the report.
    ap.add_argument("--expected-genesis", required=True, help="the genesis hash you expect (0x...)")
    # R-M2: both are required. The code hash comes from the verifier's own (srtool) build of
    # the runtime, and the rebuilt spec from running genesis.py build with that build, the
    # same export and the same params. Every key and value of the chain's genesis state is
    # compared with it, so nothing a tampered spec changes (session keys, payees, ledgers,
    # seats, :heappages, ...) can pass unseen.
    ap.add_argument("--expected-code-sha256", required=True,
                    help="sha256 of the runtime wasm you rebuilt yourself")
    ap.add_argument("--rebuilt-spec", required=True,
                    help="the raw chain spec you rebuilt yourself with genesis.py build")
    # R-L4 (W7): the params hash comes from what Lee signs, not from the predecessor record
    # of the spec under test (which a tampered spec would write to match its own params).
    ap.add_argument("--expected-params-sha256", required=True,
                    help="sha256 of params.json as published and signed by Lee")
    args = ap.parse_args(argv)
    rpc = Rpc(args.rpc, args.rpc_host)
    export_bytes = open(args.export, "rb").read()
    params_bytes = open(args.params, "rb").read()
    export = json.loads(export_bytes)
    params = json.loads(params_bytes)
    report = json.load(open(args.report))
    export_sha256 = hashlib.sha256(export_bytes).hexdigest()
    params_sha256 = hashlib.sha256(params_bytes).hexdigest()
    plan = plan_genesis(export, params)
    failures: list[str] = []

    def check(ok: bool, what: str) -> None:
        print(("ok    " if ok else "FAIL  ") + what)
        if not ok:
            failures.append(what)

    want_params = args.expected_params_sha256.lower().removeprefix("0x")
    check(params_sha256 == want_params,
          f"sha256(params.json) == the signed {want_params[:16]}… (R-L4)")

    g = rpc("chain_getBlockHash", 0)
    check(g == args.expected_genesis.lower(), f"genesis hash {g} == --expected-genesis")

    def get(key: bytes, at: str = g):
        v = rpc("state_getStorage", h(key), at)
        return None if v is None else unhex(v)

    def keys(prefix: bytes, at: str = g) -> list[bytes]:
        out, start = [], None
        while True:
            got = rpc("state_getKeysPaged", h(prefix), 1000, start, at)
            out += [unhex(k) for k in got]
            if len(got) < 1000:
                return out
            start = got[-1]

    # Balances: every account, and nothing else.
    acct_prefix = storage_prefix("System", "Account")
    on_chain, nonces = {}, {}
    for k in keys(acct_prefix):
        a = k[len(acct_prefix) + 16:]
        r = Reader(get(k))
        nonces[h(a)] = r.u32()
        r.take(12)  # consumers, providers, sufficients
        rest = r.data[r.pos:]
        width = (len(rest) - 16) // 3  # free, reserved, frozen + u128 flags
        free = int.from_bytes(rest[:width], "little")
        reserved = int.from_bytes(rest[width:2 * width], "little")
        on_chain[h(a)] = (free, reserved)
    # Legacy accounts without a balance (dust) still exist: retained, nonce 1, zero balance.
    expected = {a: 0 for a in plan["legacy_accounts"]} | plan["balances"]
    check(set(on_chain) == set(expected),
          f"account set: {len(on_chain)} on chain, {len(expected)} expected"
          + ("" if set(on_chain) == set(expected) else
             f" (extra {sorted(set(on_chain) - set(expected))}, missing {sorted(set(expected) - set(on_chain))})"))
    v = plan["validator"]
    bad = []
    for a, want in expected.items():
        free, reserved = on_chain.get(a, (0, 0))
        held = v["self_stake"] if a == v["stash"] else 0
        if free + reserved != want or reserved != held:
            bad.append(f"{a}: free {free} + held {reserved} != {want} (held should be {held})")
    check(not bad, f"every balance matches the export ({len(expected)} accounts; the validator's 1,000 SILT held by staking)"
          + ("" if not bad else ": " + "; ".join(bad[:5])))

    supply = plan["supply"]
    ti = get(storage_prefix("Balances", "TotalIssuance"))
    check(ti is not None and int.from_bytes(ti, "little") == supply, f"Balances::TotalIssuance == supply {supply}")
    sti = get(storage_prefix("SubtensorModule", "TotalIssuance"))
    check(sti is not None and int.from_bytes(sti, "little") == supply, "SubtensorModule::TotalIssuance == supply")
    minted = get(SILT_MINTED_KEY)
    check(minted is not None and int.from_bytes(minted, "little") == int(export["totals"]["minted"]),
          f"SiltMinted == {export['totals']['minted']}")
    floor = get(storage_prefix("SubtensorModule", "NetworkBurnFloor"))
    check(floor is not None and int.from_bytes(floor, "little") == 1_000_000_000,
          "SubtensorModule::NetworkBurnFloor == 1 SILT (1,000,000,000 rao): the subnet registration floor")
    off = get(storage_prefix("SubtensorModule", "SiltHeightOffset"))
    check(off is not None and int.from_bytes(off, "little") == export["source"]["block_number"],
          f"SiltHeightOffset == {export['source']['block_number']}")
    pred = get(PREDECESSOR_KEY)
    p = decode_predecessor(pred) if pred else {}
    check(p.get("old_genesis") == export["source"]["genesis_hash"]
          and p.get("block_hash") == export["source"]["block_hash"]
          and p.get("state_root") == export["source"]["state_root"]
          and p.get("height") == export["source"]["block_number"]
          and p.get("export_sha256") in (export_sha256, "0x" + export_sha256)
          and p.get("params_sha256") in (params_sha256, "0x" + params_sha256),
          "predecessor record names the old block, state root, and the sha256 of the export and params files given")

    # The runtime (G-M1): :code must be the wasm the verifier expects.
    want_code = args.expected_code_sha256.lower().removeprefix("0x")
    code = get(b":code") or b""
    check(bool(want_code) and hashlib.sha256(code).hexdigest() == want_code,
          f"sha256(:code) == {want_code or '(none given: pass --expected-code-sha256)'}")
    # R-M2: the whole genesis state equals the spec the verifier rebuilt: same genesis hash,
    # and every key with the same value, none missing and none extra.
    rebuilt = raw_top(json.load(open(args.rebuilt_spec)))
    check(hashlib.sha256(rebuilt.get(b":code", b"")).hexdigest() == want_code,
          "the rebuilt spec's :code is the runtime you built")
    check(genesis_hash_of(json.load(open(args.rebuilt_spec))) == g, f"the rebuilt spec's genesis hash == {g}")
    spec_problems = spec_fields_problems(json.load(open(args.rebuilt_spec)), params)
    check(not spec_problems, "the spec's telemetry is off, its protocol id and boot nodes are as the params say"
          + ("" if not spec_problems else ": " + "; ".join(spec_problems)))
    pin_errors = pin_problems(json.load(open(args.rebuilt_spec)), params)
    check(not pin_errors, "the spec's properties (siltPqPeerPins: one pin per boot node) are as the params say"
          + ("" if not pin_errors else ": " + "; ".join(pin_errors)))
    all_keys = keys(b"")
    diff = state_diff(all_keys, get, rebuilt)
    check(not diff, f"every genesis key and value equals the rebuilt spec ({len(rebuilt)} keys)"
          + ("" if not diff else f": differs at {diff[:5]}"))
    # Nothing outside the genesis allow list (a Root schedule, a proxy over the stash, ...).
    extra_storage = unknown_storage(all_keys)
    check(not extra_storage, "no storage outside the genesis allow list"
          + ("" if not extra_storage else f": {extra_storage[:5]}"))
    inv = get(storage_prefix("Staking", "Invulnerables"))
    check(inv in (None, b"\x00"), "Staking::Invulnerables is empty")

    # Legacy ML-DSA records: exactly the old accounts, each with its marker, nonce 1.
    ms_prefix = storage_prefix("HashedAccounts", "MlDsaAccounts")
    records = {h(k[len(ms_prefix) + 16:]): get(k) for k in keys(ms_prefix)}
    bad = []
    for a in plan["legacy_accounts"]:
        marker = hashlib.shake_256(b"silt-ml-dsa-65-account-v9\0" + b"/v2-genesis-record" + account_hex(a)).digest(64)
        want = bytes([2, 11]) + marker + (0).to_bytes(8, "little") + marker
        if records.get(a) != want:
            bad.append(f"{a}: record")
        if nonces.get(a) != 1:
            bad.append(f"{a}: nonce {nonces.get(a)}")
    extra = sorted(set(records) - set(plan["legacy_accounts"]))
    check(not bad and not extra,
          f"every old account is a legacy ML-DSA account ({len(plan['legacy_accounts'])}), nonce 1, no others"
          + ("" if not bad and not extra else f": {bad[:5]} extra {extra[:5]}"))

    enabled = get(storage_prefix("AdminUtils", "HashedAccountsEnabled"))
    # The raw key must be present and true: clients read an absent key as off.
    check(enabled == b"\x01",
          "AdminUtils::HashedAccountsEnabled raw key is present and true (PQ and legacy accounts sign)"
          + ("" if enabled == b"\x01" else f": got {enabled!r}"))

    sudo = get(storage_prefix("Sudo", "Key"))
    want_sudo = ss58_decode(plan["sudo"]["account"]) if plan["sudo"] else None
    check(sudo == want_sudo, f"Sudo::Key == {plan['sudo']['account'] if plan['sudo'] else None}"
          + (f" ({plan['sudo']['multisig']['threshold']}-of-{len(plan['sudo']['multisig']['signatories'])} multisig)"
             if plan["sudo"] and plan["sudo"].get("multisig") else ""))

    # The validator.
    stash = account_hex(v["stash"])
    bonded = get(storage_prefix("Staking", "Bonded") + twox64(stash) + stash)
    check(bonded == stash, f"Staking::Bonded({v['stash']}) is its own controller")
    # Staking::Validators is a ValueQuery map: reading an absent stash returns default prefs,
    # so "is a validator" must be storage-exists (a raw read that is not None), never the value.
    check(get(storage_prefix("Staking", "Validators") + twox64(stash) + stash) is not None,
          f"Staking::Validators contains {v['stash']} (storage exists)")
    vals = get(storage_prefix("Session", "Validators")) or b""
    check(vals == b"\x04" + stash, "Session::Validators == [the validator]")
    seat_of = storage_prefix("Seats", "SeatOf")
    check(get(seat_of + blake2_128(stash) + stash) is not None, "the validator has an engine seat")
    key_values = [get(k) for k in keys(storage_prefix("Seats", "SeatKeys"))]
    check(len(key_values) == 1 and unhex(v["session_key"]) in key_values[0],
          "the engine holds exactly one key, the validator's ML-DSA-65 key")
    check(get(storage_prefix("Seats", "GuaranteedValidator")) == stash,
          "Seats::GuaranteedValidator == the validator (its seat is guaranteed until it ends it)")
    # rc12 (spec 506): the voter list holds exactly the validator, scored by its self-stake.
    counter = get(storage_prefix("VoterList", "CounterForListNodes"))
    check(counter == (1).to_bytes(4, "little"), "VoterList holds exactly one voter")
    node = get(storage_prefix("VoterList", "ListNodes") + twox64(stash) + stash) or b""
    # Node: id (32), prev (None), next (None), bag_upper (u64), score (u64).
    check(len(node) == 50 and node[:32] == stash and node[32:34] == b"\x00\x00"
          and int.from_bytes(node[42:50], "little") == v["self_stake"],
          f"VoterList has {v['stash']} with score {v['self_stake']} (its self-stake)")
    bad = approved_value_problems(get)
    check(not bad, f"every approved genesis value is set ({len(approved_writes())} values)"
          + ("" if not bad else ": " + "; ".join(bad[:5])))
    bad = drand_problems(get, params)
    check(not bad, f"the drand beacon is anchored at params.drand_round ({params.get('drand_round')})"
          + ("" if not bad else ": " + "; ".join(bad)))
    bad = registration_problems(get)
    check(not bad, "SubtensorModule::SubnetRegistrationStartBlock == 0: subnet registration is open from block 1"
          + ("" if not bad else ": " + "; ".join(bad)))
    chill = get(CHILL_THRESHOLD_KEY)
    check(chill == bytes([CHILL_THRESHOLD_PERCENT]), f"Staking::ChillThreshold == {CHILL_THRESHOLD_PERCENT}%")

    best = rpc("chain_getHeader")
    fin = rpc("chain_getHeader", rpc("chain_getFinalizedHead"))
    best_n, fin_n = int(best["number"], 16), int(fin["number"], 16)
    now_minted = int.from_bytes(get(SILT_MINTED_KEY, rpc("chain_getBlockHash", best_n)), "little")
    print(f"best #{best_n}, finalized #{fin_n}, SILT minted since genesis: "
          f"{(now_minted - int(export['totals']['minted'])) / 1e9:.9f} (0.25 per block at heights "
          f"{export['source']['block_number'] + 1}..{export['source']['block_number'] + best_n})")
    if failures:
        print(f"{len(failures)} check(s) FAILED")
        return 1
    print("all checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
