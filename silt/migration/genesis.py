#!/usr/bin/env python3
"""Silt v2 genesis builder (V2-MIGRATION.md sections 6-9, as amended by NPOS.md 5.6).

    python3 -I genesis.py build --export export.json --params params.json \
        --node /path/node-subtensor [--docker-image IMAGE] --out-dir out/
    python3 -I genesis.py hash out/<chain id>.raw.json

`build` turns an export and a params file into the v2 plain and raw chain specs
(`silt-mainnet-v2`, `silt-testnet` or a rehearsal) and a genesis report, and prints the
genesis hash. Only balances migrate; the chain starts with one NPoS validator bonded with
exactly the 1,000 SILT minimum. The released v2 node is run once, offline,
to build the raw spec from the plain one. `hash` recomputes the genesis hash of any raw
spec without a node. Standard library only.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from siltstate import (  # noqa: E402
    Reader,
    account_hex,
    canonical_json,
    genesis_block_hash,
    h,
    rejects_legacy_public_keys,
    safe_multisig_account,
    sha256_hex,
    ss58_decode,
    ss58_encode,
    storage_prefix,
    trie_root,
    unhex,
)

EXPORT_FORMAT = "silt-v2-export/1"
PARAMS_FORMAT = "silt-v2-params/1"
REPORT_FORMAT = "silt-v2-genesis-report/1"

# v2 runtime constants (runtime/src/lib.rs, runtime/src/npos.rs, pallets/seats).
EXISTENTIAL_DEPOSIT = 500
SILT = 1_000_000_000
# Lee, Dec 10 (NPOS.md 5.6): the one genesis validator is backed by exactly the 1,000 SILT
# minimum self-stake, with no other backing.
VALIDATOR_SELF_STAKE = 1_000 * SILT
MIN_VALIDATOR_BOND = 1_000 * SILT
MIN_NOMINATOR_BOND = 1 * SILT
MLDSA65_PUBLIC_KEY_LEN = 1952
SCHEME_MLDSA65 = 0
# The staking reward pot (seats pallet). It must hold the ED at genesis, or a pallet would mint
# it and break the exact supply. (The auto-buy pot went with auto-buy, silt/AUTOBUY-REMOVAL.md.)
POT_ACCOUNT = b"modl" + b"silt/sts" + b"\0" * 20  # PalletId(*b"silt/sts").into_account_truncating()
V2_STATE_VERSION = 1  # runtime system_version 1

SILT_MINTED_KEY = storage_prefix("SubtensorModule", "SiltMinted")
# The subnet registration burn floor every v2 genesis writes: 1 SILT (rc11, Lee Dec 11).
NETWORK_BURN_FLOOR = 1_000_000_000
# The legacy signer and every hashed-account call are refused while this is false
# (it defaults to false and no pallet genesis config writes it), so a v2 genesis
# with legacy accounts must switch it on or no migrated wallet can sign anything.
HASHED_ACCOUNTS_ENABLED_KEY = storage_prefix("AdminUtils", "HashedAccountsEnabled")
# NPOS.md deviation 16: ChillThreshold 90%. Staking's genesis config has no field for it.
CHILL_THRESHOLD_KEY = storage_prefix("Staking", "ChillThreshold")
CHILL_THRESHOLD_PERCENT = 90
PREDECESSOR_KEY = b"silt:v2:predecessor"
PREDECESSOR_FORMAT = 1

# Engine parameters. In session-driven mode `epochLength` is the session length in slots.
SEAT_PARAM_FIELDS = (
    "epochLength", "checkInWindow", "probationWindows", "committeeSize", "certNoteInterval",
    "roundPeriodMs", "emergencyStallSlots", "recentProducerWindow",
)
# NPOS.md deviation 4: 4,800-slot sessions (4 h of 3 s slots), 6 sessions an era.
MAINNET_SESSION_SLOTS = 4_800
PARAM_FIELDS = {
    "format", "network", "id", "name", "protocol_id", "boot_nodes", "expect",
    "runtime_code_sha256", "sudo", "ed_sponsor", "seats", "validator", "testnet_transfers",
    "testnet_legacy_accounts", "drand_round", "boot_pins",
}
NETWORK_IDS = {"mainnet": "silt-mainnet-v2", "testnet": "silt-testnet"}
PLACEHOLDER_PREFIX = "REPLACE-"
# Lee, Dec 8 (V2-MIGRATION.md decision 6): mainnet sudo is a 2-of-3 steward multisig,
# removed at block 2,592,000 (90 days of 3-second blocks; NPOS.md 5.5 enforces it).
MAINNET_SUDO_THRESHOLD, MAINNET_SUDO_SIGNATORIES = 2, 3
SUDO_REMOVE_AFTER_DAYS = 90
BLOCKS_PER_DAY = 86_400 // 3


class GenesisError(Exception):
    pass


def _key(s: str, what: str) -> bytes:
    if isinstance(s, str) and s.startswith(PLACEHOLDER_PREFIX):
        raise GenesisError(f"{what} is still a placeholder ({s}); put the real public key in params")
    k = unhex(s)
    if len(k) != MLDSA65_PUBLIC_KEY_LEN:
        raise GenesisError(f"{what}: expected a {MLDSA65_PUBLIC_KEY_LEN}-byte ML-DSA-65 key, got {len(k)}")
    return k


def _account(s: str, what: str) -> str:
    if isinstance(s, str) and s.startswith(PLACEHOLDER_PREFIX):
        raise GenesisError(f"{what} is still a placeholder ({s})")
    try:
        return h(account_hex(s) if s.startswith("0x") else ss58_decode(s))
    except (ValueError, KeyError, AttributeError) as e:
        raise GenesisError(f"{what}: not an account ({e})") from e


# Every storage item a v2 genesis may hold (G-M1): anything else (a Root Scheduler::Agenda
# entry, a Proxy record over the stash, ...) is refused by genesis.py and verify_v2.py. Pallet
# storage versions (`:__STORAGE_VERSION__:`) are allowed for every pallet.
GENESIS_STORAGE_ALLOW = {
    "AdminUtils": ["HashedAccountsEnabled"],
    "Balances": ["Holds", "TotalIssuance"],
    "HashedAccounts": ["MlDsaAccounts"],
    "Historical": ["HistoricalSessions", "StoredRange"],
    "Seats": ["Committee", "CurrentSetId", "Eligible", "EligibleCount", "EmergencyKey", "EpochSeeds",
              "GuaranteedValidator", "KeyOwner", "NextSeatId", "Params", "SeatKeys", "SeatOf", "Seats",
              "SessionSeats", "GenesisHash", "GenesisSlot",
              # C-H2: session 0's (start slot, validator count) and set 0's session.
              "SessionHistory", "SetSession"],
    # W7 sweep: announcements are valid from block 0 on a v2 chain.
    "Proxy": ["AnnouncementValidFrom"],
    "Session": ["KeyOwner", "NextKeys", "QueuedKeys", "Validators"],
    "Staking": ["ActiveEra", "Bonded", "BondedEras", "CanceledSlashPayout", "CounterForValidators", "CurrentEra",
                "CurrentPlannedSession", "ErasStakersOverview", "ErasStakersPaged", "ErasStartSessionIndex",
                "ErasTotalStake", "ErasValidatorPrefs", "ForceEra", "Invulnerables", "Ledger",
                "MaxNominatorsCount", "MaxValidatorsCount", "MinNominatorBond", "MinValidatorBond",
                "MinimumActiveStake", "MinimumValidatorCount", "Payee", "SlashRewardFraction", "ValidatorCount",
                "Validators", "ChillThreshold", "MinCommission"],
    # I-4 (Lee, Dec 11): no subnet at genesis, so none of the subnet-1 items may appear.
    "SubtensorModule": ["SiltHeightOffset", "SubnetRegistrationStartBlock", "TotalIssuance", "SiltMinted",
                        # rc11 (Lee, Dec 11): the registration floor, 1 SILT on every chain this builds.
                        "NetworkBurnFloor",
                        # G-C1: every migration stamped done, so none runs on v2 state.
                        "HasMigrationRun"],
    "Sudo": ["Key"],
    # rc12 (spec 506): staking's voter list (bags-list); genesis puts the validator in it.
    "VoterList": ["CounterForListNodes", "ListBags", "ListNodes"],
    "System": ["Account", "BlockHash", "BlockWeight", "LastRuntimeUpgrade", "ParentHash",
               "UpgradedToTripleRefCount", "UpgradedToU32RefCount", "Number", "ExtrinsicCount"],
    "TransactionPayment": ["NextFeeMultiplier", "StorageVersion"],
}
GENESIS_WELL_KNOWN = {b":code", b":extrinsic_index", b":heappages", PREDECESSOR_KEY}

# ----------------------------------------------------------------------------- approved values
#
# Global storage values Lee approved for v2 genesis (W7's list of the values Bittensor runs away
# from the code default, rescaled for Silt: 3 s blocks, SILT amounts). Each entry is written raw
# into the genesis state after the node builds it, is allowed by `unknown_storage`, and is
# checked by verify_v2.py. Only global StorageValues (a 32-byte key) can be set this way: the
# per-subnet maps (Tempo, Kappa, ImmunityPeriod, ...) have no entry at genesis (no subnet
# exists) and take their values from runtime code when a subnet registers.
#
# Entry: {"pallet", "item", "type", "value", "approved"}; "approved" names Lee's decision
# (date and where), e.g. "Lee, Dec 14 (W7 list item 3)". Nothing goes in before Lee approves.
STAKE_THRESHOLD = 10 * SILT  # 10 alpha (alpha has 9 decimals, like SILT)
APPROVED_GENESIS_VALUES: list[dict] = [
    # Weights and validator permits need 10 alpha of stake weight; the subnet owner is exempt.
    {"pallet": "SubtensorModule", "item": "StakeThreshold", "type": "u64",
     "value": STAKE_THRESHOLD, "approved": "Lee, Dec 14, via W7"},
]

# W7's proposals that Lee has NOT approved: tested, never written. Move an entry to
# APPROVED_GENESIS_VALUES, with Lee's approval in "approved", only once he decides.
PROPOSED_GENESIS_VALUES: list[dict] = [
    # Not approved (coordinator, Dec 14); 0 is already the code default, so genesis leaves it out.
    {"pallet": "SubtensorModule", "item": "NominatorMinRequiredStake", "type": "u64",
     "value": 0, "approved": "PROPOSED by W7, not approved"},
]

# ----------------------------------------------------------------------------- drand anchor
#
# Lee approved (Dec 14, via W7): anchor the drand beacon at genesis. With LastStoredRound and
# OldestStoredRound both 0, the first verified pulse of ANY round anchors the chain (drand
# write_pulse, validate_unsigned), so a pulse for round 1 would leave the chain ~35M rounds
# behind, catching up 50 rounds a block. `params.drand_round` is one recent quicknet round, a
# FIXED number in the signed params (never computed at build time, or two builders would
# differ). Genesis writes it as both LastStoredRound and OldestStoredRound; the first pulse the
# chain then accepts is drand_round + 1, and nodes catch up ~49 rounds a block (3 s rounds,
# 3 s blocks): a day's lag takes ~10 minutes.
DRAND_LAST_KEY = storage_prefix("Drand", "LastStoredRound")
DRAND_OLDEST_KEY = storage_prefix("Drand", "OldestStoredRound")
DRAND_GENESIS_TIME, DRAND_PERIOD = 1_692_803_367, 3  # quicknet (pallets/drand/src/lib.rs)
# The quicknet round at 2026-12-01 00:00 UTC: an anchor must be newer than this.
DRAND_ROUND_FLOOR = (1_796_083_200 - DRAND_GENESIS_TIME) // DRAND_PERIOD + 1
# Lee approved the anchor (Dec 14, via W7): a mainnet params file must carry drand_round. Pick
# it once, when the params are finalized for signing, from the public quicknet beacon
# (https://api.drand.sh/52db9ba70e0cc0f6eaf7803dd07447a1f5477735fd3f661792ba94600c84e971/public/latest).
REQUIRE_DRAND_ROUND_ON_MAINNET = True


def drand_round_now(now: float | None = None) -> int:
    """The live quicknet round at `now` (wall clock): used only to refuse a future anchor."""
    import time
    t = int(time.time() if now is None else now)
    return (t - DRAND_GENESIS_TIME) // DRAND_PERIOD + 1


def check_drand_round(params: dict, now: float | None = None) -> None:
    r = params.get("drand_round")
    if r is None:
        if params.get("network") == "mainnet" and REQUIRE_DRAND_ROUND_ON_MAINNET:
            raise GenesisError("mainnet params must pin drand_round (a recent quicknet round)")
        return
    if isinstance(r, bool) or not isinstance(r, int):
        raise GenesisError(f"params.drand_round must be an integer round, not {r!r}")
    if r <= DRAND_ROUND_FLOOR:
        raise GenesisError(f"params.drand_round {r} is older than {DRAND_ROUND_FLOOR} (2026-12-01)")
    live = drand_round_now(now)
    if r > live:
        raise GenesisError(f"params.drand_round {r} is above the live round {live}")


def drand_writes(params: dict) -> list[tuple[str, bytes, bytes]]:
    """(name, key, value) of the drand anchor, or [] when the params pin none."""
    r = params.get("drand_round")
    if r is None:
        return []
    v = r.to_bytes(8, "little")
    return [("Drand::LastStoredRound", DRAND_LAST_KEY, v), ("Drand::OldestStoredRound", DRAND_OLDEST_KEY, v)]

# SCALE widths of the value types an approved entry may use. PerU16 is u16 parts of 65,535;
# Perbill is u32 parts of 10^9; Percent is u8 parts of 100.
_SCALE_UINT = {"u8": 1, "u16": 2, "u32": 4, "u64": 8, "u128": 16, "peru16": 2, "perbill": 4, "percent": 1}
_SCALE_MAX = {"peru16": 65_535, "perbill": 1_000_000_000, "percent": 100}

# Items genesis.py already writes by its own rule (each with its own check): an approved entry
# must never override them.
GENESIS_RULE_ITEMS = {
    ("SubtensorModule", "TotalIssuance"), ("SubtensorModule", "SiltMinted"),
    ("SubtensorModule", "SiltHeightOffset"), ("SubtensorModule", "SubnetRegistrationStartBlock"),
    ("SubtensorModule", "NetworkBurnFloor"), ("SubtensorModule", "HasMigrationRun"),
    ("AdminUtils", "HashedAccountsEnabled"), ("Staking", "ChillThreshold"), ("Sudo", "Key"),
}
# Pallets whose genesis state is fully decided by the migration rules (balances, the validator,
# the engine): no approved entry may touch them.
GENESIS_RULE_PALLETS = {"System", "Balances", "Seats", "Session", "Historical", "VoterList", "HashedAccounts", "Sudo"}
# Features rc13's call filter closes (Lee approved): child hotkeys, batch weights, conviction
# ownership takeover, contract upload/instantiate. Genesis sets nothing that assumes them.
CLOSED_FEATURE_ITEMS = {
    ("SubtensorModule", i) for i in (
        "PendingChildKeyCooldown", "TxChildkeyTakeRateLimit", "MaxChildkeyTake", "MinChildkeyTake",
        "ChildkeyTake", "ChildKeys", "ParentKeys", "PendingChildKeys",
    )
}
CLOSED_FEATURE_PALLETS = {"Contracts"}
# rc14 hard limits (runtime npos::over_hard_limit): genesis keeps the runtime defaults (256 UIDs,
# 1 epoch a block, 2 mechanisms) and never sets these items.
HARD_LIMIT_ITEMS = {
    ("SubtensorModule", i) for i in ("MaxAllowedUids", "MaxEpochsPerBlock", "MaxMechanismCount", "MechanismCountCurrent")
}

# rc14 (Lee, Dec 15): proof-of-work registration is not part of Silt (the runtime closes
# pow_register and its switch). Genesis turns it on nowhere.
POW_ITEMS = {("SubtensorModule", i) for i in ("NetworkPowRegistrationAllowed", "LastPowRegistrationBlock")}


def scale_encode(typ: str, value) -> bytes:
    """SCALE bytes of one approved value."""
    if typ == "bool":
        if not isinstance(value, bool):
            raise GenesisError(f"a bool value must be true or false, not {value!r}")
        return b"\x01" if value else b"\x00"
    if typ not in _SCALE_UINT:
        raise GenesisError(f"unsupported value type {typ!r}")
    if isinstance(value, bool) or not isinstance(value, int) or value < 0:
        raise GenesisError(f"a {typ} value must be a non-negative integer, not {value!r}")
    width = _SCALE_UINT[typ]
    limit = _SCALE_MAX.get(typ, (1 << (8 * width)) - 1)
    if value > limit:
        raise GenesisError(f"{value} is above the {typ} maximum {limit}")
    return value.to_bytes(width, "little")


def approved_writes(values: list[dict] | None = None) -> list[tuple[str, bytes, bytes]]:
    """(`Pallet::Item`, key, SCALE value) of every approved entry, refusing anything genesis
    may not set this way."""
    values = APPROVED_GENESIS_VALUES if values is None else values
    out, seen = [], set()
    for e in values:
        if not isinstance(e, dict) or set(e) != {"pallet", "item", "type", "value", "approved"}:
            raise GenesisError(f"approved value entry must be {{pallet, item, type, value, approved}}: {e!r}")
        p, i = e["pallet"], e["item"]
        name = f"{p}::{i}"
        if not (isinstance(e["approved"], str) and e["approved"].strip()):
            raise GenesisError(f"{name}: no approval recorded")
        if (p, i) in seen:
            raise GenesisError(f"{name} is listed twice")
        seen.add((p, i))
        if (p, i) in GENESIS_RULE_ITEMS or p in GENESIS_RULE_PALLETS:
            raise GenesisError(f"{name} is set by the migration rules, not by an approved value")
        if (p, i) in CLOSED_FEATURE_ITEMS or p in CLOSED_FEATURE_PALLETS:
            raise GenesisError(f"{name} belongs to a feature rc13 closes; genesis sets nothing for it")
        if (p, i) in POW_ITEMS:
            raise GenesisError(f"{name}: proof-of-work registration is not part of Silt; genesis sets nothing for it")
        if (p, i) in HARD_LIMIT_ITEMS:
            raise GenesisError(f"{name} is an rc14 hard limit; genesis keeps the runtime default")
        out.append((name, storage_prefix(p, i), scale_encode(e["type"], e["value"])))
    return out


def unknown_storage(keys: list[bytes]) -> list[str]:
    """Keys outside [`GENESIS_STORAGE_ALLOW`] and the approved values, as hex (sorted)."""
    from siltstate import twox128
    allowed = {storage_prefix(p, i) for p, items in GENESIS_STORAGE_ALLOW.items() for i in items}
    approved = {key for _, key, _ in approved_writes()} | {DRAND_LAST_KEY, DRAND_OLDEST_KEY}
    version = twox128(":__STORAGE_VERSION__:")
    out = []
    for k in keys:
        if k in GENESIS_WELL_KNOWN or k[:32] in allowed or k in approved or (len(k) == 32 and k[16:] == version):
            continue
        out.append(h(k))
    return sorted(out)


def public_dev_keys() -> tuple[set[str], set[str]]:
    """The fixed ML-DSA-65 dev accounts (node/src/chain_spec/dev_accounts.json) as account hex,
    and the dev seat key hashes (dev_seat_keys.json). Both are public test keys."""
    here = os.path.dirname(os.path.abspath(__file__))
    accounts = json.load(open(os.path.join(here, "..", "..", "node", "src", "chain_spec", "dev_accounts.json")))
    seats = json.load(open(os.path.join(here, "dev_seat_keys.json")))
    return ({h(ss58_decode(a["ss58"])) for a in accounts["accounts"]},
            {v.lower() for v in seats["key_hashes"].values()} | {v.lower() for v in seats["all_key_hashes"]})


def key_hash(key: bytes) -> str:
    """`ConsensusKey::key_hash`: blake2_256(scheme ‖ public). The validator's session key."""
    return h(hashlib.blake2b(bytes([SCHEME_MLDSA65]) + key, digest_size=32).digest())


