"""Unit tests for the v2 migration tools (V2-MIGRATION.md section 11). Standard library only:

    python3 -I -m unittest discover -s silt/migration/tests
"""

from __future__ import annotations

import copy
import json
import hashlib
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

import export as ex  # noqa: E402
import genesis as gen  # noqa: E402
from siltstate import (  # noqa: E402
    EMPTY_TRIE_ROOT,
    blake2_128,
    blake2_256,
    canonical_json,
    compact,
    edwards_decompresses,
    h,
    header_hash,
    old_account_id,
    rejects_legacy_public_keys,
    ristretto_decompresses,
    sha256_hex,
    ss58_decode,
    ss58_encode,
    storage_prefix,
    trie_root,
    twox64,
    twox128,
    unhex,
)

GRAIN = 10**9
GENESIS = bytes.fromhex(ex.MAINNET_GENESIS[2:])


def acct(i: int) -> bytes:
    return hashlib.sha256(b"acct" + bytes([i])).digest()


def mldsa_key(i: int) -> bytes:
    return (hashlib.sha256(b"key" + bytes([i])).digest() * 61)[:1952]


def b128(prefix: bytes, a: bytes) -> bytes:
    return prefix + blake2_128(a) + a


def t64(prefix: bytes, n: int) -> bytes:
    enc = n.to_bytes(4, "little")
    return prefix + twox64(enc) + enc


class OldState:
    """A synthetic old-chain state at height `n`, consistent with v47's invariant."""

    def __init__(self, n: int = 400_000, spec: int = 47):
        self.n = n
        self.pairs: dict[bytes, bytes] = {
            b":code": b"\0asm-old-runtime",
            ex.P_NUMBER: n.to_bytes(4, "little"),
            t64(ex.P_BLOCK_HASH, 0): GENESIS,
            ex.P_LAST_UPGRADE: compact(spec) + compact(7) + b"silt-pq",
            twox128("System") + twox128("ParentHash"): b"\1" * 32,
            twox128("Silt") + ex.STORAGE_VERSION: b"\0\0",
            storage_prefix("Silt", "Params"): b"\x01\x02",
        }
        self.free: dict[bytes, int] = {}
        self.immature: list[tuple[int, bytes, int]] = []
        self.bonds: dict[bytes, int] = {}
        self.burned = 0

    def finish(self, minted: int | None = None) -> tuple[dict, str, dict]:
        p = dict(self.pairs)
        for a, v in self.free.items():
            p[b128(ex.P_FREE, a)] = v.to_bytes(8, "little")
        for height, a, v in self.immature:
            p[t64(ex.P_IMMATURE, height)] = a + v.to_bytes(8, "little")
        for a, at in self.bonds.items():
            p[b128(ex.P_BONDED_AT, a)] = at.to_bytes(4, "little")
        if self.bonds:
            p[storage_prefix("ScpBondCustody", "ScpBondCustody")] = (len(self.bonds) * 10 * GRAIN).to_bytes(8, "little")
        if self.burned:
            p[storage_prefix("Silt", "NativeBurned")] = self.burned.to_bytes(8, "little")
        total = sum(self.free.values()) + sum(v for _, _, v in self.immature) + 10 * GRAIN * len(self.bonds) + self.burned
        if minted is None:
            minted = total
        p[storage_prefix("Silt", "PowIssued")] = minted.to_bytes(8, "little")
        p[storage_prefix("SiltTransactions", "NativeTotals")] = b"".join(
            x.to_bytes(8, "little") for x in (0, 0, sum(self.free.values()), 0, 0, sum(v for _, _, v in self.immature)))
        header = {"parentHash": h(b"\2" * 32), "number": hex(self.n), "stateRoot": h(trie_root(p, 1)),
                  "extrinsicsRoot": h(EMPTY_TRIE_ROOT), "digest": {"logs": []}}
        return header, h(header_hash(header)), p


def mainnet_like(n: int = 400_000) -> OldState:
    """Free + immature + bonds adding up to exactly supply_through(n)."""
    s = OldState(n)
    s.bonds = {acct(1): 300_100, acct(2): 350_000, acct(3): 399_999}
    s.immature = [(n - i, acct(4), 250_000_000) for i in range(100)]
    s.free = {acct(1): 5 * GRAIN, acct(2): 0, acct(5): 300}  # acct(5) is dust
    target = ex.supply_through(n, 47)
    s.free[acct(4)] = target - sum(s.free.values()) - 25 * GRAIN - 30 * GRAIN
    s.free = {a: v for a, v in s.free.items() if v}
    return s


def run_export(state: OldState, **kw) -> dict:
    header, block_hash, pairs = state.finish(**kw)
    return ex.build_export(header, block_hash, pairs, expect_genesis=ex.MAINNET_GENESIS, expect_height=None)


class Primitives(unittest.TestCase):
    def test_twox_and_prefixes(self):
        self.assertEqual(twox128("System").hex(), "26aa394eea5630e07c48ae0c9558cef7")
        self.assertEqual(storage_prefix("System", "Account").hex(),
                         "26aa394eea5630e07c48ae0c9558cef7b99d880ec681799c0cf30e8886371da9")
        # Observed on mainnet: the pallet storage-version key.
        self.assertEqual(ex.STORAGE_VERSION.hex(), "4e7b9012096b41c4eb3aaf947f6ea429")

    def test_ss58(self):
        alice = bytes.fromhex("d43593c715fdd31c61141abd04a99fd6822c8558854ccde39a5684e7a56da27d")
        self.assertEqual(ss58_encode(alice), "5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY")
        self.assertEqual(ss58_decode(ss58_encode(acct(9))), acct(9))

    def test_compact(self):
        for n, enc in [(0, "00"), (1, "04"), (63, "fc"), (64, "0101"), (16383, "fdff"),
                       (16384, "02000100"), (2**30, "0300000040")]:
            self.assertEqual(compact(n).hex(), enc)

    def test_old_account_id(self):
        pk = mldsa_key(1)
        want = hashlib.sha384(b"silt-ml-dsa-65-account-v9\0" + pk).digest()[:32]
        self.assertEqual(old_account_id(pk), want)

    def test_pot_account(self):
        self.assertEqual(gen.POT_ACCOUNT[:12], b"modlsilt/sts")
        self.assertEqual(len(gen.POT_ACCOUNT), 32)


class Trie(unittest.TestCase):
    def test_empty_root(self):
        self.assertEqual(trie_root({}, 1), blake2_256(b"\0"))

    def test_single_leaf_v0_v1(self):
        # A one-leaf trie: header 0x40|nibbles, partial key, compact-length value.
        k, v = b"\x01\x23", b"abc"
        node = bytes([0x40 | 4]) + b"\x01\x23" + compact(3) + v
        self.assertEqual(trie_root({k: v}, 0), blake2_256(node))
        self.assertEqual(trie_root({k: v}, 1), blake2_256(node))

    def test_hashed_value_only_in_v1(self):
        k, v = b"\x01", b"x" * 33
        self.assertNotEqual(trie_root({k: v}, 0), trie_root({k: v}, 1))
        leaf_v1 = bytes([0x20 | 2]) + b"\x01" + blake2_256(v)
        self.assertEqual(trie_root({k: v}, 1), blake2_256(leaf_v1))
        k32 = {k: b"y" * 32}
        self.assertEqual(trie_root(k32, 0), trie_root(k32, 1))

    def test_branch_with_value_and_order_independence(self):
        pairs = {b"\x12": b"a", b"\x12\x34": b"b", b"\x12\x35": b"c" * 40, b"\x99": b""}
        r = trie_root(pairs, 1)
        self.assertEqual(r, trie_root(list(reversed(sorted(pairs.items()))), 1))
        changed = dict(pairs)
        changed[b"\x12\x34"] = b"B"
        self.assertNotEqual(r, trie_root(changed, 1))

    def test_long_partial_key_header(self):
        # 64+ nibbles exercises the multi-byte size encoding.
        pairs = {bytes(40): b"v"}
        node = bytes([0x40 | 63, 80 - 63]) + bytes(40) + compact(1) + b"v"
        self.assertEqual(trie_root(pairs, 1), blake2_256(node))


