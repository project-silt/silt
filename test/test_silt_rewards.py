"""Check exact Silt staking reward accounting at finality and session boundaries."""
import struct
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
import silt_rewards as rewards


def block(number):
    return f"0x{number:064x}"


A, B, C = (block(i)[2:] for i in (1, 2, 3))


def receipts(*fees):
    data = bytes([len(fees) * 4])
    for index, (fee, error) in enumerate(fees):
        data += bytes(64) + struct.pack("<4Q", index, fee, 123, 456)
        data += b"\x00" if error is None else bytes([1, len(error) * 4]) + error
    return "0x" + data.hex()


class Node:
    def __init__(self, tip=35):
        self.tip = tip
        self.receipts = {34: receipts((1_000_000, None), (1_000_000, b"failed"))}
        self.history = {32: {A: {A: 1}, B: {B: 1}},
                        33: {A: {A: 1, C: 2}, B: {A: 2, B: 1}},
                        34: {B: {B: 1}}}
        self.pruned = set()
        self.upgrades = {}
        self.end_reads = []
        self.header_reads = []
        self.index = {}
        self.credits = {}

    def head(self, finalized):
        assert finalized is True
        return self.tip, block(self.tip)

    def call(self, method, *args):
        if method == "chain_getBlockHash":
            return self.index.get(args[0], block(args[0]))
        n = int(args[-1], 16)
        if method == "chain_getHeader":
            self.header_reads.append(n)
            return {"number": hex(n), "parentHash": block(n-1)}
        if n in self.pruned:
            raise ValueError("state discarded")
        if method == "state_getRuntimeVersion":
            return {"specName": "silt-sdk", "specVersion": self.upgrades.get(n, 10)}
        if method == "state_call":
            assert args[0] == "SiltApi_staking_reward"
            return self.credits[n, args[1]]
        if method == "state_getStorage":
            assert args[0] == rewards.RECENT_KEY
            self.end_reads.append(n)
            return self.receipts.get(n)
        raise AssertionError(method)


def known_consensus(node, h):
    n = int(h, 16)
    return {"pos": n > 32, "terminalMiningHeight": 32 if n >= 20 else None}


class RewardTests(unittest.TestCase):
    def setUp(self):
        self.node = Node()
        for fn, impl in [("consensus", known_consensus),
                         ("elected_exposures", lambda node, h: node.history.get(int(h, 16), {}))]:
            context = patch.object(rewards, fn, impl)
            context.start()
            self.addCleanup(context.stop)

    def test_combined_support_matters_for_rounding(self):
        support = {A: {A: 1, B: 1}, C: {A: 1, C: 1}}
        self.assertEqual([rewards.staking_share(owner, support, 3) for owner in (A,B,C)],
                         [1, 1, 1])
        self.assertEqual([rewards.staking_share(owner, support, 2) for owner in (A,B,C)],
                         [1, 1, 0])  # the tied spare grain goes to B
        # Ranking order and validator insertion order cannot change payouts.
        support = {C: {C: 1, B: 1}, A: {A: 1}}
        self.assertEqual([rewards.staking_share(owner, support, 4) for owner in (A,B,C)],
                         [2, 1, 1])

    def test_payout_uses_parent_exposure_even_on_turnover_and_pays_failed_fees(self):
        report = rewards.staking_rewards(self.node, A, 30, 35)
        self.assertEqual(report["earnedGrains"], 125_000_000 + 126_000_000)
        self.assertEqual(report["creditedBlocks"], 2)
        self.assertEqual(report["throughHash"], block(35))
        self.assertTrue(report["coversAllStakingThroughEnd"])
        self.assertEqual(self.node.end_reads, [35, 34, 33])

    def test_recent_set_clears_and_range_can_be_combined_without_double_counting(self):
        left = rewards.staking_rewards(self.node, A, 33, 33)
        right = rewards.staking_rewards(self.node, A, 34, 35)
        self.assertEqual(left["earnedGrains"], 125_000_000)
        self.assertEqual(right["earnedGrains"], 126_000_000)
        self.assertFalse(right["coversAllStakingThroughEnd"])
        self.assertIn("Finalized blocks  34 through 35", rewards.format_rewards(right))
        self.assertIn("0.126 SILT", rewards.format_rewards(right))
        self.assertIn("Earlier staking payouts", rewards.format_rewards(right))

    def test_genesis_and_terminal_mining_have_no_staking_earnings(self):
        for end in (0, 19, 32):
            report = rewards.staking_rewards(self.node, A, to_block=end)
            self.assertEqual(report["earnedGrains"], 0)
            self.assertTrue(report["coversAllStakingThroughEnd"])
            self.assertEqual(report["fromHeight"], max(0, end - 23))
        self.assertEqual(self.node.end_reads, [])

    def test_rejects_future_reversed_and_negative_ranges(self):
        for start, end in [(0, 36), (-1, 10), (8, 7), (1, False)]:
            with self.assertRaises(ValueError):
                rewards.staking_rewards(self.node, A, start, end)

    def test_old_range_uses_finalized_index_and_only_walks_selected_blocks(self):
        self.node.tip = 10_000_000
        report = rewards.staking_rewards(self.node, A, 33, 34)
        self.assertEqual(report["earnedGrains"], 251_000_000)
        self.assertEqual(set(self.node.header_reads), {33, 34})
        self.node.index[34] = None
        with self.assertRaisesRegex(ValueError, "missing finalized block hash.*archive"):
            rewards.staking_rewards(self.node, A, 33, 34)
        self.node.index[34] = block(33)
        with self.assertRaisesRegex(ValueError, "wrong height"):
            rewards.staking_rewards(self.node, A, 33, 34)

    def test_pruned_parent_disallows_a_partial_sum(self):
        self.node.pruned.add(33)
        with self.assertRaisesRegex(ValueError, "block 34.*archive"):
            rewards.staking_rewards(self.node, A)

    def test_missing_payout_exposure_and_unsupported_runtime_are_errors(self):
        self.node.history.pop(33)
        with self.assertRaisesRegex(ValueError, "no backing"):
            rewards.staking_rewards(self.node, A)
        self.node.upgrades[33] = 32
        with self.assertRaisesRegex(ValueError, "unsupported Silt runtime"):
            rewards.staking_rewards(self.node, A)

    def test_signer_rewards_count_recorded_credits_and_reject_malformed_data(self):
        for version in range(12, 28):
            with self.subTest(version=version):
                self.node.upgrades = dict.fromkeys(range(36), version)
                self.node.credits = {(h, "0x" + A): "0x" + struct.pack("<Q", n).hex()
                                     for h, n in [(33, 0), (34, 126_000_001), (35, 0)]}
                report = rewards.staking_rewards(self.node, A)
                self.assertEqual((report["earnedGrains"], report["creditedBlocks"]), (126_000_001, 1))
                self.assertEqual(self.node.end_reads, [])
                self.node.credits[34, "0x" + A] += "00"
                with self.assertRaisesRegex(ValueError, "block 34.*trailing"):
                    rewards.staking_rewards(self.node, A)

    def test_receipt_decoder_rejects_corruption(self):
        for wire in ["0x01", receipts((1_000_000, b"failure"))[:-2],
                     receipts((100, None)) + "ab"]:
            with self.assertRaises(ValueError):
                rewards.receipt_fees(wire)
        self.assertEqual(rewards.receipt_fees(None), 0)
        self.assertEqual(rewards.receipt_fees("0x00"), 0)


if __name__ == "__main__":
    unittest.main()
