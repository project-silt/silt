"""Elected validator identities, pending nominations and protected withdrawals."""
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
import silt_nominations as nominations
from sdk_wallet import MAX_EXTRINSIC_BYTES, extrinsic_bytes


STASH, SIGNER, OWNER = (bytes([i]) * 32 for i in (1, 2, 3))
OTHER = bytes([4]) * 32
BLOCK = "0x" + "aa" * 32


def encode_exposures(rows):
    data = bytes([len(rows) * 4])
    for stash, owners in rows:
        data += stash + bytes([len(owners) * 4])
        for owner, grains in owners:
            data += owner + grains.to_bytes(8, "little")
    return "0x" + data.hex()


def position(*, key=OWNER, bond=0, nomination=None, unlocking=(), active=0):
    return {"signing_key": list(key), "bonded": bond, "nomination": nomination,
            "unlocking": list(unlocking), "active_exposure": active,
            "suspended_until_generation": None}


class Node:
    wallet = "wallet"
    genesis = "0x" + "00" * 32

    def __init__(self):
        self.accounts = {}
        self.wire = None
        self.reads = []

    def head(self, finalized):
        assert finalized is True
        return 51, BLOCK

    def call(self, method, *args):
        self.reads.append(args[-1])
        assert args[-1] == BLOCK
        if method == "state_getRuntimeVersion":
            return {"specName": "silt-sdk", "specVersion": 10}
        assert method == "state_getStorage"
        assert args[0] == nominations.ELECTED_KEY
        return self.wire

    def query(self, query, block):
        self.reads.append(block)
        assert block == BLOCK
        return {"stake": self.accounts[bytes(query["Account"]["account"])], "free": 1500}