class Export(unittest.TestCase):
    def test_mainnet_like_export(self):
        e = run_export(mainnet_like())
        self.assertEqual(e["totals"]["supply"], str(100_000 * GRAIN))
        self.assertEqual(e["totals"]["minted"], str(100_000 * GRAIN))
        self.assertEqual([b["account"] for b in e["bonds"]], sorted(h(acct(i)) for i in (1, 2, 3)))
        self.assertTrue(all(b["voting_key"] is None for b in e["bonds"]))
        a4 = next(a for a in e["accounts"] if a["account"] == h(acct(4)))
        self.assertEqual(a4["immature"], str(25 * GRAIN))
        self.assertEqual(e["totals"]["bond_custody"], str(30 * GRAIN))
        # Byte-identical when run twice.
        self.assertEqual(canonical_json(e), canonical_json(run_export(mainnet_like())))

    def test_voting_keys_effective_at_next_height(self):
        s = mainnet_like(400_010)
        k_now, k_later, k_cur = mldsa_key(1), mldsa_key(2), mldsa_key(3)
        # acct(1): scheduled for N+1 (in effect); acct(2): scheduled for N+5 with a current key.
        s.pairs[b128(ex.P_VOTING_CHANGE, acct(1))] = (400_011).to_bytes(4, "little") + compact(1952) + k_now
        s.pairs[b128(ex.P_VOTING_CHANGE, acct(2))] = (400_015).to_bytes(4, "little") + compact(1952) + k_later
        s.pairs[b128(ex.P_CURRENT_KEY, acct(2))] = compact(1952) + k_cur
        for k, owner in ((k_now, acct(1)), (k_later, acct(2)), (k_cur, acct(2))):
            s.pairs[b128(ex.P_VOTING_OWNER, old_account_id(k))] = owner
        e = run_export(s)
        keys = {b["account"]: (b["voting_key"], b["voting_key_source"]) for b in e["bonds"]}
        self.assertEqual(keys[h(acct(1))], (h(k_now), "scheduled"))
        self.assertEqual(keys[h(acct(2))], (h(k_cur), "current"))
        self.assertEqual(keys[h(acct(3))], (None, None))

    def test_voting_key_must_be_bound_to_owner(self):
        s = mainnet_like()
        s.pairs[b128(ex.P_CURRENT_KEY, acct(1))] = compact(1952) + mldsa_key(1)
        with self.assertRaisesRegex(ex.ExportError, "not bound"):
            run_export(s)

    def test_burned_silt_is_minted_but_not_supply(self):
        s = mainnet_like()
        s.free[acct(4)] -= 7
        s.burned = 7
        e = run_export(s)
        self.assertEqual(e["totals"]["minted"], str(100_000 * GRAIN))
        self.assertEqual(e["totals"]["supply"], str(100_000 * GRAIN - 7))

    def test_refusals(self):
        cases = {
            "unknown state key": lambda p: p.__setitem__(b"\x55" * 40, b"\1"),
            "no v2 rule": lambda p: p.__setitem__(b128(storage_prefix("Silt", "Bonds"), acct(1)), (5).to_bytes(8, "little")),
            "child storage": lambda p: p.__setitem__(b":child_storage:default:x", b"\1"),
        }
        for why, mutate in cases.items():
            header, block_hash, pairs = mainnet_like().finish()
            mutate(pairs)
            header["stateRoot"] = h(trie_root(pairs, 1))
            with self.subTest(why), self.assertRaisesRegex(ex.ExportError, why):
                ex.build_export(header, h(header_hash(header)), pairs, expect_genesis=None, expect_height=None)

    def test_zero_valued_refused_item_is_allowed(self):
        header, _, pairs = mainnet_like().finish()
        pairs[storage_prefix("ScpUnassigned", "ScpUnassigned")] = bytes(8)
        header["stateRoot"] = h(trie_root(pairs, 1))
        e = ex.build_export(header, h(header_hash(header)), pairs, expect_genesis=None, expect_height=None)
        self.assertEqual(e["dropped"]["ScpUnassigned::ScpUnassigned (zero)"], 1)

    def test_tampered_or_incomplete_state(self):
        header, block_hash, pairs = mainnet_like().finish()
        missing = dict(pairs)
        missing.pop(b128(ex.P_FREE, acct(5)))
        with self.assertRaisesRegex(ex.ExportError, "trie root"):
            ex.build_export(header, block_hash, missing, expect_genesis=None, expect_height=None)
        with self.assertRaisesRegex(ex.ExportError, "header does not hash"):
            ex.build_export(header, h(b"\7" * 32), pairs, expect_genesis=None, expect_height=None)

    def test_wrong_genesis_or_height(self):
        header, block_hash, pairs = mainnet_like().finish()
        with self.assertRaisesRegex(ex.ExportError, "old genesis"):
            ex.build_export(header, block_hash, pairs, expect_genesis=h(b"\1" * 32), expect_height=None)
        with self.assertRaisesRegex(ex.ExportError, "expected 400001"):
            ex.build_export(header, block_hash, pairs, expect_genesis=None, expect_height=400_001)

    def test_conservation_to_the_grain(self):
        with self.assertRaisesRegex(ex.ExportError, "conservation"):
            run_export(mainnet_like(), minted=100_000 * GRAIN + 1)
        s = mainnet_like()
        s.free[acct(4)] += 1  # minted follows, so supply_through(N) is off by one grain
        with self.assertRaisesRegex(ex.ExportError, "supply_through"):
            run_export(s)
        header, _, pairs = mainnet_like().finish()
        pairs[storage_prefix("ScpBondCustody", "ScpBondCustody")] = (20 * GRAIN).to_bytes(8, "little")
        header["stateRoot"] = h(trie_root(pairs, 1))
        with self.assertRaisesRegex(ex.ExportError, "bond custody"):
            ex.build_export(header, h(header_hash(header)), pairs, expect_genesis=None, expect_height=None)

    def test_supply_after_400000_follows_v47(self):
        self.assertEqual(ex.supply_through(400_000, 47), 100_000 * GRAIN)
        self.assertEqual(ex.supply_through(450_000, 47), 100_000 * GRAIN)
        with self.assertRaises(ex.ExportError):
            ex.supply_through(450_000, 46)

    def test_every_v47_item_is_classified_once(self):
        self.assertEqual(sum(len(v) for v in ex._CLASSES.values()), len(ex.ITEMS))
        self.assertGreaterEqual(len(ex.ITEMS), 180)


def params_for(e: dict, **over) -> dict:
    p = {
        "format": gen.PARAMS_FORMAT, "network": "rehearsal", "id": "silt-v2-rehearsal-test",
        "name": "t", "protocol_id": "t", "boot_nodes": [],
        "expect": {"old_genesis": e["source"]["genesis_hash"], "block_number": e["source"]["block_number"]},
        "sudo": None, "ed_sponsor": h(acct(4)),
        "seats": {f: 1 for f in gen.SEAT_PARAM_FIELDS},
        "validator": {"stash": h(acct(4)), "session_key": h(mldsa_key(1))},
    }
    p.update(over)
    return p