# ----------------------------------------------------------------------------- validation


def check_export(export: dict) -> None:
    if export.get("format") != EXPORT_FORMAT:
        raise GenesisError(f"export format is {export.get('format')!r}, expected {EXPORT_FORMAT}")
    t = export["totals"]
    free = sum(int(a["free"]) for a in export["accounts"])
    imm = sum(int(a["immature"]) for a in export["accounts"])
    bonds = sum(int(b["amount"]) for b in export["bonds"])
    if (str(free), str(imm), str(bonds)) != (t["free"], t["immature"], t["bond_custody"]):
        raise GenesisError("export totals do not match its accounts and bonds")
    if free + imm + bonds != int(t["supply"]):
        raise GenesisError("export accounts and bonds do not add up to its supply")
    if int(t["minted"]) - int(t["native_burned"]) != int(t["supply"]):
        raise GenesisError("export supply != minted - burned")
    accts = [a["account"] for a in export["accounts"]]
    if accts != sorted(set(accts)) or [b["account"] for b in export["bonds"]] != sorted({b["account"] for b in export["bonds"]}):
        raise GenesisError("export lists must be sorted and unique")
    for a in accts:
        account_hex(a)


# W7 sweep (low): boot nodes are the first peers a new node trusts, so a Bittensor host (left
# over from the fork) or an address without a peer id must never reach a Silt spec.
FORBIDDEN_BOOT_HOSTS = ("opentensor", "bittensor", "finney", "latent.to", "taostats")
# Peer ids of Bittensor's published boot nodes (finney and testnet specs, upstream
# docker-compose). Matching the id catches the same node behind an IP literal, which the
# host-name check cannot (W7 note 4, Dec 10).
FORBIDDEN_BOOT_PEER_IDS = (
    "12D3KooWRwbMb85RWnT8DSXSYMWQtuDwh4LJzndoRrTDotTR5gDC",
    "12D3KooWPM4mLcKJGtyVtkggqdG84zWrd7Rij6PGQDoijh1X86Vr",
)


