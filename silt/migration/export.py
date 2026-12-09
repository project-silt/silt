#!/usr/bin/env python3
"""Silt v2 state exporter (V2-MIGRATION.md, sections 2-5).

Reads the complete state of one block of the old Silt chain, proves it complete
(state trie root == header state root, header hash == block hash), classifies every
key, checks that every grain of SILT is accounted for, and writes `export.json`
(format `silt-v2-export/1`, canonical JSON).

    python3 -I export.py --rpc URL --block-hash 0x… --out export.json [--pairs-out pairs.json]
    python3 -I export.py --pairs-in pairs.json --out export.json      # offline, no node

Standard library only. Exit status 0 only when every check passes.
"""

from __future__ import annotations

import argparse
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from siltstate import (  # noqa: E402
    Reader,
    Rpc,
    blake2_128,
    canonical_json,
    decode_exact,
    h,
    header_hash,
    old_account_id,
    sha256_hex,
    storage_prefix,
    trie_root,
    twox64,
    twox128,
    unhex,
)

FORMAT = "silt-v2-export/1"
PAIRS_FORMAT = "silt-v2-pairs/1"
MAINNET_GENESIS = "0x3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b"

# Old runtime constants (substrate/runtime/src/lib.rs, sdk/scp.rs at silt-mainnet-v47-linux).
GRAIN = 1_000_000_000
INITIAL_SUBSIDY = 250_000_000
ERA = 42_000_000
LAST_SUBSIDIZED = 400_000  # v47 `no-bridge-subsidy`: nothing is minted after this height
SCP_BOND = 10 * GRAIN
MLDSA65_PUBLIC_KEY_LEN = 1952
BRIDGE_RECORD_KEY = b"silt/private-scp/pow-transition/v1"
GENESIS_MESSAGE_KEY = b"silt:genesis:message"
CODE_KEY = b":code"
CHILD_STORAGE = b":child_storage:"
STORAGE_VERSION = twox128(":__STORAGE_VERSION__:")


class ExportError(Exception):
    pass


def issued_through(height: int) -> int:
    remaining, reward, total = height, INITIAL_SUBSIDY, 0
    while remaining > 0 and reward > 0:
        blocks = min(remaining, ERA)
        total += blocks * reward
        remaining -= blocks
        reward >>= 1
    return total


def supply_through(height: int, spec_version: int) -> int:
    """The old runtime's `supply_through`: v47 mints nothing after 400,000."""
    if height <= LAST_SUBSIDIZED:
        return issued_through(height)
    if spec_version == 47:
        return issued_through(LAST_SUBSIDIZED)
    raise ExportError(
        f"height {height} is past {LAST_SUBSIDIZED} under spec {spec_version}; "
        "only v47's no-subsidy rule is specified"
    )


# ----------------------------------------------------------------------------- registry
#
# Every storage item of the v47 runtime source (183 items), FRAME System, and the raw keys,
# each in exactly one class. See V2-MIGRATION.md section 4.

CARRY = "carry"  # decoded into the export
RECORD = "record"  # decoded into `source` / `records` / totals
DROP = "drop"  # no SILT; counted only
REFUSE = "refuse"  # holds or owes value with no v2 rule: must be absent or all-zero

_V = lambda name: (name, name)  # noqa: E731  storage_alias(verbatim): pallet == item