class Genesis(unittest.TestCase):
    def setUp(self):
        self.e = run_export(mainnet_like())
        self.sha = sha256_hex(canonical_json(self.e))

    def test_plan_balances_dust_sponsor_validator(self):
        plan = gen.plan_genesis(self.e, params_for(self.e))
        b = plan["balances"]
        self.assertEqual(sum(b.values()), 100_000 * GRAIN)
        # Bonds are returned to the owners' free balances; immature rewards matured.
        self.assertEqual(b[h(acct(1))], 15 * GRAIN)
        self.assertEqual(b[h(acct(2))], 10 * GRAIN)
        # acct(5) held 300 grains, below ED: it goes to the reward pot, and the sponsor tops
        # the reward pot up to ED.
        self.assertNotIn(h(acct(5)), b)
        self.assertEqual(plan["dust"], [{"account": h(acct(5)), "grains": 300}])
        self.assertEqual(b[h(gen.POT_ACCOUNT)], 500)
        sponsored = {x["to"]: x["grains"] for x in plan["sponsored"]}
        self.assertEqual(sponsored, {h(gen.POT_ACCOUNT): 200})
        v = plan["validator"]
        self.assertEqual((v["stash"], v["self_stake"]), (h(acct(4)), 1_000 * GRAIN))
        self.assertTrue(v["legacy_account"])

    def test_session_key_is_the_consensus_key_hash(self):
        # ConsensusKey::key_hash = blake2_256(scheme 0 || public).
        self.assertEqual(gen.key_hash(mldsa_key(1)), h(blake2_256(b"\0" + mldsa_key(1))))

    def test_validator_needs_the_self_stake(self):
        with self.assertRaisesRegex(gen.GenesisError, "self-stake"):
            gen.plan_genesis(self.e, params_for(self.e, validator={"stash": h(acct(1)), "session_key": h(mldsa_key(1))}))
        with self.assertRaisesRegex(gen.GenesisError, "self-stake"):
            gen.plan_genesis(self.e, params_for(self.e, validator={"stash": h(acct(9)), "session_key": h(mldsa_key(1))}))

    def test_placeholders_are_refused(self):
        for over, why in (
            ({"validator": {"stash": h(acct(4)), "session_key": "REPLACE-WITH-KEY"}}, "placeholder"),
            ({"validator": {"stash": "REPLACE-WITH-STASH", "session_key": h(mldsa_key(1))}}, "placeholder"),
            ({"sudo": {"multisig": {"threshold": 2, "signatories": ["REPLACE-A", "REPLACE-B"]}}}, "placeholder"),
            ({"validator": {"stash": h(acct(4)), "session_key": h(mldsa_key(1))[:100]}}, "1952-byte"),
            ({"validator": {"stash": h(acct(4))}}, "stash, session_key"),
        ):
            with self.subTest(why), self.assertRaisesRegex(gen.GenesisError, why):
                gen.check_params(params_for(self.e, **over), self.e, self.sha)

    def test_boot_nodes_need_a_peer_id_and_no_bittensor_host(self):
        good = "/dns/boot.example.org/tcp/30333/p2p/12D3KooWSueCPH3puP2PcvqPJdNaDNF3jMZjtJtDiSy35pWrbt5h"
        gen.check_params(params_for(self.e, boot_nodes=[good]), self.e, self.sha)
        for nodes, why in (
            (["/dns/bootnode.finney.chain.opentensor.ai/tcp/30333/ws/p2p/12D3KooWRwbMb85RWnT8DSXSYMWQtuDwh4LJzndoRrTDotTR5gDC"], "Bittensor host"),
            (["/ip4/203.0.113.7/tcp/30333/p2p/12D3KooWPM4mLcKJGtyVtkggqdG84zWrd7Rij6PGQDoijh1X86Vr"], "Bittensor boot node"),
            (["/dns/boot.example.org/tcp/30333"], "peer id"),
            (["boot.example.org:30333"], "multiaddr"),
            ("/dns/x", "list"),
        ):
            with self.subTest(why), self.assertRaisesRegex(gen.GenesisError, why):
                gen.check_params(params_for(self.e, boot_nodes=nodes), self.e, self.sha)

    def test_testnet_transfers(self):
        # The target is a post-quantum-looking account (no classical key can sign for it), as
        # genesis requires for testnet roles (NPOS.md 6.6).
        target = next(a for a in (hashlib.sha256(bytes([i])).digest() for i in range(64))
                      if rejects_legacy_public_keys(a))
        to = ss58_encode(target)
        p = params_for(self.e, network="testnet", id="silt-testnet",
                       validator={"stash": to, "session_key": h(mldsa_key(1))},
                       testnet_transfers=[{"from": h(acct(4)), "to": to, "grains": 2_000 * GRAIN}])
        gen.check_params(p, self.e, self.sha)
        plan = gen.plan_genesis(self.e, p)
        self.assertEqual(plan["balances"][h(target)], 2_000 * GRAIN)
        self.assertEqual(sum(plan["balances"].values()), 100_000 * GRAIN)
        self.assertFalse(plan["validator"]["legacy_account"])
        with self.assertRaisesRegex(gen.GenesisError, "silt-testnet"):
            gen.check_params(p | {"id": "silt-v2-rehearsal-x"}, self.e, self.sha)

    def test_testnet_legacy_account_gets_the_v1_record_and_moved_silt(self):
        # A v1 account that was not on the old testnet (W3's Silt Wallet 3 to 4 test): it is a
        # legacy account like every migrated one, funded by a transfer, and the supply is exact.
        target = next(a for a in (hashlib.sha256(bytes([i])).digest() for i in range(64))
                      if rejects_legacy_public_keys(a))
        v1 = acct(77)
        p = params_for(self.e, network="testnet", id="silt-testnet",
                       validator={"stash": ss58_encode(target), "session_key": h(mldsa_key(1))},
                       testnet_legacy_accounts=[ss58_encode(v1)],
                       testnet_transfers=[{"from": h(acct(4)), "to": h(target), "grains": 2_000 * GRAIN},
                                          {"from": h(acct(4)), "to": h(v1), "grains": 100 * GRAIN}])
        gen.check_params(p, self.e, self.sha)
        plan = gen.plan_genesis(self.e, p)
        self.assertIn(h(v1), plan["legacy_accounts"])
        self.assertEqual(plan["balances"][h(v1)], 100 * GRAIN)
        self.assertEqual(sum(plan["balances"].values()), 100_000 * GRAIN)
        patch = gen.make_patch(self.e, p, plan)
        self.assertIn(ss58_encode(v1), patch["hashedAccounts"]["legacyAccounts"])

    def test_mainnet_guards(self):
        stewards = [ss58_encode(acct(i)) for i in (11, 12, 13)]
        seats = {f: 1 for f in gen.SEAT_PARAM_FIELDS} | {"epochLength": 4_800}
        boot = ["/dns4/boot.example.org/tcp/30333/p2p/12D3KooWSueCPH3puP2PcvqPJdNaDNF3jMZjtJtDiSy35pWrbt5h"]
        use_boot_list(self, boot)
        base = params_for(self.e, network="mainnet", id="silt-mainnet-v2", runtime_code_sha256="00" * 32,
                          sudo={"multisig": {"threshold": 2, "signatories": stewards}}, seats=seats,
                          boot_nodes=boot, drand_round=gen.drand_round_now() - 100)
        base["expect"] |= {"block_hash": self.e["source"]["block_hash"], "export_sha256": self.sha}
        gen.check_params(base, self.e, self.sha)
        for over, why in (
            ({"testnet_transfers": [{"from": h(acct(4)), "to": h(acct(1)), "grains": 1}]}, "testnet_transfers"),
            ({"testnet_legacy_accounts": [h(acct(1))]}, "testnet_legacy_accounts"),
            ({"id": "silt-v2-rehearsal-x"}, "silt-mainnet-v2"),
            ({"runtime_code_sha256": None}, "runtime_code_sha256"),
            ({"sudo": None}, "2-of-3"),
            ({"sudo": stewards[0]}, "2-of-3"),
            ({"sudo": {"multisig": {"threshold": 3, "signatories": stewards}}}, "2-of-3"),
            ({"sudo": {"multisig": {"threshold": 2, "signatories": stewards[:2]}}}, "2-of-3"),
            ({"seats": seats | {"epochLength": 1_200}}, "4800 slots"),
            ({"seats": seats | {"emergencyKey": h(mldsa_key(9))}}, "unknown"),
            ({"boot_nodes": []}, "list the boot nodes"),
            ({"drand_round": None}, "must pin drand_round"),
        ):
            with self.subTest(why), self.assertRaisesRegex(gen.GenesisError, why):
                gen.check_params(base | over, self.e, self.sha)
        wrong = copy.deepcopy(base)
        wrong["expect"]["export_sha256"] = "11" * 32
        with self.assertRaisesRegex(gen.GenesisError, "export_sha256"):
            gen.check_params(wrong, self.e, self.sha)

    def test_public_dev_keys_are_refused_on_mainnet_and_testnet(self):
        # G-M2: dev accounts and dev seat keys are public; they must never get a role.
        dev_accounts, dev_seats = gen.public_dev_keys()
        self.assertIn(h(ss58_decode("5DG1LcPnLdeyj9gxZCjJ2jry97vFEXru152QffKfmRoTMJD2")), dev_accounts)  # //Alice
        # R-M3: every dev seat name in the repo (Node1..6-Seat1..4, //Emergency, //Test*, ...).
        self.assertEqual(len(dev_seats), 314)
        self.assertIn(h(ss58_decode("5E4QMvMigJV8hUe8kGsexn7mVfrteGBDoWVxurom3N3E3SBB")), dev_accounts)  # //Four
        from siltstate import rejects_legacy_public_keys
        off = [a for a in (hashlib.sha256(bytes([i])).digest() for i in range(64))
               if rejects_legacy_public_keys(a)][:3]
        alice = ss58_decode("5DG1LcPnLdeyj9gxZCjJ2jry97vFEXru152QffKfmRoTMJD2")
        stewards = [ss58_encode(a) for a in off[:2]] + [ss58_encode(alice)]
        p = params_for(self.e, network="mainnet", sudo={"multisig": {"threshold": 2, "signatories": stewards}})
        with self.assertRaisesRegex(gen.GenesisError, "public dev account"):
            gen.plan_genesis(self.e, p)
        # A dev seat key as the validator key (patched in: the test key stands for one).
        real = gen.public_dev_keys
        gen.public_dev_keys = lambda: (set(), {gen.key_hash(mldsa_key(1))})
        try:
            p = params_for(self.e, network="mainnet",
                           sudo={"multisig": {"threshold": 2, "signatories": [ss58_encode(a) for a in off]}})
            with self.assertRaisesRegex(gen.GenesisError, "dev seat key"):
                gen.plan_genesis(self.e, p)
        finally:
            gen.public_dev_keys = real
        # R-M3: rehearsal chains are checked too.
        p = params_for(self.e, sudo={"multisig": {"threshold": 2, "signatories": stewards}})
        self.assertEqual(p["network"], "rehearsal")
        with self.assertRaisesRegex(gen.GenesisError, "public dev account"):
            gen.plan_genesis(self.e, p)
        # Stewards and the stash must be distinct.
        p = params_for(self.e, network="mainnet",
                       sudo={"multisig": {"threshold": 2, "signatories": [ss58_encode(off[0])] * 2 + [ss58_encode(off[1])]}})
        with self.assertRaisesRegex(gen.GenesisError, "distinct"):
            gen.plan_genesis(self.e, p)

    def test_mainnet_stewards_must_be_post_quantum(self):
        from siltstate import rejects_legacy_public_keys
        off = [a for a in (hashlib.sha256(bytes([i])).digest() for i in range(64))
               if rejects_legacy_public_keys(a)][:3]
        legacy = acct(1)  # a v1 account: protected by its legacy record even if on-curve
        p = params_for(self.e, network="mainnet",
                       sudo={"multisig": {"threshold": 2, "signatories": [ss58_encode(a) for a in off]}})
        gen.plan_genesis(self.e, p)
        p["sudo"]["multisig"]["signatories"][2] = ss58_encode(legacy)
        gen.plan_genesis(self.e, p)
        p["sudo"]["multisig"]["signatories"][2] = ss58_encode(bytes(32))  # a curve point
        with self.assertRaisesRegex(gen.GenesisError, "classical key"):
            gen.plan_genesis(self.e, p)

    def test_mainnet_template_is_refused_until_filled_in(self):
        import json
        path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "params", "silt-mainnet-v2.params.json")
        with open(path) as f:
            m = json.load(f)
        m["expect"] = {"old_genesis": self.e["source"]["genesis_hash"], "block_number": 400_000,
                       "block_hash": self.e["source"]["block_hash"], "export_sha256": self.sha}
        m["runtime_code_sha256"] = "00" * 32
        with self.assertRaisesRegex(gen.GenesisError, "placeholder"):
            gen.check_params(m, self.e, self.sha)
        self.assertEqual(m["validator"]["session_key"], "REPLACE-WITH-LEE-VALIDATOR-ML-DSA-65-PUBLIC-KEY")

    def test_rc14_genesis_sets_no_hard_limited_item(self):
        # rc14: no subnet at genesis, and no approved value may set the hard-limited items
        # (UIDs per subnet, epochs a block, mechanisms); the runtime defaults are the limits.
        p = params_for(self.e)
        patch = gen.make_patch(self.e, p, gen.plan_genesis(self.e, p))
        self.assertFalse({"maxAllowedUids", "maxEpochsPerBlock", "maxMechanismCount"} & set(patch["subtensorModule"]))
        names = {name for name, _, _ in gen.approved_writes()}
        for item in ("MaxAllowedUids", "MaxEpochsPerBlock", "MaxMechanismCount", "MechanismCountCurrent"):
            self.assertNotIn(f"SubtensorModule::{item}", names)
            entry = {"pallet": "SubtensorModule", "item": item, "type": "u8", "value": 16, "approved": "test"}
            with self.assertRaisesRegex(gen.GenesisError, "hard limit"):
                gen.approved_writes([entry])

    def test_rc14_genesis_sets_no_pow_registration(self):
        # rc14 (Lee, Dec 15): proof-of-work registration is not part of Silt. No patch key or
        # approved value turns it on, and there is no faucet account or endowment.
        p = params_for(self.e)
        patch = gen.make_patch(self.e, p, gen.plan_genesis(self.e, p))
        text = json.dumps(patch).lower()
        self.assertNotIn("pow", text)
        self.assertNotIn("faucet", text)
        names = {name for name, _, _ in gen.approved_writes()}
        for item in ("NetworkPowRegistrationAllowed", "LastPowRegistrationBlock"):
            self.assertNotIn(f"SubtensorModule::{item}", names)
            entry = {"pallet": "SubtensorModule", "item": item, "type": "bool", "value": True, "approved": "test"}
            with self.assertRaisesRegex(gen.GenesisError, "proof-of-work"):
                gen.approved_writes([entry])
        with open(gen.__file__) as f:
            self.assertNotIn("faucet", f.read().lower())

    def test_rc14_last_runtime_upgrade_is_stamped_from_the_code(self):
        # rc14 (W7): LastRuntimeUpgrade comes from the :code WASM's own runtime_version, so block 1
        # of the new chain runs no on_runtime_upgrade, whatever runtime the node built genesis with.
        def section(name: bytes, payload: bytes) -> bytes:
            body = bytes([len(name)]) + name + payload
            return b"\x00" + bytes([len(body)]) + body
        version = (bytes([14 << 2]) + b"node-subtensor") * 2 + (1).to_bytes(4, "little") + (508).to_bytes(4, "little")
        wasm = b"\0asm\x01\x00\x00\x00" + section(b"other", b"x") + section(b"runtime_version", version)
        self.assertEqual(gen.code_version(wasm), ("node-subtensor", 508))
        lru = gen.last_runtime_upgrade(wasm)
        self.assertEqual(lru, bytes.fromhex("f107") + bytes([14 << 2]) + b"node-subtensor")
        top = {gen.h(gen.LAST_RUNTIME_UPGRADE_KEY): "0xe907386e6f64652d73756274656e736f72"}  # 506
        gen.stamp_last_runtime_upgrade(top, wasm)
        self.assertEqual(top[gen.h(gen.LAST_RUNTIME_UPGRADE_KEY)], gen.h(lru))
        with self.assertRaisesRegex(gen.GenesisError, "runtime_version"):
            gen.code_version(b"\0asm\x01\x00\x00\x00")
        # The released runtimes, when given: SILT_RUNTIME_WASMS="path=spec_version,..."
        for item in filter(None, os.environ.get("SILT_RUNTIME_WASMS", "").split(",")):
            path, want = item.rsplit("=", 1)
            with open(path, "rb") as f:
                code = f.read()
            self.assertEqual(gen.code_version(code), ("node-subtensor", int(want)), path)
            print(f"{os.path.basename(path)}: LastRuntimeUpgrade 0x{gen.last_runtime_upgrade(code).hex()}")

    def _runtime_wasm_build(self, params: dict, code: bytes) -> None:
        import tempfile

        class NoNode:
            def build_spec(self, *_):
                raise AssertionError("the node must not run before the runtime is checked")

        with tempfile.TemporaryDirectory() as d:
            paths = {n: os.path.join(d, n) for n in ("export.json", "params.json", "runtime.wasm")}
            for name, data in (("export.json", gen.canonical_json(self.e)),
                               ("params.json", json.dumps(params).encode()), ("runtime.wasm", code)):
                with open(paths[name], "wb") as f:
                    f.write(data)
            gen.build(paths["export.json"], paths["params.json"], NoNode(), os.path.join(d, "out"),
                      paths["runtime.wasm"])

    def test_rc14_runtime_wasm_needs_its_pinned_sha256(self):
        # --runtime-wasm (launch day on an older node): the runtime's sha256 must be pinned in the
        # params, and a different runtime is refused before the node runs.
        code = b"\0asm\x01\x00\x00\x00"
        with self.assertRaisesRegex(gen.GenesisError, "needs params.runtime_code_sha256"):
            self._runtime_wasm_build(params_for(self.e), code)
        with self.assertRaisesRegex(gen.GenesisError, "!= params.runtime_code_sha256"):
            self._runtime_wasm_build(params_for(self.e, runtime_code_sha256="00" * 32), code)

    def test_rc14_runtime_wasm_rebuilds_the_rehearsal_genesis(self):
        # With a real node: SILT_GENESIS_REHEARSAL="export|params|node|docker image|runtime wasm|
        # reference raw spec". The rebuild must be byte-identical to the reference (Dec 16:
        # rc14 400562c2e, 508 runtime ed64b67e..., genesis 0x35c63246...0c87, rc12 a420 node).
        spec = os.environ.get("SILT_GENESIS_REHEARSAL")
        if not spec:
            self.skipTest("SILT_GENESIS_REHEARSAL not set")
        import tempfile
        export, params, node, image, wasm, reference = spec.split("|")
        with tempfile.TemporaryDirectory() as d:
            report = gen.build(export, params, gen.Node(node, image or None), d, wasm)
            with open(os.path.join(d, os.path.basename(reference)), "rb") as a, open(reference, "rb") as b:
                self.assertEqual(a.read(), b.read(), "raw spec differs from the reference")
        print(f"rebuilt genesis {report['genesis_hash']}, runtime {report['runtime_version']}")

    def test_rc14_max_validators_is_the_election_target_bound(self):
        # rc14 (Lee, Dec 15): staking refuses every election with more validators than the
        # runtime's target bound (npos::MaxElectableTargets = 200), so genesis allows no more.
        p = params_for(self.e)
        patch = gen.make_patch(self.e, p, gen.plan_genesis(self.e, p))
        self.assertEqual(patch["staking"]["maxValidatorCount"], 200)

    def test_patch_and_predecessor(self):
        p = params_for(self.e)
        plan = gen.plan_genesis(self.e, p)
        patch = gen.make_patch(self.e, p, plan)
        self.assertEqual(patch["subtensorModule"]["siltHeightOffset"], 400_000)
        self.assertEqual(patch["subtensorModule"]["balancesIssuance"], 100_000 * GRAIN)
        self.assertEqual(patch["subtensorModule"]["subnetRegistrationStartBlock"], 0)
        # rc11 (Lee, Dec 11): every v2 genesis writes the 1 SILT registration floor.
        self.assertEqual(patch["subtensorModule"]["networkBurnFloor"], 1_000_000_000)
        stash = ss58_encode(acct(4))
        self.assertEqual(patch["seats"]["initialSeats"], [{"owner": stash, "key": h(mldsa_key(1))}])
        self.assertEqual(patch["seats"]["guaranteedValidator"], stash)
        self.assertNotIn("foundingSeats", patch["seats"])
        self.assertEqual(patch["staking"]["stakers"], [[stash, stash, 1_000 * GRAIN, "Validator"]])
        self.assertEqual((patch["staking"]["validatorCount"], patch["staking"]["minValidatorBond"]),
                         (1, 1_000 * GRAIN))
        self.assertEqual(patch["session"]["keys"], [[stash, stash, {"silt": gen.key_hash(mldsa_key(1))}]])
        self.assertNotIn("autoBuy", patch)  # auto-buy was removed (silt/AUTOBUY-REMOVAL.md)
        rec = gen.predecessor_record(self.e, self.sha, "ab" * 32)
        self.assertEqual(len(rec), 1 + 32 + 4 + 32 * 4)
        d = gen.decode_predecessor(rec)
        self.assertEqual((d["height"], d["export_sha256"], d["params_sha256"]), (400_000, self.sha, "ab" * 32))

    def test_sudo_multisig_is_the_safe_derivation(self):
        # Rust vector (primitives/hashed/src/safe.rs): signatories [1;32], [2;32], threshold 2.
        want = bytes([9, 7, 213, 191, 80, 128, 124, 208, 208, 94, 116, 191, 227, 235, 104, 111, 220,
                      52, 73, 131, 169, 51, 175, 198, 222, 255, 91, 174, 139, 116, 76, 234])
        sigs = [ss58_encode(bytes([2]) * 32), ss58_encode(bytes([1]) * 32)]  # any order
        plan = gen.sudo_plan({"multisig": {"threshold": 2, "signatories": sigs}})
        self.assertEqual(ss58_decode(plan["account"]), want)
        self.assertTrue(rejects_legacy_public_keys(want))
        self.assertEqual(plan["remove_by_block"], 90 * 28_800)
        self.assertEqual(gen.sudo_plan(None), None)
        for bad in ({"multisig": {"threshold": 3, "signatories": sigs}},
                    {"multisig": {"threshold": 1, "signatories": sigs[:1]}},
                    {"multisig": {"threshold": 2, "signatories": [sigs[0], sigs[0]]}},
                    {"multisig": {"threshold": 2}}, {"other": 1}):
            with self.subTest(bad), self.assertRaises((gen.GenesisError, ValueError)):
                gen.sudo_plan(bad)
        # The patch uses the derived account.
        p = params_for(self.e, sudo={"multisig": {"threshold": 2, "signatories": sigs}})
        patch = gen.make_patch(self.e, p, gen.plan_genesis(self.e, p))
        self.assertEqual(patch["sudo"]["key"], plan["account"])

    def test_curve_checks(self):
        self.assertTrue(edwards_decompresses(bytes(32)))
        self.assertTrue(ristretto_decompresses(bytes(32)))
        basepoint = bytes.fromhex("e2f2ae0a6abc4e71a884a961c500515f58e30b6aa582dd8db6a65945e08d2d76")
        self.assertTrue(ristretto_decompresses(basepoint))
        self.assertFalse(ristretto_decompresses(bytes([1]) + bytes(31)))  # negative s
        self.assertFalse(ristretto_decompresses(b"\xff" * 32))  # non-canonical

    def test_legacy_accounts(self):
        p = params_for(self.e)
        plan = gen.plan_genesis(self.e, p)
        # Every old account (dust acct(5) included, the pots excluded) is a legacy account.
        self.assertEqual(plan["legacy_accounts"], sorted(h(acct(i)) for i in (1, 2, 3, 4, 5)))
        patch = gen.make_patch(self.e, p, plan)
        self.assertEqual(patch["hashedAccounts"]["legacyAccounts"],
                         [ss58_encode(acct_hex) for acct_hex in map(unhex, plan["legacy_accounts"])])

    def test_chill_threshold_key(self):
        self.assertEqual(gen.CHILL_THRESHOLD_KEY, twox128(b"Staking") + twox128(b"ChillThreshold"))

    def test_hashed_accounts_switch_key(self):
        # Without this switch the runtime refuses every legacy signature (BadProof),
        # so the builder writes it whenever there are legacy accounts.
        self.assertEqual(gen.HASHED_ACCOUNTS_ENABLED_KEY,
                         twox128(b"AdminUtils") + twox128(b"HashedAccountsEnabled"))

    def test_genesis_hash_of_raw(self):
        top = {"0x3a636f6465": "0x00", h(gen.PREDECESSOR_KEY): "0x01"}
        raw = {"genesis": {"raw": {"top": top, "childrenDefault": {}}}}
        root = trie_root({b":code": b"\0", gen.PREDECESSOR_KEY: b"\1"}, 1)
        want = blake2_256(bytes(32) + b"\0" + root + EMPTY_TRIE_ROOT + b"\0")
        self.assertEqual(gen.genesis_hash_of(raw), h(want))


