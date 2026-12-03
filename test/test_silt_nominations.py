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
        self.version = 10
        self.immediate = False
        self.vote_rule = "0x00"

    def head(self, finalized):
        return 51, BLOCK

    def call(self, method, *args):
        self.reads.append(args[-1])
        assert args[-1] == BLOCK
        if method == "state_getRuntimeVersion":
            return {"specName": "silt-sdk", "specVersion": self.version}
        if method == "state_call":
            if args == ("SiltFinalityApi_equal_votes", "0x", BLOCK):
                return self.vote_rule
            assert args == ("SiltStakeExitApi_active", "0x", BLOCK)
            return "0x01" if self.immediate else "0x00"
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

    def test_checkpoint_vote_display_uses_the_rule_at_the_elected_snapshot(self):
        self.chain.version = 30
        committee = {STASH.hex(): 70, SIGNER.hex(): 10, OWNER.hex(): 10, OTHER.hex(): 10}
        rows = [(bytes.fromhex(key), [(bytes.fromhex(key), stake)]) for key, stake in committee.items()]
        self.chain.wire = encode_exposures(rows)
        self.chain.accounts = {key: position(key=key, bond=owners[0][1]) for key, owners in rows}
        with patch.object(nominations, "consensus", return_value={"committee": committee, "pos": True}):
            legacy = nominations.validators(self.chain)
            self.assertEqual(legacy["totalVoteWeight"], 100)
            self.assertIn("70.00% of signing power", nominations.format_validators(legacy))
            self.chain.vote_rule = "0x01"
            equal = nominations.validators(self.chain)
            self.assertEqual(equal["signingRule"], "equalSeats")
            self.assertEqual(equal["totalVoteWeight"], 4)
            self.assertEqual([row["voteWeight"] for row in equal["validators"]], [1, 1, 1, 1])
            self.assertEqual(equal["validators"][0]["backingGrains"], 70)
            self.assertIn("1 of 4 signing votes", nominations.format_validators(equal))
            self.chain.vote_rule = "0x02"
            with self.assertRaisesRegex(ValueError, "invalid checkpoint voting rule"):
                nominations.validators(self.chain)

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

    def test_activated_exit_reports_collectible_legacy_queue_and_snapshot_backing(self):
        self.chain.version, self.chain.immediate = 29, True
        self.chain.wire = encode_exposures([(STASH, [(OWNER, 10)])])
        self.chain.accounts[OWNER] = position(unlocking=[(90, 2)], active=10)
        report = nominations.nomination_position(self.chain, OWNER.hex())
        self.assertEqual((report["nominatedGrains"], report["activeBackingGrains"], report["withdrawableGrains"]),
                         (0, 10, 2))
        display = nominations.format_position(report)
        self.assertIn("Previously queued SILT available to collect", display)
        self.assertNotIn("matures at", display)

    def test_pow_reads_use_the_provisional_tip_and_do_not_cross_unfinalized_handoff(self):
        pow_tip = "0x" + "bb"*32
        for candidate_pos, expected in ((False, pow_tip), (True, BLOCK)):
            with self.subTest(candidate_pos=candidate_pos), patch.object(
                    self.chain,"head",side_effect=lambda finalized: (51,BLOCK) if finalized else (53,pow_tip)), \
                    patch.object(nominations,"consensus",side_effect=lambda _, h: {"pos":h == pow_tip and candidate_pos}), \
                    patch.object(self.chain,"call",return_value={"specName":"silt-sdk", "specVersion":29}) as call:
                snap = nominations._snapshot(self.chain)
                self.assertEqual((snap["block"], snap["finalized"]), (expected, expected == BLOCK))
                call.assert_called_once_with("state_getRuntimeVersion", expected)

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