# The mainnet boot nodes (/dns4/<name>/tcp/30333/p2p/<peer id>, each a fixed node key W6 made on
# that machine), listed in the mainnet spec's bootNodes so a node finds peers without
# --bootnodes (Lee, Dec 14). Two, in this fixed order:
#   boot1.siltnetwork.org -> silt-observer (final: Lee approved, W6 made the key);
#   boot2.siltnetwork.org -> the standby node, a non-validator host, so new nodes still find the
#     network if the observer is down (Lee, Dec 14; peer id pending from W6).
# Every mainnet build and verify is refused until both are real (no REPLACE placeholder; GV-1).
# A mainnet params file must list exactly these, in this order. DNS names, never IP literals
# (the spec is public); Lee adds the DNS records. They change the raw spec, so its sha256 and
# the signed manifest: both must be final before the genesis file is signed.
MAINNET_BOOT_NODES: list[str] = [
    "/dns4/boot1.siltnetwork.org/tcp/30333/p2p/12D3KooWEifqScBC1LbHKd1B2Hiyxnno6Gu6EnUwL3nG22w16Yvv",
    "/dns4/boot2.siltnetwork.org/tcp/30333/p2p/12D3KooWLHy4GyuiJ25xZxwHYDkEq1FjSqQJJxBCe3ds7eQdP8uf",
]
MAINNET_BOOT_HOSTS = ("boot1.siltnetwork.org", "boot2.siltnetwork.org")


