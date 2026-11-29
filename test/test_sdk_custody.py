import sys
import unittest
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
from sdk_custody import issuance, reconcile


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


if __name__ == "__main__":
    unittest.main()