_CLASSES: dict[str, list[tuple[str, str]]] = {
    CARRY: [
        ("Silt", "Free"),
        ("Silt", "Immature"),
        ("Silt", "NextNonce"),
        _V("ScpBondedAt"),
        _V("ScpVotingChange"),
        _V("ScpCurrentVotingKey"),
        _V("ScpVotingOwner"),
    ],
    RECORD: [
        ("Silt", "PowIssued"),
        ("Silt", "PosIssued"),
        ("Silt", "NativeBurned"),
        ("SiltTransactions", "NativeTotals"),
        _V("ScpBondCustody"),
        _V("ScpRosterCommitment"),
        ("SiltTransactions", "MiningTimestamps"),
    ],
    DROP: [
        ("Silt", "AnchoredLaunch"),
        ("Silt", "BootstrapHeight"),
        ("Silt", "BootstrapRatification"),
        ("Silt", "EconomyEnabled"),
        ("Silt", "MiningStartMillis"),
        ("Silt", "Params"),
        ("Silt", "PowBootstrapRecovery"),
        ("Silt", "ProfileId"),
        ("Silt", "SessionUpgradeAt"),
        ("Silt", "SessionUpgradedAt"),
        ("Silt", "SessionsEnabled"),
        ("SiltTransactions", "AppliedUpgrade"),
        ("SiltTransactions", "Difficulty"),
        ("SiltTransactions", "Enabled"),
        ("SiltTransactions", "MinLaunchValidators"),
        ("SiltTransactions", "ReleaseStewards"),
        ("SiltTransactions", "StakingSlot"),
        ("SiltDelegation", "MemberLayoutComplete"),
        ("SiltParticipation", "EqualVotesFrom"),
        ("SiltStake", "MiningExits"),
        ("SiltSubnets", "ParallelEnabled"),
        ("SiltSubnets", "IdentityLayout"),
        ("SiltSubnets", "SymbolBackfill"),
        ("SubtensorModule", "TokenSymbol"),
        _V("PrivateScpEnabled"),
        _V("ScpAdmissionOpen"),
        _V("ScpLastSlot"),
    ],
    REFUSE: [
        ("Silt", "Bonds"),
        ("Silt", "Elected"),
        ("Silt", "FirstElection"),
        ("Silt", "Nominees"),
        ("Silt", "TerminalPow"),
        ("SiltTransactions", "Current"),
        ("SiltTransactions", "RewardAccounts"),
        ("SiltTransactions", "ScheduledUpgrade"),
        ("SiltTransactions", "StewardAcceptances"),
        ("SiltTransactions", "StewardProposal"),
        ("SiltAccountAuth", "PublicKeys"),
        ("SiltCustodyMigration", "Offers"),
        *[("SiltDelegation", n) for n in (
            "ExitAdvances", "ExitBounds", "ExitShares", "Exits", "GlobalTerms", "MemberSharesV2",
            "Members", "Pools", "ReadyAssets", "ReadyBefore", "ReadyBounds", "RewardDestinations",
            "TakeHistory", "TotalStaked", "ValidatorExitShares")],
        *[("SiltDiscovery", n) for n in (
            "Axons", "Certificates", "LastMetrics", "LastScores", "Prometheus", "ServingLimits")],
        *[("SiltEconomy", n) for n in ("GrantEscrow", "GrantReserves", "Grants", "Recent")],
        *[("SiltEpochs", n) for n in (
            "BurnColumns", "ChosenOwnerHotkeys", "Closed", "DeadlineCursor", "Deadlines",
            "DeadlinesIndexed", "DeferredCursor", "EdgeCount", "EpochLoads", "Epochs",
            "ExternalRows", "FamiliesNext", "FamiliesNow", "GradePolicies", "GradeRows",
            "GradeUpdates", "Head", "Histories", "LaneRetirements", "LastBurn", "LastTerms",
            "Links", "Mechanisms", "NextClose", "OwnerHotkeyUpdates", "OwnerOperators",
            "OwnerSeat", "Policies", "Queues", "RosterPolicies", "RowIndex", "TimedEnvelopes",
            "WeightDelegates", "WeightsVersions")],
        *[("SiltKeys", n) for n in ("Aliases", "Operators", "Owners", "Proposals")],
        *[("SiltMarket", n) for n in (
            "BookState", "Books", "ById", "ByOwner", "NativeEscrow", "OrderPages")],
        *[("SiltParticipation", n) for n in ("LastPaid", "Outgoing", "OutgoingCount", "SnapshotAnchor")],
        *[("SiltRewardBuy", n) for n in ("AttendancePlans", "Escrow", "Head", "Plans", "Queue", "Tail")],
        *[("SiltServices", n) for n in ("Escrow", "Offers", "Purchases", "Sponsors")],
        *[("SiltStake", n) for n in (
            "ActiveKeys", "Claims", "Compounding", "ExitReserve", "Expirations", "FoundingBonds",
            "Penalties", "QueuedKeys", "RetainingCommittee", "Sessions", "SigningStashes",
            "UnlockTotal", "Unlocking", "VotingHistory")],
        *[("SiltSubnets", n) for n in (
            "Burned", "Holdings", "IndexCursor", "Indexed", "LastNetuid", "LastNetworkByOwner",
            "LastRegistration", "LastRound", "Miners", "Netuids", "NetworkLaunch", "Networks",
            "RegistrationReceipts", "Rounds", "SubnetIdentities", "Symbols")],
        ("SubtensorModule", "NetworkRegisteredAt"),
        ("SubtensorModule", "SubnetIdentitiesV3"),
        *[_V(n) for n in (
            "ScpClosedBallots", "ScpDelayedEscrow", "ScpEarningRoster", "ScpNext", "ScpNextVoters",
            "ScpOpenBallots", "ScpOutstanding", "ScpPageCredits", "ScpPaid", "ScpQueue",
            "ScpRewardEscrow", "ScpRound", "ScpUnassigned", "ScpVoteCredits", "ScpVoteRecipients")],
    ],
}