def mainnet_boot_node_problems(nodes: list[str] | None = None) -> list[str]:
    """Why the approved mainnet boot node list cannot be used yet ([] when it can)."""
    nodes = MAINNET_BOOT_NODES if nodes is None else nodes
    if not nodes:
        return ["MAINNET_BOOT_NODES is empty: put the approved mainnet boot nodes in genesis.py "
                "before a mainnet build"]
    left = [n for n in nodes if not isinstance(n, str) or n.startswith(PLACEHOLDER_PREFIX)]
    if left:
        return [f"MAINNET_BOOT_NODES still has a placeholder: {left}"]
    out = []
    hosts = tuple(n.split("/")[2] if n.count("/") > 2 else n for n in nodes)
    if hosts != MAINNET_BOOT_HOSTS:
        out.append(f"MAINNET_BOOT_NODES hosts are {list(hosts)}, not {list(MAINNET_BOOT_HOSTS)} in that order")
    if not all(n.startswith("/dns4/") for n in nodes):
        out.append("MAINNET_BOOT_NODES must be /dns4/ names")
    try:
        check_boot_nodes(list(nodes))
    except GenesisError as e:
        out.append(f"MAINNET_BOOT_NODES: {e}")
    peers = [n.split("/p2p/")[-1] for n in nodes]
    if len(set(peers)) != len(peers):
        out.append("MAINNET_BOOT_NODES: two boot nodes share a peer id (one node key per host)")
    return out
# A libp2p peer id, base58btc: Ed25519 (identity multihash) "12D3KooW" + 44 characters, or a
# sha256 multihash "Qm" + 44 characters (ML-DSA-65 node keys, if the post-quantum transport of
# PQNET.md ships).
_PEER_ID = r"(12D3KooW[1-9A-HJ-NP-Za-km-z]{44}|Qm[1-9A-HJ-NP-Za-km-z]{44})"
_BOOT_NODE_RE = re.compile(
    r"/(dns|dns4|dns6|ip4|ip6)/[A-Za-z0-9.:-]+/tcp/[0-9]{1,5}(/ws|/wss)?/p2p/" + _PEER_ID)


def check_boot_nodes(boot_nodes) -> None:
    if not isinstance(boot_nodes, list):
        raise GenesisError("params.boot_nodes must be a list of multiaddrs")
    if len(set(map(str, boot_nodes))) != len(boot_nodes):
        raise GenesisError("params.boot_nodes lists a boot node twice")
    for addr in boot_nodes:
        if not isinstance(addr, str) or not addr.startswith("/"):
            raise GenesisError(f"boot node {addr!r} is not a multiaddr")
        low = addr.lower()
        if any(host in low for host in FORBIDDEN_BOOT_HOSTS):
            raise GenesisError(f"boot node {addr} is a Bittensor host")
        if any(peer in addr for peer in FORBIDDEN_BOOT_PEER_IDS):
            raise GenesisError(f"boot node {addr} is a Bittensor boot node")
        if "/p2p/" not in addr:
            raise GenesisError(f"boot node {addr} has no /p2p/ peer id")
        if not _BOOT_NODE_RE.fullmatch(addr):
            raise GenesisError(f"boot node {addr} is not /dns4|ip4|.../<host>/tcp/<port>/p2p/<Ed25519 peer id>")
        port = int(addr.split("/tcp/")[1].split("/")[0])
        if not 0 < port < 65536:
            raise GenesisError(f"boot node {addr} has port {port}")


# N1 (silt/PQNET-N1.md 7.2): a node with post-quantum links refuses to start if any boot node has
# no key pin, and a fresh node learns its boot nodes' pins from the chain spec property
# `siltPqPeerPins` = {"<peer id>": ["<pin>"]}. A pin is the SHA-256 of the boot node's DER
# ML-DSA-65 SubjectPublicKeyInfo, 64 lowercase hex, as `node pq-pin` prints it.
SPEC_PINS_PROPERTY = "siltPqPeerPins"
SPEC_BASE_PROPERTIES = {"ss58Format": 42, "tokenDecimals": 9, "tokenSymbol": "SILT"}
_PIN_RE = re.compile(r"[0-9a-f]{64}")


def boot_pins(params: dict) -> dict[str, list[str]]:
    """The checked `siltPqPeerPins` value for params.boot_pins, keys sorted; {} when the params
    list no boot nodes.

    Pins are required whenever boot_nodes is non-empty, N1 or not: the one signed spec serves
    both launch outcomes (an N1 node needs the pins; an older node ignores the property), and
    nodes that move to N1 later read the pins from the same spec. Exactly one pin per boot node
    peer id: no peer without a pin, no pin for a peer that isn't a boot node, 64 lowercase hex.
    A second pin (key rotation) belongs to a later signed spec, not to genesis."""
    pins = params.get("boot_pins")
    peers = sorted({str(n).split("/p2p/")[-1] for n in params.get("boot_nodes") or []})
    if not peers:
        if pins:
            raise GenesisError("params.boot_pins is given but params.boot_nodes is empty")
        return {}
    if pins is None:
        raise GenesisError("params.boot_pins is required when params.boot_nodes is non-empty "
                           "(N1 nodes refuse to start with an unpinned boot node)")
    if not isinstance(pins, dict):
        raise GenesisError('params.boot_pins must be {"<peer id>": ["<64-hex pin>"]}')
    missing = [p for p in peers if p not in pins]
    extra = sorted(p for p in pins if p not in peers)
    if missing or extra:
        raise GenesisError(f"params.boot_pins must pin exactly the boot nodes' peer ids: "
                           f"missing {missing}, extra {extra}")
    out = {}
    for peer in peers:
        value = pins[peer]
        if not (isinstance(value, list) and len(value) == 1 and isinstance(value[0], str)):
            raise GenesisError(f"params.boot_pins[{peer}] must be a list of exactly one pin, not {value!r}")
        pin = value[0]
        if not _PIN_RE.fullmatch(pin):
            raise GenesisError(f"params.boot_pins[{peer}]: {pin!r} is not 64 lowercase hex "
                               "(SHA-256 of the DER ML-DSA-65 SPKI, as `node pq-pin` prints it)")
        if pin == "0" * 64:
            raise GenesisError(f"params.boot_pins[{peer}] is all zeros (a placeholder, not a pin)")
        out[peer] = [pin]
    flat = [v[0] for v in out.values()]
    if len(set(flat)) != len(flat):
        raise GenesisError("params.boot_pins gives two boot nodes the same pin (one ML-DSA-65 seed per host)")
    return out


def spec_properties(params: dict) -> dict:
    """The chain spec `properties`: the fixed token fields, plus siltPqPeerPins when there are
    boot nodes. Keys sorted, so builds a and b write the same bytes."""
    props = dict(SPEC_BASE_PROPERTIES)
    pins = boot_pins(params)
    if pins:
        props[SPEC_PINS_PROPERTY] = pins
    return dict(sorted(props.items()))