class NominationsTests(unittest.TestCase):
    def setUp(self):
        self.chain = Node()
        def identity(wallet, op, account):
            self.assertEqual((wallet, op), ("wallet", "decode-address"))
            return {"address": f"address-{account}"}
        patcher = patch.object(nominations, "local", identity)
        patcher.start()
        self.addCleanup(patcher.stop)

    def test_target_is_stash_while_different_key_signs(self):
        self.chain.wire = encode_exposures([(STASH, [(STASH, 20), (OWNER, 10)])])
        self.chain.accounts[STASH] = position(key=SIGNER, bond=20, active=20)
        observed = {"committee": {SIGNER.hex(): 30}, "pos": True}
        with patch.object(nominations, "consensus", return_value=observed) as consensus:
            report = nominations.validators(self.chain)
        consensus.assert_called_once_with(self.chain, BLOCK)
        row, = report["validators"]
        self.assertTrue(row["canNominate"])
        self.assertEqual((row["address"], row["signingAddress"]),
                         (f"address-{STASH.hex()}", f"address-{SIGNER.hex()}"))
        self.assertEqual((row["selfBondGrains"], row["backingGrains"]), (20, 30))
        self.assertIn("Signing key", nominations.format_validators(report))
        self.assertEqual(set(self.chain.reads), {BLOCK})

    def test_retired_stash_can_remain_elected_but_unavailable(self):
        self.chain.wire = encode_exposures([(STASH, [(OWNER, 45)])])
        self.chain.accounts[STASH] = position(key=STASH)
        observed = {"committee": {STASH.hex(): 45}, "pos": True}
        with patch.object(nominations, "consensus", return_value=observed):
            row, = nominations.validators(self.chain)["validators"]
        self.assertFalse(row["canNominate"])

    def test_requested_target_and_active_allocation_survive_independent_changes(self):
        self.chain.wire = encode_exposures([(STASH, [(OWNER, 7)]), (OTHER, [(OWNER, 3)])])
        self.chain.accounts[OWNER] = position(nomination=(6, [list(OTHER)]),
                                              unlocking=[(50, 5), (65, 1)], active=10)
        report = nominations.nomination_position(self.chain, "0x" + OWNER.hex())
        self.assertEqual(report["targets"], [f"address-{OTHER.hex()}"])
        self.assertEqual(report["nominatedGrains"], 6)
        self.assertEqual(report["activeBackingGrains"], 10)
        self.assertEqual([(row["account"], row["backingGrains"]) for row in report["allocations"]],
                         [(STASH.hex(), 7), (OTHER.hex(), 3)])
        self.assertEqual(report["unlocking"], [{"height": 50, "grains": 5}, {"height": 65, "grains": 1}])
        self.assertEqual(report["withdrawableGrains"], 2)
        self.assertIn("Active backing still locks", nominations.format_position(report))
        self.assertEqual(set(self.chain.reads), {BLOCK})

    def test_locked_then_mature_unbonded_amount_cannot_cross_active_backing(self):
        stake = position(bond=4, nomination=(3, [list(STASH)]), unlocking=[(50, 5), (52, 6)], active=13)
        self.assertEqual(nominations.withdrawable_grains(stake, 49), 0)
        self.assertEqual(nominations.withdrawable_grains(stake, 50), 5)
        self.assertEqual(nominations.withdrawable_grains(stake, 52), 5)
        stake["active_exposure"] = 0
        self.assertEqual(nominations.withdrawable_grains(stake, 52), 11)
        stake["active_exposure"] = 19
        with self.assertRaisesRegex(ValueError, "unbacked active election"):
            nominations.withdrawable_grains(stake, 52)

    def test_missing_election_preserves_pending_nomination(self):
        self.chain.accounts[OWNER] = position(nomination=(10, [list(STASH)]))
        report = nominations.nomination_position(self.chain, OWNER.hex())
        self.assertEqual((report["nominatedGrains"], report["activeBackingGrains"]), (10, 0))
        self.assertEqual(report["allocations"], [])
        with patch.object(nominations, "consensus", return_value={"pos": False, "committee": {}}):
            self.assertIn("No elected validators", nominations.format_validators(nominations.validators(self.chain)))

    def test_inconsistent_election_and_account_fail_closed(self):
        self.chain.accounts[OWNER] = position(active=10)
        with self.assertRaisesRegex(ValueError, "disagree with account exposure"):
            nominations.nomination_position(self.chain, OWNER.hex())
        with patch.object(nominations, "consensus", return_value={"pos": True, "committee": {SIGNER.hex(): 1}}):
            with self.assertRaisesRegex(ValueError, "disagree with the signing committee"):
                nominations.validators(self.chain)

    def test_malformed_election_storage_raises(self):
        malformed = [encode_exposures([(STASH, [(OWNER, 0)])]),
                     encode_exposures([(STASH, [(OWNER, 1), (OWNER, 2)])]),
                     encode_exposures([(STASH, [(OWNER, 1)]), (STASH, [(OWNER, 2)])]),
                     encode_exposures([(STASH, [])]), "0x0400", "0x0001"]
        for wire in malformed:
            with self.subTest(wire=wire), self.assertRaises(ValueError):
                self.chain.wire = wire
                nominations.elected_exposures(self.chain, BLOCK)

    def test_storage_map_may_exceed_extrinsic_limit(self):
        owners = MAX_EXTRINSIC_BYTES // 40 + 1
        count = ((owners << 2) + 2).to_bytes(4, "little")
        backing = b"".join(i.to_bytes(32, "big") + (2).to_bytes(8, "little") for i in range(owners))
        self.chain.wire = "0x" + (b"\x04" + STASH + count + backing).hex()
        with self.assertRaisesRegex(ValueError, "invalid hexadecimal block extrinsic"):
            extrinsic_bytes(self.chain.wire)
        decoded = nominations.elected_exposures(self.chain, BLOCK)
        self.assertEqual(len(decoded[STASH.hex()]), owners)
        self.assertEqual(sum(decoded[STASH.hex()].values()), owners * 2)


if __name__ == "__main__":
    unittest.main()