class VerifyStateDiff(unittest.TestCase):
    def test_every_key_and_value_is_compared(self):
        # R-M2: a redirected payee or session key keeps its storage key; only the value moves.
        import verify_v2
        rebuilt = {b"a": b"1", b"payee": b"stash", b":heappages": b"\x08"}
        chain = dict(rebuilt)
        self.assertEqual(verify_v2.state_diff(list(chain), chain.get, rebuilt), [])
        chain[b"payee"] = b"thief"
        self.assertEqual(verify_v2.state_diff(list(chain), chain.get, rebuilt), [h(b"payee")])
        chain = dict(rebuilt) | {b"extra": b"x"}
        self.assertEqual(verify_v2.state_diff(list(chain), chain.get, rebuilt), [h(b"extra")])
        del chain[b"a"]
        self.assertEqual(sorted(verify_v2.state_diff(list(chain), chain.get, rebuilt)), sorted([h(b"a"), h(b"extra")]))


    def test_spec_fields_outside_the_genesis_hash_are_checked(self):
        import verify_v2
        boot = "/dns/boot.example.org/tcp/30333/p2p/12D3KooWSueCPH3puP2PcvqPJdNaDNF3jMZjtJtDiSy35pWrbt5h"
        params = {"protocol_id": "silt-testnet", "boot_nodes": [boot]}
        good = {"telemetryEndpoints": None, "protocolId": "silt-testnet", "bootNodes": [boot]}
        self.assertEqual(verify_v2.spec_fields_problems(good, params), [])
        self.assertEqual(len(verify_v2.spec_fields_problems(good | {"telemetryEndpoints": [["wss://t", 0]]}, params)), 1)
        self.assertEqual(len(verify_v2.spec_fields_problems(good | {"protocolId": "bittensor"}, params)), 1)
        self.assertTrue(verify_v2.spec_fields_problems(good | {"bootNodes": ["/dns/bootnode.finney.chain.opentensor.ai/tcp/30333/p2p/12D3KooWX"]}, params))