ITEMS: dict[bytes, tuple[str, str]] = {}
for _cls, _items in _CLASSES.items():
    for _pallet, _item in _items:
        _p = storage_prefix(_pallet, _item)
        if _p in ITEMS:
            raise AssertionError(f"duplicate registry entry {_pallet}::{_item}")
        ITEMS[_p] = (f"{_pallet}::{_item}", _cls)

PALLETS_WITH_VERSION = {twox128(p): p for p in ("System", "Silt", "SiltTransactions", "SubtensorModule")}
SYSTEM = twox128("System")


def _prefix(pallet: str, item: str) -> bytes:
    return storage_prefix(pallet, item)


P_FREE = _prefix("Silt", "Free")
P_IMMATURE = _prefix("Silt", "Immature")
P_NONCE = _prefix("Silt", "NextNonce")
P_BONDED_AT = _prefix("ScpBondedAt", "ScpBondedAt")
P_VOTING_CHANGE = _prefix("ScpVotingChange", "ScpVotingChange")
P_CURRENT_KEY = _prefix("ScpCurrentVotingKey", "ScpCurrentVotingKey")
P_VOTING_OWNER = _prefix("ScpVotingOwner", "ScpVotingOwner")
P_MINING_TS = _prefix("SiltTransactions", "MiningTimestamps")
P_BLOCK_HASH = _prefix("System", "BlockHash")
P_NUMBER = _prefix("System", "Number")
P_LAST_UPGRADE = _prefix("System", "LastRuntimeUpgrade")


def _blake2_128_concat_account(key: bytes, prefix: bytes, name: str) -> bytes:
    rest = key[len(prefix):]
    if len(rest) != 48 or blake2_128(rest[16:]) != rest[:16]:
        raise ExportError(f"{name}: malformed Blake2_128Concat account key {h(key)}")
    return rest[16:]


def _twox64_concat_u32(key: bytes, prefix: bytes, name: str) -> int:
    rest = key[len(prefix):]
    if len(rest) != 12 or twox64(rest[8:]) != rest[:8]:
        raise ExportError(f"{name}: malformed Twox64Concat u32 key {h(key)}")
    return int.from_bytes(rest[8:], "little")


def _u64(v: bytes) -> int:
    return decode_exact(v, Reader.u64)


def _key_vec(r: Reader) -> bytes:
    key = r.bytes_vec()
    if len(key) != MLDSA65_PUBLIC_KEY_LEN:
        raise ExportError(f"voting key has {len(key)} bytes, expected {MLDSA65_PUBLIC_KEY_LEN}")
    return key


def classify(key: bytes) -> tuple[str, str]:
    """(item name, class) of a state key. Raises on an unknown key."""
    if key.startswith(CHILD_STORAGE):
        raise ExportError(f"child storage is not supported: {h(key)}")
    if key == CODE_KEY:
        return ":code", RECORD
    if key == GENESIS_MESSAGE_KEY:
        return "silt:genesis:message", RECORD
    if key == BRIDGE_RECORD_KEY:
        return BRIDGE_RECORD_KEY.decode(), RECORD
    if len(key) >= 32:
        if key[:32] in ITEMS:
            return ITEMS[key[:32]]
        if key[16:32] == STORAGE_VERSION and key[:16] in PALLETS_WITH_VERSION and len(key) == 32:
            return f"{PALLETS_WITH_VERSION[key[:16]]}::<storage version>", DROP
        if key[:16] == SYSTEM:
            return ("System::BlockHash", RECORD) if key[:32] == P_BLOCK_HASH else ("System::*", DROP)
    raise ExportError(f"unknown state key {h(key)} (no rule in V2-MIGRATION.md section 4)")


# ----------------------------------------------------------------------------- export