def check_params(params: dict, export: dict, export_sha256: str) -> None:
    unknown = set(params) - PARAM_FIELDS
    if unknown:
        raise GenesisError(f"unknown params fields: {sorted(unknown)}")
    if params.get("format") != PARAMS_FORMAT:
        raise GenesisError(f"params format is {params.get('format')!r}, expected {PARAMS_FORMAT}")
    for field in ("network", "id", "name", "protocol_id", "boot_nodes", "expect", "sudo",
                  "ed_sponsor", "seats", "validator"):
        if field not in params:
            raise GenesisError(f"params.{field} is required")
    def placeholders(x, path="params"):
        if isinstance(x, str) and x.startswith(PLACEHOLDER_PREFIX):
            yield f"{path} ({x})"
        elif isinstance(x, dict):
            for k, v in x.items():
                yield from placeholders(v, f"{path}.{k}")
        elif isinstance(x, list):
            for i, v in enumerate(x):
                yield from placeholders(v, f"{path}[{i}]")
    left = list(placeholders(params))
    if left:
        raise GenesisError("params still has placeholders: " + ", ".join(left))
    check_boot_nodes(params["boot_nodes"])
    check_drand_round(params)
    network = params["network"]
    if network in NETWORK_IDS:
        if params["id"] != NETWORK_IDS[network]:
            raise GenesisError(f"a {network} chain id must be {NETWORK_IDS[network]!r}")
    elif network == "rehearsal":
        if not params["id"].startswith("silt-v2-rehearsal"):
            raise GenesisError("a rehearsal chain id must start with 'silt-v2-rehearsal'")
    else:
        raise GenesisError(f"params.network must be 'mainnet', 'testnet' or 'rehearsal', not {network!r}")
    if network == "mainnet":
        if params.get("testnet_transfers"):
            raise GenesisError("testnet_transfers are not allowed on mainnet")
        if params.get("testnet_legacy_accounts"):
            raise GenesisError("testnet_legacy_accounts are not allowed on mainnet")
        if not params.get("runtime_code_sha256"):
            raise GenesisError("mainnet params must pin runtime_code_sha256")
        for field in ("block_hash", "export_sha256"):
            if not params["expect"].get(field):
                raise GenesisError(f"mainnet params must pin expect.{field}")
        if params["seats"].get("epochLength") != MAINNET_SESSION_SLOTS:
            raise GenesisError(f"mainnet sessions are {MAINNET_SESSION_SLOTS} slots (seats.epochLength)")
        if not params["boot_nodes"]:
            raise GenesisError("mainnet params must list the boot nodes")
        if not all(b.startswith(("/dns/", "/dns4/", "/dns6/")) for b in params["boot_nodes"]):
            raise GenesisError("mainnet boot nodes must be DNS names, not IP addresses (the spec is public)")
        # GV-1 (W7): an empty or unfinished approved list refuses the build; it never waives the check.
        problems = mainnet_boot_node_problems()
        if problems:
            raise GenesisError("; ".join(problems))
        if params["boot_nodes"] != MAINNET_BOOT_NODES:
            raise GenesisError("mainnet boot_nodes must be exactly the approved MAINNET_BOOT_NODES")

    src = export["source"]
    exp = params["expect"]
    pins = {
        "old_genesis": src["genesis_hash"],
        "block_number": src["block_number"],
        "block_hash": src["block_hash"],
        "export_sha256": export_sha256,
    }
    for field, actual in pins.items():
        if field in exp and exp[field] != actual:
            raise GenesisError(f"export does not match params.expect.{field}: {actual} != {exp[field]}")
    missing = [f for f in SEAT_PARAM_FIELDS if f not in params["seats"]]
    extra = set(params["seats"]) - set(SEAT_PARAM_FIELDS)
    if missing or extra:
        # No emergency key on v2 (NPOS.md deviation 14).
        raise GenesisError(f"params.seats: missing {missing}, unknown {sorted(extra)}")
    v = params["validator"]
    if not isinstance(v, dict) or set(v) != {"stash", "session_key"}:
        raise GenesisError("params.validator must be {stash, session_key}")
    _account(v["stash"], "params.validator.stash")
    _key(v["session_key"], "params.validator.session_key")
    sudo = sudo_plan(params["sudo"])
    if network == "mainnet":
        ms = sudo and sudo.get("multisig")
        if not ms or (ms["threshold"], len(ms["signatories"])) != (MAINNET_SUDO_THRESHOLD, MAINNET_SUDO_SIGNATORIES):
            raise GenesisError("mainnet sudo must be the 2-of-3 steward multisig (decision 6)")
    _account(params["ed_sponsor"], "params.ed_sponsor")
    for t in params.get("testnet_transfers", []):
        if set(t) != {"from", "to", "grains"} or not isinstance(t["grains"], int) or t["grains"] <= 0:
            raise GenesisError("params.testnet_transfers entries must be {from, to, grains > 0}")
        _account(t["from"], "testnet_transfers.from")
        _account(t["to"], "testnet_transfers.to")
    for a in params.get("testnet_legacy_accounts", []):
        _account(a, "testnet_legacy_accounts")



def sudo_plan(sudo) -> dict | None:
    """`params.sudo`: null, an SS58 account, or {"multisig": {"threshold", "signatories"}}.

    A multisig's account is pallet-multisig's *safe* derivation (never a curve point, so no
    classical key can ever sign for it)."""
    if sudo is None:
        return None
    if isinstance(sudo, str):
        if sudo.startswith(PLACEHOLDER_PREFIX):
            raise GenesisError(f"params.sudo is still a placeholder ({sudo})")
        return {"account": ss58_encode(ss58_decode(sudo))}
    if not isinstance(sudo, dict) or set(sudo) != {"multisig"} or set(sudo["multisig"]) != {"threshold", "signatories"}:
        raise GenesisError("params.sudo must be null, an SS58 account or {multisig: {threshold, signatories}}")
    ms = sudo["multisig"]
    for a in ms["signatories"]:
        if isinstance(a, str) and a.startswith(PLACEHOLDER_PREFIX):
            raise GenesisError(f"params.sudo.multisig signatory is still a placeholder ({a})")
    ids = [ss58_decode(a) for a in ms["signatories"]]
    if not isinstance(ms["threshold"], int):
        raise GenesisError("params.sudo.multisig.threshold must be an integer")
    try:
        account = safe_multisig_account(ids, ms["threshold"])
    except ValueError as e:
        raise GenesisError(f"params.sudo.multisig: {e}") from e
    return {
        "account": ss58_encode(account),
        "multisig": {"threshold": ms["threshold"], "signatories": [ss58_encode(a) for a in sorted(ids)],
                     "derivation": "pallet-multisig safe_multi_account_id"},
        "remove_after_days": SUDO_REMOVE_AFTER_DAYS,
        "remove_by_block": SUDO_REMOVE_AFTER_DAYS * BLOCKS_PER_DAY,
    }


# ----------------------------------------------------------------------------- rules


