import sys
import unittest
from collections import defaultdict
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
from sdk_custody import finalized_ancestor, issuance, reconcile


class CustodyTests(unittest.TestCase):
    def setUp(self):
        # A finalized state with a registration burn and all major escrow types.
        self.rows = defaultdict(list, {
            "Silt.PowIssued": [2_000_000_000], "Silt.PosIssued": [500_000_000],
            "Silt.NativeBurned": [1_000_000_000], "Silt.Bonds": [500_000_000],
            "Silt.Nominees": [125_000_000], "SiltStake.Unlocking": [[1, 9]],
            "SiltStake.UnlockTotal": [10], "SiltMarket.NativeEscrow": [6],
            "SiltSubnets.Networks": [["SCI", 10, 35, 10, 2, 3]],
            "SiltMarket.Books": [["SCI", [[20, 3]], [10]]],
            "SiltSubnets.Holdings": [["SCI", 19]], "SiltServices.Purchases": [["SCI", 1, 1_000_000]],
            "SiltServices.Offers": [2_000_000], "SiltServices.Sponsors": [3_000_000],
            "SiltServices.Escrow": [["SCI", 1]], "SiltEconomy.Grants": [1],
            "SiltEconomy.GrantEscrow": [1_000_000],
        })
        free = 1_500_000_000 - 625_000_000 - 16 - 4_000_000
        self.rows["Silt.Free"] = [free]
        self.rows["SiltTransactions.NativeTotals"] = [[free, 500_000_000, 125_000_000, 0]]

    def test_grain_exact_snapshot(self):
        report = reconcile(10, 8, self.rows.__getitem__)
        self.assertEqual(report["existing"], 1_500_000_000)
        self.assertEqual(report["subnets"]["SCI"]["services"], 1)
        self.assertEqual(issuance(42_000_001) - issuance(42_000_000), 125_000_000)
        self.assertEqual(issuance(2**32-1), 20_999_999_454_000_000)

    def test_escrow_counters_cannot_mask_missing_underlying_custody(self):
        for store in ["SiltMarket.Books","SiltServices.Purchases","SiltEconomy.Grants",
                      "SiltStake.Unlocking","SiltSubnets.Holdings","Silt.Free"]:
            with self.subTest(store=store):
                def scan(name):
                    return [] if name == store else self.rows[name]
                with self.assertRaises(ValueError):
                    reconcile(10, 8, scan)

    def test_correct_gross_total_still_requires_correct_phase(self):
        self.rows["Silt.PowIssued"][0] += 1
        self.rows["Silt.PosIssued"][0] -= 1
        with self.assertRaisesRegex(ValueError, "phase issuance"):
            reconcile(10, 8, self.rows.__getitem__)

    def test_position_counts_do_not_count_empty_rows_or_accept_wrong_weights_input(self):
        self.rows["Silt.Bonds"].append(0)
        totals = {"candidates": 1, "nominators": 1, "amounts": self.rows["SiltTransactions.NativeTotals"][0]}
        self.rows["SiltTransactions.NativeTotals"] = [totals]
        report = reconcile(10, 8, self.rows.__getitem__)
        self.assertEqual(report["funded_positions"], {"candidates": 1, "nominators": 1})
        totals["candidates"] = 2
        with self.assertRaisesRegex(ValueError, "funded position count"):
            reconcile(10, 8, self.rows.__getitem__)

    def test_requested_state_must_belong_to_actual_finalized_history(self):
        parent, tip, other = ["0x" + sym * 64 for sym in ("a", "b", "c")]
        headers = {tip: {"number": "0x20", "parentHash": parent}, parent: {"number": "0x1f"}}
        canonical = {31: parent, 32: tip}
        def rpc(_endpoint, method, args):
            if method == "chain_getFinalizedHead":
                return tip
            if method == "chain_getHeader":
                return headers.get(args[0])
            self.assertEqual(method, "chain_getBlockHash")
            return canonical.get(args[0])
        with patch("sdk_custody.rpc", rpc):
            self.assertEqual(finalized_ancestor("", 31), (31, parent, headers[parent]))
            canonical[32] = None
            with self.assertRaisesRegex(ValueError, "canonical index"):
                finalized_ancestor("", 31)
            canonical.update({31: other, 32: tip})
            with self.assertRaisesRegex(ValueError, "disagrees with finalized ancestry"):
                finalized_ancestor("", 31)


if __name__ == "__main__":
    unittest.main()