# Placeholder boot nodes in W6's format (a DNS name -> silt-observer, a fixed node key). The
# real multiaddrs replace these in genesis.MAINNET_BOOT_NODES and the mainnet params by Dec 17.
BOOT_A = "/dns4/boot-a.example.org/tcp/30333/p2p/12D3KooWSueCPH3puP2PcvqPJdNaDNF3jMZjtJtDiSy35pWrbt5h"
BOOT_B = "/dns4/boot-b.example.org/tcp/30333/p2p/12D3KooWPueCPH3puP2PcvqPJdNaDNF3jMZjtJtDiSy35pWrbt5h"
BOOT1 = "/dns4/boot1.siltnetwork.org/tcp/30333/p2p/12D3KooWEifqScBC1LbHKd1B2Hiyxnno6Gu6EnUwL3nG22w16Yvv"


def use_boot_list(tc: unittest.TestCase, nodes: list[str]) -> None:
    """Stand in `nodes` as the approved mainnet boot nodes (and their hosts) for one test."""
    import verify_v2
    for mod, name in ((gen, "MAINNET_BOOT_NODES"), (verify_v2, "MAINNET_BOOT_NODES"), (gen, "MAINNET_BOOT_HOSTS")):
        tc.addCleanup(setattr, mod, name, getattr(mod, name))
    gen.MAINNET_BOOT_NODES = verify_v2.MAINNET_BOOT_NODES = list(nodes)
    gen.MAINNET_BOOT_HOSTS = tuple(n.split("/")[2] for n in nodes)

# Rust storage value types per approved-value type.
RUST_TYPES = {"u8": {"u8"}, "u16": {"u16"}, "u32": {"u32"}, "u64": {"u64"}, "u128": {"u128", "TaoBalance"},
              "bool": {"bool"}, "peru16": {"PerU16"}, "perbill": {"Perbill"}, "percent": {"Percent"}}


def storage_value_source_problems(entries: list[dict]) -> list[str]:
    """Each approved SubtensorModule entry names a StorageValue the pallet declares, with the
    Rust type its value type encodes. A misspelt item would write a key the runtime never reads."""
    import re
    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..")
    with open(os.path.join(root, "pallets", "subtensor", "src", "lib.rs")) as f:
        src = f.read()
    decl = {m.group(1): m.group(2).strip() for m in re.finditer(
        r"pub type (\w+)(?:<[^>]*>)?\s*=\s*StorageValue<\s*_\s*,\s*([^,]+?)\s*,", src)}
    out = []
    for e in entries:
        if e["pallet"] != "SubtensorModule":
            out.append(f"{e['pallet']}::{e['item']}: no source check for this pallet; add one")
        elif e["item"] not in decl:
            out.append(f"SubtensorModule::{e['item']} is not a StorageValue in pallets/subtensor")
        elif decl[e["item"]] not in RUST_TYPES[e["type"]]:
            out.append(f"SubtensorModule::{e['item']} is {decl[e['item']]}, not {e['type']}")
    return out