def plan_genesis(export: dict, params: dict) -> dict:
    """Balances, the validator and the report: V2-MIGRATION.md section 8 as amended by
    NPOS.md 5.6 (only balances migrate; one validator with the 1,000 SILT minimum)."""
    balance: dict[str, int] = {}
    for a in export["accounts"]:
        balance[a["account"]] = int(a["free"]) + int(a["immature"])
    # A v1 bond that exists at the halt is returned to the account's free balance.
    for b in export["bonds"]:
        balance[b["account"]] = balance.get(b["account"], 0) + int(b["amount"])

    # Testnet only: move SILT from an old account to a test account, e.g. the testnet
    # validator's stash. The supply is unchanged.
    moved = []
    for t in params.get("testnet_transfers", []):
        src, dst = _account(t["from"], "from"), _account(t["to"], "to")
        if balance.get(src, 0) - t["grains"] < EXISTENTIAL_DEPOSIT:
            raise GenesisError(f"testnet transfer from {src}: it holds {balance.get(src, 0)} grains")
        balance[src] -= t["grains"]
        balance[dst] = balance.get(dst, 0) + t["grains"]
        moved.append({"from": src, "to": dst, "grains": t["grains"]})

    stash = _account(params["validator"]["stash"], "params.validator.stash")
    session_key = _key(params["validator"]["session_key"], "params.validator.session_key")
    if balance.get(stash, 0) < VALIDATOR_SELF_STAKE + EXISTENTIAL_DEPOSIT:
        raise GenesisError(f"validator stash {stash} holds {balance.get(stash, 0)} grains; it needs the "
                           f"{VALIDATOR_SELF_STAKE} self-stake plus the ED")

    # Dust: accounts below v2's ED cannot exist; their grains go to the staking reward pot.
    pot_hex = h(POT_ACCOUNT)
    if pot_hex in balance:
        raise GenesisError(f"pot account {pot_hex} already has an old-chain balance")
    dust = []
    for a in sorted(balance):
        if 0 < balance[a] < EXISTENTIAL_DEPOSIT:
            dust.append({"account": a, "grains": balance[a]})
    for d in dust:
        del balance[d["account"]]
    balance = {a: v for a, v in balance.items() if v > 0}
    pots = {pot_hex: sum(d["grains"] for d in dust)}

    # The pot's ED shortfall is paid by the sponsor (so no pallet mints at genesis).
    sponsor = _account(params["ed_sponsor"], "params.ed_sponsor")
    sponsored = []
    for p in (pot_hex,):
        if pots[p] < EXISTENTIAL_DEPOSIT:
            sponsored.append({"to": p, "grains": EXISTENTIAL_DEPOSIT - pots[p]})
            pots[p] = EXISTENTIAL_DEPOSIT
    total_sponsored = sum(x["grains"] for x in sponsored)
    floor = EXISTENTIAL_DEPOSIT + (VALIDATOR_SELF_STAKE if sponsor == stash else 0)
    if balance.get(sponsor, 0) - total_sponsored < floor:
        raise GenesisError(f"ed_sponsor {sponsor} cannot cover {total_sponsored} grains")
    balance[sponsor] -= total_sponsored
    balance.update(pots)

    supply = int(export["totals"]["supply"])
    if sum(balance.values()) != supply:
        raise GenesisError(f"genesis balances sum to {sum(balance.values())}, not the supply {supply}")
    # Every old-chain account (dust included) is a legacy ML-DSA account on v2: protected
    # from ordinary signatures, spendable only with its v1 key (section 6).
    legacy = sorted({a["account"] for a in export["accounts"]} | {b["account"] for b in export["bonds"]}
                    # Testnet only: v1 accounts that were not on the old testnet get the same
                    # legacy record, so a real v1 wallet can be tested against v2 (e.g. the
                    # Silt Wallet 3 to 4 move). They are funded with testnet_transfers.
                    | {_account(a, "testnet_legacy_accounts") for a in params.get("testnet_legacy_accounts", [])})
    if pot_hex in legacy:
        raise GenesisError("a pot account cannot be a legacy account")
    # Post-quantum only (NPOS.md 6.6): the runtime refuses every classical signer, so on mainnet
    # and testnet each account genesis gives a role (sudo, every steward, the validator stash,
    # testnet transfer targets) must be one a post-quantum key controls: an off-curve account
    # (fixed ML-DSA-65 or Falcon, which no Ed25519/Sr25519 key can sign for) or a Silt v1
    # legacy ML-DSA-65 account. A classical key there could never sign. PR3397-COMPARE.md 3.
    sudo = sudo_plan(params["sudo"])
    if params["network"] in ("mainnet", "testnet"):
        roles = [("validator stash", unhex(stash))]
        if sudo and sudo.get("multisig"):
            roles += [("steward", ss58_decode(s)) for s in sudo["multisig"]["signatories"]]
        elif sudo:
            roles.append(("sudo", ss58_decode(sudo["account"])))
        roles += [("testnet transfer target", unhex(m["to"])) for m in moved]
        for role, raw in roles:
            if not rejects_legacy_public_keys(raw) and h(raw) not in legacy:
                raise GenesisError(f"{role} {ss58_encode(raw)} could be a classical key: use a "
                                   "fixed ML-DSA-65 or Falcon account, or a Silt v1 account")
        if sudo and sudo.get("multisig"):
            people = [h(ss58_decode(s)) for s in sudo["multisig"]["signatories"]] + [h(unhex(stash))]
            if len(set(people)) != len(people):
                raise GenesisError("the stewards and the validator stash must be distinct accounts")
    # Public dev keys (G-M2, R-M3), on every network genesis.py builds, rehearsals included:
    # anyone can recompute their seeds. A dev seat key as the validator key would let anyone
    # produce and finalize every block; dev accounts among the stewards would let anyone hold
    # sudo for 90 days.
    dev_accounts, dev_seat_hashes = public_dev_keys()
    dev_roles = [("validator stash", unhex(stash)), ("ed_sponsor", unhex(sponsor))]
    if sudo and sudo.get("multisig"):
        dev_roles += [("steward", ss58_decode(s)) for s in sudo["multisig"]["signatories"]]
    elif sudo:
        dev_roles.append(("sudo", ss58_decode(sudo["account"])))
    dev_roles += [("testnet transfer target", unhex(m["to"])) for m in moved]
    dev_roles += [("testnet transfer source", unhex(m["from"])) for m in moved]
    for role, raw in dev_roles:
        if h(raw) in dev_accounts:
            raise GenesisError(f"{role} {ss58_encode(raw)} is a public dev account")
    if key_hash(session_key) in dev_seat_hashes:
        raise GenesisError("validator.session_key is a public dev seat key")
    validator = {"stash": stash, "self_stake": VALIDATOR_SELF_STAKE, "session_key": h(session_key),
                 "session_key_hash": key_hash(session_key), "legacy_account": stash in legacy}
    return {"balances": dict(sorted(balance.items())), "validator": validator, "dust": dust,
            "sponsored": sponsored, "testnet_transfers": moved, "supply": supply,
            "legacy_accounts": legacy, "sudo": sudo}


def make_patch(export: dict, params: dict, plan: dict) -> dict:
    v = plan["validator"]
    stash = ss58_encode(unhex(v["stash"]))
    seats_cfg = dict(params["seats"])
    seats_cfg["initialSeats"] = [{"owner": stash, "key": v["session_key"]}]
    # Lee's stash always holds one seat until it ends the guarantee itself (NPOS.md, P-1).
    seats_cfg["guaranteedValidator"] = stash
    return {
        "balances": {"balances": [[ss58_encode(account_hex(a)), v_] for a, v_ in plan["balances"].items()]},
        "seats": seats_cfg,
        "session": {"keys": [[stash, stash, {"silt": v["session_key_hash"]}]]},
        "staking": {
            "validatorCount": 1,
            "minimumValidatorCount": 1,
            "stakers": [[stash, stash, v["self_stake"], "Validator"]],
            "minValidatorBond": MIN_VALIDATOR_BOND,
            "minNominatorBond": MIN_NOMINATOR_BOND,
            "slashRewardFraction": 100_000_000,  # 10%
            # rc14 (Lee, Dec 15): the election's target bound (npos::MaxElectableTargets).
            # Staking refuses every election when there are more validators than that.
            "maxValidatorCount": 200,
            "maxNominatorCount": 50_000,
        },
        "subtensorModule": {
            "siltHeightOffset": export["source"]["block_number"],
            "subnetRegistrationStartBlock": 0,
            "balancesIssuance": plan["supply"],
            # rc11 (Lee, Dec 11): 1 SILT, fixed; no call changes it. verify_v2 checks it.
            "networkBurnFloor": NETWORK_BURN_FLOOR,
        },
        "sudo": {"key": plan["sudo"]["account"] if plan["sudo"] else None},
        "hashedAccounts": {"legacyAccounts": [ss58_encode(account_hex(a)) for a in plan["legacy_accounts"]]},
    }