def build_export(header: dict, block_hash: str, pairs: dict[bytes, bytes], *,
                 expect_genesis: str | None, expect_height: int | None) -> dict:
    # 1. Completeness: header and state root.
    if h(header_hash(header)) != block_hash:
        raise ExportError("header does not hash to the block hash")
    state_root = header["stateRoot"]
    if h(trie_root(pairs, 1)) != state_root:
        raise ExportError("state trie root (layout V1) does not match the header: the key set is incomplete or altered")
    number = int(header["number"], 16)

    # 2. Classify every key.
    dropped: dict[str, int] = {}
    refused: list[str] = []
    for k, v in pairs.items():
        name, cls = classify(k)
        if cls == DROP:
            dropped[name] = dropped.get(name, 0) + 1
        elif cls == REFUSE:
            if any(v):
                refused.append(f"{name} {h(k)}")
            else:
                dropped[name + " (zero)"] = dropped.get(name + " (zero)", 0) + 1
    if refused:
        raise ExportError("state holds value with no v2 rule (V2-MIGRATION.md section 4): "
                          + "; ".join(sorted(refused)[:20])
                          + (f" … and {len(refused) - 20} more" if len(refused) > 20 else ""))

    # 3. Identity of the chain and block.
    if decode_exact(pairs.get(P_NUMBER, b""), Reader.u32) != number:
        raise ExportError("System::Number does not match the header")
    genesis_key = P_BLOCK_HASH + twox64((0).to_bytes(4, "little")) + (0).to_bytes(4, "little")
    if genesis_key not in pairs:
        raise ExportError("System::BlockHash(0) is missing")
    genesis = h(pairs[genesis_key])
    if expect_genesis is not None and genesis != expect_genesis:
        raise ExportError(f"old genesis is {genesis}, expected {expect_genesis}")
    if expect_height is not None and number != expect_height:
        raise ExportError(f"block number is {number}, expected {expect_height}")
    spec_version, spec_name = decode_exact(
        pairs[P_LAST_UPGRADE], lambda r: (r.compact(), r.bytes_vec().decode())
    )

    # 4. Decode carried items.
    free: dict[bytes, int] = {}
    immature: dict[bytes, int] = {}
    nonce: dict[bytes, int] = {}
    bonded_at: dict[bytes, int] = {}
    change: dict[bytes, tuple[int, bytes]] = {}
    current: dict[bytes, bytes] = {}
    voting_owner: dict[bytes, bytes] = {}
    timestamps: dict[int, int] = {}
    block_hashes = 0
    for k, v in pairs.items():
        p = k[:32]
        if p == P_FREE:
            a = _blake2_128_concat_account(k, p, "Silt::Free")
            amount = _u64(v)
            if amount:
                free[a] = amount
        elif p == P_IMMATURE:
            _twox64_concat_u32(k, p, "Silt::Immature")
            a, amount = decode_exact(v, lambda r: (r.take(32), r.u64()))
            immature[a] = immature.get(a, 0) + amount
        elif p == P_NONCE:
            nonce[_blake2_128_concat_account(k, p, "Silt::NextNonce")] = _u64(v)
        elif p == P_BONDED_AT:
            bonded_at[_blake2_128_concat_account(k, p, "ScpBondedAt")] = decode_exact(v, Reader.u32)
        elif p == P_VOTING_CHANGE:
            a = _blake2_128_concat_account(k, p, "ScpVotingChange")
            change[a] = decode_exact(v, lambda r: (r.u32(), _key_vec(r)))
        elif p == P_CURRENT_KEY:
            current[_blake2_128_concat_account(k, p, "ScpCurrentVotingKey")] = decode_exact(v, _key_vec)
        elif p == P_VOTING_OWNER:
            kid = _blake2_128_concat_account(k, p, "ScpVotingOwner")
            voting_owner[kid] = decode_exact(v, lambda r: r.take(32))
        elif p == P_MINING_TS:
            timestamps[_twox64_concat_u32(k, p, "MiningTimestamps")] = _u64(v)
        elif p == P_BLOCK_HASH:
            block_hashes += 1
    dropped["System::BlockHash"] = block_hashes

    def value(pallet: str, item: str, fn=Reader.u64, default=0):
        raw = pairs.get(_prefix(pallet, item))
        return default if raw is None else decode_exact(raw, fn)

    pow_issued = value("Silt", "PowIssued")
    pos_issued = value("Silt", "PosIssued")
    burned = value("Silt", "NativeBurned")
    bond_custody = value("ScpBondCustody", "ScpBondCustody")
    totals_raw = value("SiltTransactions", "NativeTotals",
                       lambda r: [r.u64() for _ in range(6)], None)
    roster = value("ScpRosterCommitment", "ScpRosterCommitment", lambda r: r.take(32), None)
    bridge = None
    if BRIDGE_RECORD_KEY in pairs:
        g, ph, phash, pcode, rost = decode_exact(
            pairs[BRIDGE_RECORD_KEY],
            lambda r: (r.take(32), r.u32(), r.take(32), r.take(32), r.take(32)),
        )
        bridge = {"genesis": h(g), "parent_height": ph, "parent_hash": h(phash),
                  "predecessor_code_sha256": pcode.hex(), "roster": h(rost)}
        if h(g) != genesis:
            raise ExportError("bridge record names a different genesis")

    # 5. Bonds and their voting keys (in effect at the next voting height, N + 1).
    bonds = []
    for a in sorted(bonded_at):
        key, source = None, None
        if a in change and change[a][0] <= number + 1:
            key, source = change[a][1], "scheduled"
        elif a in current:
            key, source = current[a], "current"
        if key is not None and voting_owner.get(old_account_id(key)) != a:
            raise ExportError(f"voting key of {h(a)} is not bound to it in ScpVotingOwner")
        bonds.append({"account": h(a), "bonded_at": bonded_at[a], "amount": str(SCP_BOND),
                      "voting_key": h(key) if key is not None else None,
                      "voting_key_source": source})
    for a in set(change) | set(current):
        if a not in bonded_at:
            raise ExportError(f"voting key for unbonded account {h(a)}")
    if bonded_at and number < 300_000:
        raise ExportError("bonds before the v46 bridge height")

    # 6. Conservation (section 5).
    sum_free, sum_immature = sum(free.values()), sum(immature.values())
    minted = pow_issued + pos_issued
    expected = supply_through(number, spec_version)
    checks = {
        "bond custody == 10 SILT x bonds": bond_custody == SCP_BOND * len(bonded_at),
        "free + immature + bonds + burned == minted":
            sum_free + sum_immature + bond_custody + burned == minted,
        "minted == supply_through(N)": minted == expected,
    }
    if totals_raw is not None:
        candidates, nominators, t_free, t_bonds, t_noms, t_imm = totals_raw
        checks["NativeTotals == records"] = (
            (candidates, nominators, t_free, t_bonds, t_noms, t_imm)
            == (0, 0, sum_free, 0, 0, sum_immature)
        )
    failed = [name for name, ok in checks.items() if not ok]
    if failed:
        raise ExportError(
            f"conservation failed: {failed} (free {sum_free}, immature {sum_immature}, "
            f"bond custody {bond_custody}, burned {burned}, pow {pow_issued}, pos {pos_issued}, "
            f"supply_through {expected})"
        )

    accounts = []
    for a in sorted(set(free) | set(immature) | set(nonce)):
        accounts.append({"account": h(a), "free": str(free.get(a, 0)),
                         "immature": str(immature.get(a, 0)), "nonce": nonce.get(a, 0)})

    code = pairs.get(CODE_KEY)
    if code is None:
        raise ExportError(":code is missing")
    message = pairs.get(GENESIS_MESSAGE_KEY)
    return {
        "format": FORMAT,
        "source": {
            "genesis_hash": genesis,
            "block_number": number,
            "block_hash": block_hash,
            "parent_hash": header["parentHash"],
            "state_root": state_root,
            "state_version": 1,
            "spec_name": spec_name,
            "spec_version": spec_version,
            "code_sha256": sha256_hex(code),
            "timestamp_ms": timestamps.get(number),
            "key_count": len(pairs),
        },
        "accounts": accounts,
        "bonds": bonds,
        "totals": {
            "pow_issued": str(pow_issued),
            "pos_issued": str(pos_issued),
            "minted": str(minted),
            "native_burned": str(burned),
            "free": str(sum_free),
            "immature": str(sum_immature),
            "bond_custody": str(bond_custody),
            "supply": str(minted - burned),
        },
        "records": {
            "roster_commitment": h(roster) if roster is not None else None,
            "bridge_transition": bridge,
            "genesis_message_sha256": sha256_hex(message) if message is not None else None,
        },
        "dropped": dict(sorted((k, v) for k, v in dropped.items() if v)),
    }