class GenesisValues(unittest.TestCase):
    """W19: the values Lee approves for genesis, boot nodes, closed features, open registration."""

    SAMPLE = [{"pallet": "SubtensorModule", "item": "StakeThreshold", "type": "u64", "value": 1_000 * GRAIN,
               "approved": "test only"},
              {"pallet": "SubtensorModule", "item": "MaxDelegateTake", "type": "peru16", "value": 11_796,
               "approved": "test only"}]

    def with_table(self, table):
        real = gen.APPROVED_GENESIS_VALUES
        gen.APPROVED_GENESIS_VALUES = table
        self.addCleanup(setattr, gen, "APPROVED_GENESIS_VALUES", real)

    def test_scale_encode(self):
        self.assertEqual(gen.scale_encode("u64", 1), b"\x01" + bytes(7))
        self.assertEqual(gen.scale_encode("u16", 0x1234), b"\x34\x12")
        self.assertEqual(gen.scale_encode("bool", True), b"\x01")
        self.assertEqual(gen.scale_encode("peru16", 65_535), b"\xff\xff")
        self.assertEqual(gen.scale_encode("percent", 90), bytes([90]))
        for typ, v in (("u16", 65_536), ("u8", -1), ("u64", True), ("u64", "5"), ("bool", 1),
                       ("percent", 101), ("perbill", 10**9 + 1), ("i64", 1)):
            with self.subTest((typ, v)), self.assertRaises(gen.GenesisError):
                gen.scale_encode(typ, v)

    def test_the_table_holds_only_what_lee_approved(self):
        # Nothing is set before Lee approves it (W19 brief). Lee, Dec 14 via W7: StakeThreshold.
        self.assertEqual(gen.APPROVED_GENESIS_VALUES, [
            {"pallet": "SubtensorModule", "item": "StakeThreshold", "type": "u64",
             "value": 10 * GRAIN, "approved": "Lee, Dec 14, via W7"}])
        self.assertEqual(gen.approved_writes(), [
            ("SubtensorModule::StakeThreshold", storage_prefix("SubtensorModule", "StakeThreshold"),
             (10 * GRAIN).to_bytes(8, "little"))])

    def test_approved_table_names_real_storage_values(self):
        self.assertEqual(storage_value_source_problems(gen.APPROVED_GENESIS_VALUES), [])
        self.assertEqual(storage_value_source_problems(self.SAMPLE), [])
        bad = [dict(self.SAMPLE[0], item="StakeTreshold"), dict(self.SAMPLE[0], type="u16"),
               dict(self.SAMPLE[0], item="Tempo"),  # a per-subnet map, not a StorageValue
               dict(self.SAMPLE[0], pallet="Staking", item="MinCommission")]
        self.assertEqual(len(storage_value_source_problems(bad)), 4)

    def test_approved_writes(self):
        w = gen.approved_writes(self.SAMPLE)
        self.assertEqual(w[0], ("SubtensorModule::StakeThreshold",
                                twox128(b"SubtensorModule") + twox128(b"StakeThreshold"),
                                (1_000 * GRAIN).to_bytes(8, "little")))
        self.assertEqual(w[1][2], (11_796).to_bytes(2, "little"))
        e = self.SAMPLE[0]
        for entry, why in (
            (dict(e, item="NetworkBurnFloor"), "migration rules"),
            (dict(e, item="SubnetRegistrationStartBlock"), "migration rules"),
            (dict(e, pallet="Balances", item="TotalIssuance"), "migration rules"),
            (dict(e, pallet="Staking", item="ChillThreshold"), "migration rules"),
            (dict(e, item="PendingChildKeyCooldown"), "rc13 closes"),
            (dict(e, item="TxChildkeyTakeRateLimit"), "rc13 closes"),
            (dict(e, item="MaxChildkeyTake", type="peru16", value=0), "rc13 closes"),
            (dict(e, pallet="Contracts", item="Anything"), "rc13 closes"),
            (dict(e, approved=""), "no approval"),
            ({k: v for k, v in e.items() if k != "approved"}, "approved"),
            (dict(e, value=-1), "non-negative"),
        ):
            with self.subTest(why), self.assertRaisesRegex(gen.GenesisError, why):
                gen.approved_writes([entry])
        with self.assertRaisesRegex(gen.GenesisError, "twice"):
            gen.approved_writes([e, dict(e, value=1)])

    def test_approved_values_are_written_allowed_and_verified(self):
        import verify_v2
        self.with_table(self.SAMPLE)
        key = twox128(b"SubtensorModule") + twox128(b"StakeThreshold")
        self.assertEqual(gen.unknown_storage([key]), [])
        top = {}
        gen.write_approved_values(top)
        self.assertEqual(top[h(key)], h((1_000 * GRAIN).to_bytes(8, "little")))
        gen.write_approved_values(top)  # already the approved value: fine
        top[h(key)] = h(bytes(8))
        with self.assertRaisesRegex(gen.GenesisError, "not the approved"):
            gen.write_approved_values(top)
        state = {k: v for _, k, v in gen.approved_writes()}
        self.assertEqual(verify_v2.approved_value_problems(state.get), [])
        state[key] = bytes(8)
        self.assertEqual(len(verify_v2.approved_value_problems(state.get)), 1)
        del state[key]
        self.assertEqual(len(verify_v2.approved_value_problems(state.get)), 1)
        # Without the table entry the same key is outside the allow list.
        gen.APPROVED_GENESIS_VALUES = []
        self.assertEqual(gen.unknown_storage([key]), [h(key)])

    def test_registration_is_open_from_block_one(self):
        import verify_v2
        key = twox128(b"SubtensorModule") + twox128(b"SubnetRegistrationStartBlock")
        self.assertEqual(gen.SUBNET_REGISTRATION_START_KEY, key)
        gen.check_registration_open({h(key): h(bytes(8))})
        for top in ({}, {h(key): h((400_001).to_bytes(8, "little"))}):
            with self.assertRaisesRegex(gen.GenesisError, "not 0"):
                gen.check_registration_open(top)
        self.assertEqual(verify_v2.registration_problems({key: bytes(8)}.get), [])
        self.assertEqual(len(verify_v2.registration_problems({key: (1).to_bytes(8, "little")}.get)), 1)
        self.assertEqual(len(verify_v2.registration_problems({}.get)), 1)
        e = run_export(mainnet_like())
        p = params_for(e)
        self.assertEqual(gen.make_patch(e, p, gen.plan_genesis(e, p))["subtensorModule"]["subnetRegistrationStartBlock"], 0)

    def test_closed_features_have_no_genesis_storage(self):
        # rc13 closes child hotkeys, batch weights, conviction takeover and contract upload:
        # the allow list holds nothing for them, so verify_v2 refuses any such key at genesis.
        for p, items in gen.GENESIS_STORAGE_ALLOW.items():
            self.assertNotIn(p, gen.CLOSED_FEATURE_PALLETS)
            for i in items:
                self.assertNotIn((p, i), gen.CLOSED_FEATURE_ITEMS)
                self.assertNotIn("child", i.lower())
        for p, i in sorted(gen.CLOSED_FEATURE_ITEMS) + [("Contracts", "PristineCode"), ("Contracts", "CodeInfoOf")]:
            self.assertEqual(gen.unknown_storage([storage_prefix(p, i)]), [h(storage_prefix(p, i))])
        e = run_export(mainnet_like())
        p = params_for(e)
        patch = gen.make_patch(e, p, gen.plan_genesis(e, p))
        self.assertNotIn("contracts", {k.lower() for k in patch})
        self.assertFalse([k for k in patch["subtensorModule"] if "child" in k.lower()])

    def test_boot_nodes_in_w6_format(self):
        e = run_export(mainnet_like())
        sha = sha256_hex(canonical_json(e))
        gen.check_params(params_for(e, boot_nodes=[BOOT_A, BOOT_B]), e, sha)
        gen.check_params(params_for(e, boot_nodes=["/ip4/203.0.113.9/tcp/30333/p2p/" + BOOT_A.split("/p2p/")[1]]), e, sha)
        for nodes, why in (
            ([BOOT_A, BOOT_A], "twice"),
            ([BOOT_A[:-1]], "peer id"),  # 43 characters after 12D3KooW
            ([BOOT_A.replace("30333", "99999")], "port"),
            ([BOOT_A.replace("/tcp/30333", "")], "tcp"),
            ([BOOT_A.replace("/dns4/", "/http/")], "dns4"),
            ([BOOT_A + "/extra"], "dns4"),
        ):
            with self.subTest(why), self.assertRaisesRegex(gen.GenesisError, why):
                gen.check_params(params_for(e, boot_nodes=nodes), e, sha)

    def test_mainnet_boot_nodes_must_be_the_approved_list(self):
        import verify_v2
        use_boot_list(self, [BOOT_A, BOOT_B])
        e = run_export(mainnet_like())
        sha = sha256_hex(canonical_json(e))
        stewards = [ss58_encode(acct(i)) for i in (11, 12, 13)]
        base = params_for(e, network="mainnet", id="silt-mainnet-v2", runtime_code_sha256="00" * 32,
                          sudo={"multisig": {"threshold": 2, "signatories": stewards}},
                          seats={f: 1 for f in gen.SEAT_PARAM_FIELDS} | {"epochLength": 4_800},
                          boot_nodes=[BOOT_A, BOOT_B], drand_round=gen.drand_round_now() - 100)
        base["expect"] |= {"block_hash": e["source"]["block_hash"], "export_sha256": sha}
        gen.check_params(base, e, sha)
        for nodes in ([BOOT_A], [BOOT_B, BOOT_A], [BOOT_A, BOOT_B.replace("boot-b", "boot-c")]):
            with self.subTest(nodes), self.assertRaisesRegex(gen.GenesisError, "MAINNET_BOOT_NODES"):
                gen.check_params(base | {"boot_nodes": nodes}, e, sha)
        # verify_v2: the spec's bootNodes equal the params' list and, on mainnet, the approved one.
        spec = {"telemetryEndpoints": None, "protocolId": "t", "bootNodes": [BOOT_A, BOOT_B]}
        params = {"protocol_id": "t", "network": "mainnet", "boot_nodes": [BOOT_A, BOOT_B]}
        self.assertEqual(verify_v2.spec_fields_problems(spec, params), [])
        self.assertTrue(verify_v2.spec_fields_problems(spec | {"bootNodes": [BOOT_A]}, params))
        self.assertTrue(verify_v2.spec_fields_problems(spec | {"bootNodes": [BOOT_A]},
                                                       params | {"boot_nodes": [BOOT_A]}))

    def test_post_quantum_peer_ids_and_dns_only_on_mainnet(self):
        e = run_export(mainnet_like())
        sha = sha256_hex(canonical_json(e))
        qm = "/dns4/boot1.example.org/tcp/30333/p2p/QmSueCPH3puP2PcvqPJdNaDNF3jMZjtJtDiSy35pWrbt5h"
        gen.check_params(params_for(e, boot_nodes=[qm, BOOT_A]), e, sha)
        with self.assertRaisesRegex(gen.GenesisError, "peer id"):
            gen.check_params(params_for(e, boot_nodes=[qm[:-1]]), e, sha)
        stewards = [ss58_encode(acct(i)) for i in (11, 12, 13)]
        base = params_for(e, network="mainnet", id="silt-mainnet-v2", runtime_code_sha256="00" * 32,
                          sudo={"multisig": {"threshold": 2, "signatories": stewards}},
                          seats={f: 1 for f in gen.SEAT_PARAM_FIELDS} | {"epochLength": 4_800},
                          boot_nodes=[BOOT_A], drand_round=gen.drand_round_now() - 100)
        base["expect"] |= {"block_hash": e["source"]["block_hash"], "export_sha256": sha}
        use_boot_list(self, [BOOT_A])
        gen.check_params(base, e, sha)
        ip = "/ip4/203.0.113.9/tcp/30333/p2p/" + BOOT_A.split("/p2p/")[1]
        with self.assertRaisesRegex(gen.GenesisError, "DNS names"):
            gen.check_params(base | {"boot_nodes": [ip]}, e, sha)

    def test_empty_mainnet_boot_node_list_refuses_build_and_verify(self):
        # GV-1 (W7): until the approved boot nodes are in genesis.py, no mainnet build or verify
        # passes, whatever DNS boot node the params name. Rehearsals and testnet are not affected.
        import verify_v2
        use_boot_list(self, [])
        e = run_export(mainnet_like())
        sha = sha256_hex(canonical_json(e))
        stewards = [ss58_encode(acct(i)) for i in (11, 12, 13)]
        base = params_for(e, network="mainnet", id="silt-mainnet-v2", runtime_code_sha256="00" * 32,
                          sudo={"multisig": {"threshold": 2, "signatories": stewards}},
                          seats={f: 1 for f in gen.SEAT_PARAM_FIELDS} | {"epochLength": 4_800},
                          boot_nodes=[BOOT_A], drand_round=gen.drand_round_now() - 100)
        base["expect"] |= {"block_hash": e["source"]["block_hash"], "export_sha256": sha}
        with self.assertRaisesRegex(gen.GenesisError, "MAINNET_BOOT_NODES is empty"):
            gen.check_params(base, e, sha)
        gen.check_params(params_for(e, boot_nodes=[BOOT_A]), e, sha)  # a rehearsal still builds
        spec = {"telemetryEndpoints": None, "protocolId": "t", "bootNodes": [BOOT_A]}
        params = {"protocol_id": "t", "network": "mainnet", "boot_nodes": [BOOT_A]}
        self.assertEqual(verify_v2.spec_fields_problems(spec, params),
                         ["MAINNET_BOOT_NODES is empty: put the approved mainnet boot nodes in genesis.py "
                          "before a mainnet build"])
        self.assertEqual(verify_v2.spec_fields_problems(spec, params | {"network": "rehearsal"}), [])

    def test_two_mainnet_boot_nodes_boot1_final_boot2_pending(self):
        # Lee, Dec 14: boot1 -> silt-observer (final), boot2 -> the standby node (a non-validator
        # host; peer id pending from W6). Fixed order, both /dns4/, and no mainnet build or verify
        # passes until both are real.
        import json
        import verify_v2
        self.assertEqual(gen.MAINNET_BOOT_HOSTS, ("boot1.siltnetwork.org", "boot2.siltnetwork.org"))
        self.assertEqual(gen.MAINNET_BOOT_NODES[0], BOOT1)
        self.assertTrue(gen.MAINNET_BOOT_NODES[1].startswith(gen.PLACEHOLDER_PREFIX))
        self.assertIn("boot2.siltnetwork.org", gen.MAINNET_BOOT_NODES[1])
        self.assertEqual(verify_v2.MAINNET_BOOT_NODES, gen.MAINNET_BOOT_NODES)
        # The params template holds the same list (boot2 still a placeholder).
        path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "params", "silt-mainnet-v2.params.json")
        with open(path) as f:
            self.assertEqual(json.load(f)["boot_nodes"], gen.MAINNET_BOOT_NODES)
        # Today: refused (boot2 is a placeholder), by the build and by verify.
        problems = gen.mainnet_boot_node_problems()
        self.assertEqual(len(problems), 1)
        self.assertIn("placeholder", problems[0])
        e = run_export(mainnet_like())
        sha = sha256_hex(canonical_json(e))
        stewards = [ss58_encode(acct(i)) for i in (11, 12, 13)]
        base = params_for(e, network="mainnet", id="silt-mainnet-v2", runtime_code_sha256="00" * 32,
                          sudo={"multisig": {"threshold": 2, "signatories": stewards}},
                          seats={f: 1 for f in gen.SEAT_PARAM_FIELDS} | {"epochLength": 4_800},
                          boot_nodes=[BOOT1], drand_round=gen.drand_round_now() - 100)
        base["expect"] |= {"block_hash": e["source"]["block_hash"], "export_sha256": sha}
        with self.assertRaisesRegex(gen.GenesisError, "still has a placeholder"):
            gen.check_params(base, e, sha)
        spec = {"telemetryEndpoints": None, "protocolId": "t", "bootNodes": [BOOT1]}
        vparams = {"protocol_id": "t", "network": "mainnet", "boot_nodes": [BOOT1]}
        self.assertTrue(any("placeholder" in x for x in verify_v2.spec_fields_problems(spec, vparams)))
        # With a real boot2 peer id: the exact pair, in order, builds and verifies.
        boot2 = "/dns4/boot2.siltnetwork.org/tcp/30333/p2p/12D3KooWSueCPH3puP2PcvqPJdNaDNF3jMZjtJtDiSy35pWrbt5h"
        for mod in (gen, verify_v2):
            self.addCleanup(setattr, mod, "MAINNET_BOOT_NODES", mod.MAINNET_BOOT_NODES)
            mod.MAINNET_BOOT_NODES = [BOOT1, boot2]
        self.assertEqual(gen.mainnet_boot_node_problems(), [])
        gen.check_params(base | {"boot_nodes": [BOOT1, boot2]}, e, sha)
        good = spec | {"bootNodes": [BOOT1, boot2]}
        self.assertEqual(verify_v2.spec_fields_problems(good, vparams | {"boot_nodes": [BOOT1, boot2]}), [])
        for nodes in ([boot2, BOOT1], [BOOT1], [BOOT1, boot2, BOOT_A]):
            with self.subTest(nodes), self.assertRaisesRegex(gen.GenesisError, "MAINNET_BOOT_NODES"):
                gen.check_params(base | {"boot_nodes": nodes}, e, sha)
        # A wrong approved list is refused too: order, host, IP, a shared peer id.
        for nodes, why in (([boot2, BOOT1], "in that order"),
                           ([BOOT1, boot2.replace("boot2.", "boot3.")], "in that order"),
                           ([BOOT1, boot2.replace("/dns4/", "/dns/")], "/dns4/"),
                           ([BOOT1, boot2.split("/p2p/")[0] + "/p2p/" + BOOT1.split("/p2p/")[1]], "share a peer id")):
            with self.subTest(why):
                self.assertTrue(any(why in x for x in gen.mainnet_boot_node_problems(nodes)))

    def test_mainnet_template_boot_nodes_are_a_placeholder(self):
        import json
        path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "params", "silt-mainnet-v2.params.json")
        with open(path) as f:
            m = json.load(f)
        # boot1 is final; boot2 stays a placeholder until W6 sends its peer id (Lee, Dec 14).
        self.assertEqual([b.startswith(gen.PLACEHOLDER_PREFIX) for b in m["boot_nodes"]], [False, True])