def make_plain_spec(params: dict, code_hex: str, patch: dict) -> dict:
    return {
        "name": params["name"],
        "id": params["id"],
        "chainType": "Live",
        "bootNodes": list(params["boot_nodes"]),
        "telemetryEndpoints": None,
        "protocolId": params["protocol_id"],
        "properties": spec_properties(params),
        "forkBlocks": None,
        "badBlocks": None,
        "codeSubstitutes": {},
        "genesis": {"runtimeGenesis": {"code": code_hex, "patch": patch}},
    }


def predecessor_record(export: dict, export_sha256: str, params_sha256: str) -> bytes:
    src = export["source"]
    return (
        bytes([PREDECESSOR_FORMAT])
        + unhex(src["genesis_hash"])
        + src["block_number"].to_bytes(4, "little")
        + unhex(src["block_hash"])
        + unhex(src["state_root"])
        + bytes.fromhex(export_sha256)
        + bytes.fromhex(params_sha256)
    )


def decode_predecessor(raw: bytes) -> dict:
    r = Reader(raw)
    out = {"format": r.u8(), "old_genesis": h(r.take(32)), "height": r.u32(),
           "block_hash": h(r.take(32)), "state_root": h(r.take(32)),
           "export_sha256": r.take(32).hex(), "params_sha256": r.take(32).hex()}
    r.done()
    return out


def raw_top(raw_spec: dict) -> dict[bytes, bytes]:
    g = raw_spec["genesis"]["raw"]
    if g.get("childrenDefault"):
        raise GenesisError("raw spec has child tries")
    return {unhex(k): unhex(v) for k, v in g["top"].items()}


SUBNET_REGISTRATION_START_KEY = storage_prefix("SubtensorModule", "SubnetRegistrationStartBlock")


def write_approved_values(top: dict[str, str]) -> None:
    """Write every approved value into a raw genesis `top` (hex keys and values). A key the
    runtime's own genesis build already wrote must already hold the approved value."""
    for name, key, value in approved_writes():
        have = top.get(h(key))
        if have is not None and have != h(value):
            raise GenesisError(f"runtime genesis wrote {name} = {have}, not the approved {h(value)}")
        top[h(key)] = h(value)


def check_registration_open(top: dict[str, str]) -> None:
    """Subnet registration is open from the first v2 block (Lee): the start block is written,
    and it is 0."""
    start = top.get(h(SUBNET_REGISTRATION_START_KEY))
    if start != h((0).to_bytes(8, "little")):
        raise GenesisError(f"SubtensorModule::SubnetRegistrationStartBlock is {start} at genesis, not 0")


# ----------------------------------------------------------------------------- runtime version
#
# rc14 (W7): System::LastRuntimeUpgrade is stamped from the :code WASM's own RuntimeVersion
# (its `runtime_version` custom section, the value Core_version returns), not from whatever
# runtime the node used to build genesis. If they differ, block 1 runs on_runtime_upgrade.

LAST_RUNTIME_UPGRADE_KEY = storage_prefix("System", "LastRuntimeUpgrade")
ZSTD_WASM_PREFIX = bytes([82, 188, 83, 118, 70, 219, 142, 5])  # sp-maybe-compressed-blob


def _leb128(b: bytes, i: int) -> tuple[int, int]:
    r = shift = 0
    while True:
        x = b[i]
        i += 1
        r |= (x & 0x7F) << shift
        shift += 7
        if x < 0x80:
            return r, i


def _compact(b: bytes, i: int) -> tuple[int, int]:
    mode = b[i] & 3
    if mode == 0:
        return b[i] >> 2, i + 1
    if mode == 1:
        return int.from_bytes(b[i:i + 2], "little") >> 2, i + 2
    if mode == 2:
        return int.from_bytes(b[i:i + 4], "little") >> 2, i + 4
    raise GenesisError("runtime_version: big compact length")


def _encode_compact(n: int) -> bytes:
    if n < 1 << 6:
        return bytes([n << 2])
    if n < 1 << 14:
        return ((n << 2) | 1).to_bytes(2, "little")
    if n < 1 << 30:
        return ((n << 2) | 2).to_bytes(4, "little")
    raise GenesisError(f"compact {n} too large")


def wasm_of(code: bytes) -> bytes:
    """The plain WASM of a :code blob (zstd-compressed runtimes are unpacked with `zstd`)."""
    if code.startswith(ZSTD_WASM_PREFIX):
        try:
            out = subprocess.run(["zstd", "-d", "-c"], input=code[len(ZSTD_WASM_PREFIX):],
                                 capture_output=True, check=True)
        except (OSError, subprocess.CalledProcessError) as err:
            raise GenesisError(f"cannot unpack the compressed runtime (is zstd installed?): {err}") from err
        code = out.stdout
    if code[:4] != b"\0asm":
        raise GenesisError(":code is not a WASM module")
    return code


def code_version(code: bytes) -> tuple[str, int]:
    """(spec_name, spec_version) from the WASM's `runtime_version` custom section."""
    wasm = wasm_of(code)
    i = 8
    while i < len(wasm):
        section, size_end = wasm[i], i + 1
        size, j = _leb128(wasm, size_end)
        end = j + size
        if section == 0:
            n, k = _leb128(wasm, j)
            if wasm[k:k + n] == b"runtime_version":
                p = k + n
                length, p = _compact(wasm, p)
                spec_name = wasm[p:p + length].decode()
                p += length
                length, p = _compact(wasm, p)  # impl_name
                p += length + 4  # authoring_version
                return spec_name, int.from_bytes(wasm[p:p + 4], "little")
        i = end
    raise GenesisError("the runtime has no runtime_version section")


def last_runtime_upgrade(code: bytes) -> bytes:
    """SCALE `LastRuntimeUpgradeInfo { spec_version: Compact<u32>, spec_name }` of `code`."""
    spec_name, spec_version = code_version(code)
    name = spec_name.encode()
    return _encode_compact(spec_version) + _encode_compact(len(name)) + name


def stamp_last_runtime_upgrade(top: dict[str, str], code: bytes) -> None:
    """Stamp LastRuntimeUpgrade from `code` itself (replacing the node's value)."""
    top[h(LAST_RUNTIME_UPGRADE_KEY)] = h(last_runtime_upgrade(code))


def genesis_hash_of(raw_spec: dict) -> str:
    return h(genesis_block_hash(trie_root(raw_top(raw_spec), V2_STATE_VERSION)))


# ----------------------------------------------------------------------------- node


class Node:
    """Runs the v2 node binary directly or, from macOS, inside a Linux container."""

    def __init__(self, binary: str, docker_image: str | None):
        self.binary = os.path.abspath(binary)
        self.image = docker_image

    def run(self, work_dir: str, args: list[str]) -> bytes:
        """`node <args>`; paths under `work_dir` are mapped into the container."""
        work_dir = os.path.abspath(work_dir)
        if self.image:
            inner = ["/work" + a[len(work_dir):] if a.startswith(work_dir + os.sep) else a for a in args]
            cmd = ["docker", "run", "--rm", "--network", "none",
                   "-v", f"{work_dir}:/work", "-v", f"{os.path.dirname(self.binary)}:/bin-v2:ro",
                   self.image, f"/bin-v2/{os.path.basename(self.binary)}", *inner]
        else:
            cmd = [self.binary, *args]
        out = subprocess.run(cmd, capture_output=True)
        if out.returncode != 0:
            raise GenesisError(f"node {args[0]} failed: {out.stderr.decode(errors='replace')[-2000:]}")
        return out.stdout

    def build_spec(self, work_dir: str, args: list[str]) -> bytes:
        return self.run(work_dir, ["build-spec", *args])


def runtime_code(node: Node, work_dir: str) -> str:
    plain = json.loads(node.build_spec(work_dir, ["--chain", "local", "--disable-default-bootnode"]))
    return plain["genesis"]["runtimeGenesis"]["code"]


# ----------------------------------------------------------------------------- build