# ----------------------------------------------------------------------------- sources


def fetch_pairs(rpc: Rpc, block_hash: str, page: int = 1000, batch: int = 256) -> dict[bytes, bytes]:
    keys: list[str] = []
    start = None
    while True:
        got = rpc("state_getKeysPaged", "0x", page, start, block_hash)
        keys += got
        if len(got) < page:
            break
        start = got[-1]
    pairs: dict[bytes, bytes] = {}
    for i in range(0, len(keys), batch):
        for change_set in rpc("state_queryStorageAt", keys[i : i + batch], block_hash):
            for k, v in change_set["changes"]:
                if v is None:
                    raise ExportError(f"key {k} listed but has no value")
                pairs[unhex(k)] = unhex(v)
    if len(pairs) != len(set(keys)):
        raise ExportError(f"listed {len(keys)} keys but read {len(pairs)} values")
    return pairs


def write_pairs(path: str, header: dict, block_hash: str, pairs: dict[bytes, bytes]) -> None:
    doc = {"format": PAIRS_FORMAT, "block_hash": block_hash, "header": header,
           "pairs": [[h(k), h(v)] for k, v in sorted(pairs.items())]}
    with open(path, "wb") as f:
        f.write(canonical_json(doc))


def read_pairs(path: str) -> tuple[dict, str, dict[bytes, bytes]]:
    with open(path, "rb") as f:
        doc = json.load(f)
    if doc.get("format") != PAIRS_FORMAT:
        raise ExportError(f"{path}: not a {PAIRS_FORMAT} file")
    pairs = {unhex(k): unhex(v) for k, v in doc["pairs"]}
    if len(pairs) != len(doc["pairs"]):
        raise ExportError(f"{path}: duplicate keys")
    return doc["header"], doc["block_hash"], pairs


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    src = ap.add_mutually_exclusive_group(required=True)
    src.add_argument("--rpc", help="archive node JSON-RPC HTTP URL")
    src.add_argument("--pairs-in", help="re-export offline from a pairs file")
    ap.add_argument("--rpc-host", help="Host header to send (port-forwarded nodes)")
    sel = ap.add_mutually_exclusive_group()
    sel.add_argument("--block-hash", help="block to export (required for mainnet)")
    sel.add_argument("--height", type=int, help="block to export, by this node's canonical chain")
    ap.add_argument("--expect-genesis", default=MAINNET_GENESIS,
                    help="old genesis hash (default: Silt mainnet); 'any' to skip")
    ap.add_argument("--expect-height", type=int, help="fail unless the block has this number")
    ap.add_argument("--out", required=True, help="export.json to write")
    ap.add_argument("--pairs-out", help="also write every key and value (silt-v2-pairs/1)")
    args = ap.parse_args(argv)

    try:
        if args.rpc:
            rpc = Rpc(args.rpc, args.rpc_host)
            if args.block_hash:
                block_hash = args.block_hash
            elif args.height is not None:
                block_hash = rpc("chain_getBlockHash", args.height)
                if block_hash is None:
                    raise ExportError(f"node has no block at height {args.height}")
            else:
                raise ExportError("give --block-hash or --height")
            header = rpc("chain_getHeader", block_hash)
            if header is None:
                raise ExportError(f"node does not have block {block_hash}")
            pairs = fetch_pairs(rpc, block_hash)
        else:
            header, block_hash, pairs = read_pairs(args.pairs_in)
            if args.block_hash and args.block_hash != block_hash:
                raise ExportError(f"pairs file is for {block_hash}, not {args.block_hash}")
        if args.pairs_out:
            write_pairs(args.pairs_out, header, block_hash, pairs)
        export = build_export(
            header, block_hash, pairs,
            expect_genesis=None if args.expect_genesis == "any" else args.expect_genesis,
            expect_height=args.expect_height,
        )
    except (ExportError, ValueError, KeyError) as e:
        print(f"export FAILED: {e}", file=sys.stderr)
        return 1

    data = canonical_json(export)
    with open(args.out, "wb") as f:
        f.write(data)
    t = export["totals"]
    print(json.dumps({
        "export_sha256": sha256_hex(data),
        "block_number": export["source"]["block_number"],
        "block_hash": block_hash,
        "state_root": export["source"]["state_root"],
        "spec": f'{export["source"]["spec_name"]}/{export["source"]["spec_version"]}',
        "keys": export["source"]["key_count"],
        "accounts": len(export["accounts"]),
        "bonds": len(export["bonds"]),
        "supply_grains": t["supply"],
        "supply_silt": f'{int(t["supply"]) / GRAIN:,.9f}',
    }, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