class ProposedValues(unittest.TestCase):
    """W7's proposals (not approved): StakeThreshold 10 alpha, NominatorMinRequiredStake 0,
    and the drand anchor. Prepared and tested; none is written until Lee approves."""

    ROUND = gen.DRAND_ROUND_FLOOR + 100_000  # a December 2026 round
    NOW = gen.DRAND_GENESIS_TIME + (ROUND + 1_000) * gen.DRAND_PERIOD  # the live round is above it

    def setUp(self):
        self.e = run_export(mainnet_like())
        self.sha = sha256_hex(canonical_json(self.e))

    def test_proposals_are_not_applied(self):
        # Lee, Dec 14 via W7: StakeThreshold 10 alpha and the drand anchor are approved;
        # NominatorMinRequiredStake is not (it stays at the code default, 0, and is not written).
        self.assertEqual([(e["item"], e["value"], e["approved"]) for e in gen.APPROVED_GENESIS_VALUES],
                         [("StakeThreshold", 10 * GRAIN, "Lee, Dec 14, via W7")])
        self.assertTrue(gen.REQUIRE_DRAND_ROUND_ON_MAINNET)
        self.assertEqual([e["item"] for e in gen.PROPOSED_GENESIS_VALUES], ["NominatorMinRequiredStake"])
        for e in gen.PROPOSED_GENESIS_VALUES:
            self.assertIn("not approved", e["approved"])
        nm = storage_prefix("SubtensorModule", "NominatorMinRequiredStake")
        self.assertNotIn(nm, [k for _, k, _ in gen.approved_writes()])
        self.assertEqual(gen.unknown_storage([nm]), [h(nm)])

    def test_proposals_are_valid_entries(self):
        both = gen.APPROVED_GENESIS_VALUES + gen.PROPOSED_GENESIS_VALUES
        self.assertEqual(storage_value_source_problems(both), [])
        w = {name: v for name, _, v in gen.approved_writes(both)}
        self.assertEqual(w, {"SubtensorModule::StakeThreshold": (10 * GRAIN).to_bytes(8, "little"),
                             "SubtensorModule::NominatorMinRequiredStake": bytes(8)})

    def test_proposals_once_approved_are_written_and_checked(self):
        import verify_v2
        real = gen.APPROVED_GENESIS_VALUES
        gen.APPROVED_GENESIS_VALUES = [dict(e, approved="test")
                                       for e in gen.APPROVED_GENESIS_VALUES + gen.PROPOSED_GENESIS_VALUES]
        self.addCleanup(setattr, gen, "APPROVED_GENESIS_VALUES", real)
        top = {}
        gen.write_approved_values(top)
        state = {unhex(k): unhex(v) for k, v in top.items()}
        self.assertEqual(gen.unknown_storage(list(state)), [])
        self.assertEqual(verify_v2.approved_value_problems(state.get), [])
        st = storage_prefix("SubtensorModule", "StakeThreshold")
        nm = storage_prefix("SubtensorModule", "NominatorMinRequiredStake")
        for bad in ({st: (1 * GRAIN).to_bytes(8, "little")},  # wrong
                    {st: None},  # missing
                    {nm: (1).to_bytes(8, "little")},  # wrong
                    {nm: None}):  # missing (explicit 0 is required, so the check proves it)
            with self.subTest(bad):
                s2 = {k: v for k, v in (state | bad).items() if v is not None}
                self.assertEqual(len(verify_v2.approved_value_problems(s2.get)), 1)

    def test_drand_round_is_fixed_in_params_and_written_twice(self):
        p = params_for(self.e, drand_round=self.ROUND)
        gen.check_drand_round(p, now=self.NOW)
        w = gen.drand_writes(p)
        v = self.ROUND.to_bytes(8, "little")
        self.assertEqual(w, [("Drand::LastStoredRound", twox128(b"Drand") + twox128(b"LastStoredRound"), v),
                             ("Drand::OldestStoredRound", twox128(b"Drand") + twox128(b"OldestStoredRound"), v)])
        self.assertEqual(gen.drand_writes(params_for(self.e)), [])
        self.assertEqual(gen.unknown_storage([k for _, k, _ in w]), [])
        # check_params runs the same check against the wall clock.
        gen.check_params(params_for(self.e, drand_round=gen.drand_round_now() - 10), self.e, self.sha)

    def test_bad_drand_round_is_refused(self):
        for r, why in ((self.ROUND + 1_002, "above the live round"), (1, "older than"),
                       (gen.DRAND_ROUND_FLOOR, "older than"), ("34800000", "integer"), (True, "integer"),
                       (float(self.ROUND), "integer")):
            with self.subTest(r), self.assertRaisesRegex(gen.GenesisError, why):
                gen.check_drand_round(params_for(self.e, drand_round=r), now=self.NOW)
        # Required on mainnet once Lee approves.
        real = gen.REQUIRE_DRAND_ROUND_ON_MAINNET
        self.addCleanup(setattr, gen, "REQUIRE_DRAND_ROUND_ON_MAINNET", real)
        gen.REQUIRE_DRAND_ROUND_ON_MAINNET = True
        with self.assertRaisesRegex(gen.GenesisError, "must pin drand_round"):
            gen.check_drand_round(params_for(self.e, network="mainnet"), now=self.NOW)
        gen.check_drand_round(params_for(self.e, network="rehearsal"), now=self.NOW)
        gen.check_drand_round(params_for(self.e, network="mainnet", drand_round=self.ROUND), now=self.NOW)

    def test_verify_checks_the_drand_anchor(self):
        import verify_v2
        p = params_for(self.e, drand_round=self.ROUND)
        v = self.ROUND.to_bytes(8, "little")
        good = {gen.DRAND_LAST_KEY: v, gen.DRAND_OLDEST_KEY: v}
        self.assertEqual(verify_v2.drand_problems(good.get, p), [])
        for bad in ({gen.DRAND_LAST_KEY: (self.ROUND + 1).to_bytes(8, "little")},  # wrong
                    {gen.DRAND_OLDEST_KEY: bytes(8)}):  # wrong (0: anyone could re-anchor)
            self.assertEqual(len(verify_v2.drand_problems((good | bad).get, p)), 1)
        self.assertEqual(len(verify_v2.drand_problems({gen.DRAND_LAST_KEY: v}.get, p)), 1)  # missing
        self.assertEqual(len(verify_v2.drand_problems({}.get, p)), 2)
        # No anchor in the params: none may be on chain either.
        self.assertEqual(verify_v2.drand_problems({}.get, params_for(self.e)), [])
        self.assertEqual(len(verify_v2.drand_problems(good.get, params_for(self.e))), 2)

    def test_drand_storage_names_match_the_pallet(self):
        import re
        root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..")
        with open(os.path.join(root, "pallets", "drand", "src", "lib.rs")) as f:
            src = f.read()
        for item in ("LastStoredRound", "OldestStoredRound"):
            self.assertRegex(src, rf"pub type {item}<T: Config> = StorageValue<_, RoundNumber, ValueQuery>;")
        self.assertIn("period: 3,", src)
        self.assertIn(f"genesis_time: {gen.DRAND_GENESIS_TIME:_},", src)
        with open(os.path.join(root, "runtime", "src", "lib.rs")) as f:
            self.assertIn("Drand: pallet_drand", f.read())


PIN_A = "3f" * 32
PIN_B = "a1b2" * 16