def build(export_path: str, params_path: str, node: Node, out_dir: str, runtime_wasm: str | None = None) -> dict:
    with open(export_path, "rb") as f:
        export_bytes = f.read()
    export = json.loads(export_bytes)
    if canonical_json(export) != export_bytes:
        raise GenesisError("export.json is not in canonical form (was it edited?)")
    export_sha256 = sha256_hex(export_bytes)
    with open(params_path, "rb") as f:
        params_bytes = f.read()
    params = json.loads(params_bytes)
    params_sha256 = sha256_hex(params_bytes)

    check_export(export)
    check_params(params, export, export_sha256)
    properties = spec_properties(params)  # boot_pins checked before the node runs
    os.makedirs(out_dir, exist_ok=True)
    plan = plan_genesis(export, params)

    if runtime_wasm:
        # A runtime the node does not embed (an older node, as on launch day): the node builds
        # genesis by running this code's own genesis builder (the plain spec carries it). The
        # params must pin its sha256.
        if not params.get("runtime_code_sha256"):
            raise GenesisError("--runtime-wasm needs params.runtime_code_sha256")
        with open(runtime_wasm, "rb") as f:
            code = h(f.read())
    else:
        code = runtime_code(node, out_dir)
    code_sha256 = sha256_hex(unhex(code))
    if params.get("runtime_code_sha256") and params["runtime_code_sha256"] != code_sha256:
        raise GenesisError(f"node's runtime code sha256 {code_sha256} != params.runtime_code_sha256")

    plain = make_plain_spec(params, code, make_patch(export, params, plan))
    plain_path = os.path.join(out_dir, f"{params['id']}.plain.json")
    with open(plain_path, "w") as f:
        json.dump(plain, f, indent=2, sort_keys=True)
        f.write("\n")
    raw = json.loads(node.build_spec(out_dir, ["--chain", os.path.abspath(plain_path), "--raw",
                                               "--disable-default-bootnode"]))

    # The node's raw output is trusted for nothing (G-M1): properties (the boot node pins) and
    # bootNodes must come through build-spec exactly as written.
    if raw.get("properties") != properties:
        raise GenesisError(f"build-spec changed the spec properties: {raw.get('properties')!r}")
    if raw.get("bootNodes") != list(params["boot_nodes"]):
        raise GenesisError(f"build-spec changed bootNodes: {raw.get('bootNodes')!r}")
    top = raw["genesis"]["raw"]["top"]
    writes = [(SILT_MINTED_KEY, int(export["totals"]["minted"]).to_bytes(8, "little")),
              (PREDECESSOR_KEY, predecessor_record(export, export_sha256, params_sha256)),
              (CHILL_THRESHOLD_KEY, bytes([CHILL_THRESHOLD_PERCENT]))]
    writes += [(key, value) for _, key, value in drand_writes(params)]
    for key, value in writes:
        if h(key) in top:
            raise GenesisError(f"runtime genesis already wrote {h(key)}")
        top[h(key)] = h(value)
    # AdminUtils::HashedAccountsEnabled must be written explicitly as true: clients that read the
    # raw key treat an absent key as off. Newer runtimes write it in their genesis build; older
    # ones (silt-testnet's) leave it to the storage default, so write it here if it is absent.
    enabled = top.get(h(HASHED_ACCOUNTS_ENABLED_KEY))
    if enabled is None:
        top[h(HASHED_ACCOUNTS_ENABLED_KEY)] = "0x01"
    elif enabled != "0x01":
        raise GenesisError(f"AdminUtils::HashedAccountsEnabled is {enabled} at genesis, not true")
    write_approved_values(top)
    check_registration_open(top)
    # The node's raw output is trusted for nothing (G-M1): its :code must be the runtime we hashed.
    if sha256_hex(unhex(top.get(":code" if ":code" in top else h(b":code"), "0x"))) != code_sha256:
        raise GenesisError("the raw spec's :code is not the runtime whose sha256 was checked")
    stamp_last_runtime_upgrade(top, unhex(code))
    unknown = unknown_storage([unhex(k) for k in top])
    if unknown:
        raise GenesisError(f"the raw spec holds storage outside the allow list: {unknown[:5]}")
    raw["genesis"]["raw"]["top"] = dict(sorted(top.items()))
    raw_bytes = (json.dumps(raw, indent=2, sort_keys=True) + "\n").encode()
    raw_path = os.path.join(out_dir, f"{params['id']}.raw.json")
    with open(raw_path, "wb") as f:
        f.write(raw_bytes)

    genesis_hash = genesis_hash_of(raw)
    report = {
        "format": REPORT_FORMAT,
        "genesis_hash": genesis_hash,
        "raw_spec_sha256": sha256_hex(raw_bytes),
        "export_sha256": export_sha256,
        "params_sha256": params_sha256,
        "runtime_code_sha256": code_sha256,
        "runtime_version": dict(zip(("spec_name", "spec_version"), code_version(unhex(code)))),
        "network": params["network"],
        "chain_id": params["id"],
        "old_chain": {k: export["source"][k] for k in ("genesis_hash", "block_number", "block_hash", "state_root")},
        "silt_height_offset": export["source"]["block_number"],
        "silt_minted": export["totals"]["minted"],
        "supply": str(plan["supply"]),
        "accounts": len(plan["balances"]),
        "validator": plan["validator"],
        "dust": plan["dust"],
        "sponsored": plan["sponsored"],
        "testnet_transfers": plan["testnet_transfers"],
        "pot_account": h(POT_ACCOUNT),
        "legacy_accounts": len(plan["legacy_accounts"]),
        "sudo": plan["sudo"],
        "boot_nodes": list(params["boot_nodes"]),
        "boot_pins": properties.get(SPEC_PINS_PROPERTY, {}),
        "approved_values": [{"item": name, "value": h(value)} for name, _, value in approved_writes()],
        "subnet_registration_start_block": 0,
        "drand_round": params.get("drand_round"),
    }
    with open(os.path.join(out_dir, "genesis-report.json"), "wb") as f:
        f.write(canonical_json(report))
    return report


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    b = sub.add_parser("build", help="build the v2 chain spec from an export")
    b.add_argument("--export", required=True)
    b.add_argument("--params", required=True)
    b.add_argument("--node", required=True, help="the released v2 node-subtensor binary")
    b.add_argument("--docker-image", help="run the (Linux) node binary in this image, offline")
    b.add_argument("--out-dir", required=True)
    b.add_argument("--runtime-wasm", help="use this runtime as :code instead of the node's own; params must pin its sha256")
    hs = sub.add_parser("hash", help="genesis hash of a raw chain spec")
    hs.add_argument("raw_spec")
    args = ap.parse_args(argv)

    try:
        if args.cmd == "hash":
            with open(args.raw_spec) as f:
                raw = json.load(f)
            top = raw_top(raw)
            out = {"genesis_hash": genesis_hash_of(raw)}
            if PREDECESSOR_KEY in top:
                out["predecessor"] = decode_predecessor(top[PREDECESSOR_KEY])
            print(json.dumps(out, indent=2))
            return 0
        report = build(args.export, args.params, Node(args.node, args.docker_image), args.out_dir,
                       args.runtime_wasm)
    except (GenesisError, ValueError, KeyError) as e:
        print(f"genesis FAILED: {e}", file=sys.stderr)
        return 1
    print(json.dumps({k: report[k] for k in (
        "genesis_hash", "export_sha256", "params_sha256", "runtime_code_sha256", "raw_spec_sha256",
        "supply", "accounts", "chain_id")}, indent=2))
    v = report["validator"]
    print(f"validator {v['stash']} self-stake {v['self_stake']} session key {v['session_key_hash']}; "
          f"dust accounts: {len(report['dust'])}, "
          f"sponsored grains: {sum(x['grains'] for x in report['sponsored'])}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