class BootPins(unittest.TestCase):
    """N1 (silt/PQNET-N1.md 7.2): params.boot_pins -> properties.siltPqPeerPins, one pin per boot
    node peer id. An N1 node refuses to start with an unpinned boot node."""

    PEER_A = BOOT_A.split("/p2p/")[1]
    PEER_B = BOOT_B.split("/p2p/")[1]

    def setUp(self):
        self.e = run_export(mainnet_like())

    def params(self, **over):
        return params_for(self.e, boot_nodes=[BOOT_A, BOOT_B],
                          boot_pins={self.PEER_B: [PIN_B], self.PEER_A: [PIN_A]}) | over

    def test_n1_pins_are_written_to_the_spec_properties(self):
        plain = gen.make_plain_spec(self.params(), "0x00", {})
        self.assertEqual(plain["properties"], {
            "siltPqPeerPins": {self.PEER_A: [PIN_A], self.PEER_B: [PIN_B]},
            "ss58Format": 42, "tokenDecimals": 9, "tokenSymbol": "SILT"})
        # The pin map is written with sorted keys, whatever order the params give.
        self.assertEqual(list(plain["properties"]["siltPqPeerPins"]), sorted([self.PEER_A, self.PEER_B]))
        # No boot nodes: no pins, and the properties are the fixed token fields as before.
        self.assertEqual(gen.make_plain_spec(params_for(self.e), "0x00", {})["properties"],
                         {"ss58Format": 42, "tokenDecimals": 9, "tokenSymbol": "SILT"})

    def test_n1_missing_extra_or_malformed_pins_are_refused(self):
        other = "12D3KooWQueCPH3puP2PcvqPJdNaDNF3jMZjtJtDiSy35pWrbt5h"
        cases = [
            ({"boot_pins": None}, "boot_pins is required"),
            ({"boot_pins": {self.PEER_A: [PIN_A]}}, "missing"),
            ({"boot_pins": {self.PEER_A: [PIN_A], self.PEER_B: [PIN_B], other: [PIN_A[::-1]]}}, "extra"),
            ({"boot_pins": {self.PEER_A: [PIN_A], other: [PIN_B]}}, "missing"),
            ({"boot_pins": {self.PEER_A: [PIN_A], self.PEER_B: [PIN_B, PIN_A[::-1]]}}, "exactly one pin"),
            ({"boot_pins": {self.PEER_A: [PIN_A], self.PEER_B: []}}, "exactly one pin"),
            ({"boot_pins": {self.PEER_A: [PIN_A], self.PEER_B: PIN_B}}, "exactly one pin"),
            ({"boot_pins": {self.PEER_A: [PIN_A], self.PEER_B: [PIN_B.upper()]}}, "64 lowercase hex"),
            ({"boot_pins": {self.PEER_A: [PIN_A], self.PEER_B: [PIN_B[:-2]]}}, "64 lowercase hex"),
            ({"boot_pins": {self.PEER_A: [PIN_A], self.PEER_B: ["0x" + PIN_B[2:]]}}, "64 lowercase hex"),
            ({"boot_pins": {self.PEER_A: [PIN_A], self.PEER_B: ["0" * 64]}}, "all zeros"),
            ({"boot_pins": {self.PEER_A: [PIN_A], self.PEER_B: [PIN_A]}}, "same pin"),
            ({"boot_pins": [[self.PEER_A, PIN_A]]}, "must be"),
            ({"boot_nodes": [], "boot_pins": {self.PEER_A: [PIN_A]}}, "boot_nodes is empty"),
        ]
        for over, msg in cases:
            p = self.params(**over)
            if over.get("boot_pins", 0) is None:
                del p["boot_pins"]
            with self.subTest(over=over), self.assertRaisesRegex(gen.GenesisError, msg):
                gen.boot_pins(p)
        # Two addresses of one boot node (same peer id) take one pin.
        ip_a = "/ip4/203.0.113.9/tcp/30333/p2p/" + self.PEER_A
        self.assertEqual(gen.boot_pins(params_for(self.e, boot_nodes=[BOOT_A, ip_a], boot_pins={self.PEER_A: [PIN_A]})),
                         {self.PEER_A: [PIN_A]})

    def test_n1_build_refuses_unpinned_boot_nodes_before_the_node_runs(self):
        import tempfile

        class NoNode:
            def build_spec(self, *_):
                raise AssertionError("the node must not run with unchecked pins")

        p = self.params(boot_pins={self.PEER_A: [PIN_A]}, runtime_code_sha256=sha256_hex(b"\0asm"))
        with tempfile.TemporaryDirectory() as d:
            for name, data in (("export.json", gen.canonical_json(self.e)), ("params.json", json.dumps(p).encode()),
                               ("runtime.wasm", b"\0asm")):
                with open(os.path.join(d, name), "wb") as f:
                    f.write(data)
            with self.assertRaisesRegex(gen.GenesisError, "missing"):
                gen.build(os.path.join(d, "export.json"), os.path.join(d, "params.json"), NoNode(),
                          os.path.join(d, "out"), os.path.join(d, "runtime.wasm"))

    def test_n1_build_refuses_a_node_that_drops_the_pins(self):
        # The node's build-spec output is trusted for nothing: properties must come back unchanged.
        import tempfile
        code = b"\0asm\x01\x00\x00\x00"
        p = self.params(runtime_code_sha256=sha256_hex(code))

        class DroppingNode:
            def build_spec(self, work_dir, args):
                with open(args[args.index("--chain") + 1]) as f:
                    spec = json.load(f)
                spec["properties"].pop("siltPqPeerPins")
                spec["genesis"] = {"raw": {"top": {}}}
                return json.dumps(spec).encode()

        with tempfile.TemporaryDirectory() as d:
            for name, data in (("export.json", gen.canonical_json(self.e)), ("params.json", json.dumps(p).encode()),
                               ("runtime.wasm", code)):
                with open(os.path.join(d, name), "wb") as f:
                    f.write(data)
            with self.assertRaisesRegex(gen.GenesisError, "build-spec changed the spec properties"):
                gen.build(os.path.join(d, "export.json"), os.path.join(d, "params.json"), DroppingNode(),
                          os.path.join(d, "out"), os.path.join(d, "runtime.wasm"))

    def test_n1_params_sha_covers_the_pins(self):
        a = json.dumps(self.params()).encode()
        b = json.dumps(self.params(boot_pins={self.PEER_A: [PIN_A], self.PEER_B: [PIN_B[:-1] + "0"]})).encode()
        self.assertNotEqual(sha256_hex(a), sha256_hex(b))
        # ... and the params sha is in the predecessor record, so in the genesis hash.
        e_sha = sha256_hex(canonical_json(self.e))
        self.assertNotEqual(gen.predecessor_record(self.e, e_sha, sha256_hex(a)),
                            gen.predecessor_record(self.e, e_sha, sha256_hex(b)))

    def test_n1_verify_checks_the_pins_against_the_params(self):
        import verify_v2
        p = self.params()
        spec = {"properties": gen.spec_properties(p)}
        self.assertEqual(verify_v2.pin_problems(spec, p), [])
        dropped = {"properties": {"ss58Format": 42, "tokenDecimals": 9, "tokenSymbol": "SILT"}}
        self.assertTrue(verify_v2.pin_problems(dropped, p))
        swapped = {"properties": gen.spec_properties(p) | {"siltPqPeerPins": {self.PEER_A: [PIN_B], self.PEER_B: [PIN_A]}}}
        self.assertTrue(verify_v2.pin_problems(swapped, p))
        self.assertTrue(verify_v2.pin_problems(spec, self.params(boot_pins={self.PEER_A: [PIN_A]})))
        # No boot nodes: the plain token properties pass, a stray pin map does not.
        self.assertEqual(verify_v2.pin_problems(dropped, params_for(self.e)), [])
        self.assertTrue(verify_v2.pin_problems(spec, params_for(self.e)))

    def test_n1_mainnet_template_pins_are_placeholders(self):
        path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "params", "silt-mainnet-v2.params.json")
        with open(path) as f:
            m = json.load(f)
        # boot1's peer id is final; boot2's peer id and both pins wait for W6 (made on each host).
        self.assertEqual(list(m["boot_pins"]), [BOOT1.split("/p2p/")[1], "REPLACE-WITH-BOOT2-PEER-ID"])
        self.assertTrue(all(v[0].startswith(gen.PLACEHOLDER_PREFIX) for v in m["boot_pins"].values()))

    def test_n1_pinned_spec_rebuilds_and_starts_a_node(self):
        # With a real node: SILT_GENESIS_PINS="export|params|node|docker image|runtime wasm|expect"
        # where expect is "starts" (a pre-N1 node such as the a420 + FIN-1 fallback: it ignores
        # siltPqPeerPins, starts, and its block 0 is genesis.py's hash) or "refuses" (an N1 node
        # given the same spec with the pins removed must refuse to start).
        spec = os.environ.get("SILT_GENESIS_PINS")
        if not spec:
            self.skipTest("SILT_GENESIS_PINS not set")
        import subprocess
        import tempfile
        import time
        import urllib.request
        export, params, node, image, wasm, expect = spec.split("|")
        with open(params) as f:
            p = json.load(f)
        p["boot_nodes"] = [BOOT_A, BOOT_B]
        p["boot_pins"] = {self.PEER_A: [PIN_A], self.PEER_B: [PIN_B]}
        with tempfile.TemporaryDirectory(dir=os.environ.get("SILT_TMP")) as d:
            pp = os.path.join(d, "params.json")
            with open(pp, "w") as f:
                json.dump(p, f, indent=1)
            reports, raws = [], []
            for tag in ("a", "b"):
                reports.append(gen.build(export, pp, gen.Node(node, image or None), os.path.join(d, tag), wasm))
                with open(os.path.join(d, tag, f"{p['id']}.raw.json"), "rb") as f:
                    raws.append(f.read())
            self.assertEqual(raws[0], raws[1], "builds a and b differ")
            raw = json.loads(raws[0])
            self.assertEqual(raw["properties"]["siltPqPeerPins"], {self.PEER_A: [PIN_A], self.PEER_B: [PIN_B]})
            g = reports[0]["genesis_hash"]
            self.assertEqual(g, gen.genesis_hash_of(raw))
            spec_path = os.path.join(d, "a", f"{p['id']}.raw.json")
            if expect == "refuses":
                del raw["properties"]["siltPqPeerPins"]
                spec_path = os.path.join(d, "unpinned.raw.json")
                with open(spec_path, "w") as f:
                    json.dump(raw, f)
            name = f"w9-pins-{os.getpid()}"
            run = ["docker", "run", "-d", "--name", name, "-m", "1536m", "-p", "127.0.0.1::9944",
                   "-v", f"{os.path.dirname(os.path.abspath(node))}:/b:ro", "-v", f"{d}:/spec:ro", image,
                   f"/b/{os.path.basename(node)}", "--chain", "/spec" + spec_path[len(d):], "--tmp",
                   "--no-telemetry", "--no-prometheus", "--rpc-external", "--rpc-methods", "safe", "--rpc-cors", "all"]
            subprocess.run(run, check=True, capture_output=True)
            try:
                time.sleep(25)
                logs = subprocess.run(["docker", "logs", name], capture_output=True, text=True)
                log = logs.stdout + logs.stderr
                running = subprocess.run(["docker", "inspect", "-f", "{{.State.Running}}", name],
                                         capture_output=True, text=True).stdout.strip() == "true"
                with open(os.path.join(os.environ.get("SILT_TMP", d), f"pins-{expect}.log"), "w") as f:
                    f.write(log)
                if expect == "refuses":
                    self.assertFalse(running, "an N1 node started with unpinned boot nodes")
                    self.assertIn("needs a post-quantum key pin", log)
                    print("N1 refusal:", [l for l in log.splitlines() if "key pin" in l][-1])
                    return
                self.assertTrue(running, log[-2000:])
                port = subprocess.run(["docker", "port", name, "9944"], capture_output=True, text=True).stdout.split(":")[-1].strip()
                req = urllib.request.Request(f"http://127.0.0.1:{port}", headers={"Content-Type": "application/json"},
                                             data=json.dumps({"id": 1, "jsonrpc": "2.0", "method": "chain_getBlockHash",
                                                              "params": [0]}).encode())
                self.assertEqual(json.load(urllib.request.urlopen(req, timeout=10))["result"], g)
                print(f"node started on the pinned spec: block 0 = {g}, raw sha256 {sha256_hex(raws[0])}")
            finally:
                subprocess.run(["docker", "rm", "-f", name], capture_output=True)

if __name__ == "__main__":
    unittest.main()
