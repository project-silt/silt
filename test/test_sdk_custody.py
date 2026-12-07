import sys
import unittest
from collections import defaultdict
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
from sdk_custody import finalized_ancestor, grant_custody, issuance, reconcile


class CustodyTests(unittest.TestCase):
    def test_mixed_fee_denominations_must_match_the_underlying_grant(self):
        old, new = ["sponsor", "worker", 3], ["sponsor", "worker", 4]
        rows = {"SiltEconomy.Grants": [old, new], "SiltEconomy.GrantReserves": [[new, 100_000]]}
        self.assertEqual(grant_custody(rows.__getitem__, 38), 1_100_000)
        rows["SiltEconomy.Grants"] = [old]
        with self.assertRaisesRegex(ValueError, "without a corresponding grant"):
            grant_custody(rows.__getitem__, 38)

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

    def seed_v11(self):
        # Two same-price passive orders can stand on opposite sides.
        self.rows["SiltMarket.Books"] = [["SCI", 2, [[20, 3, 1]], [[10, 3, 2]]]]
        self.rows["SiltSubnets.Holdings"][0][1] -= 7
        shares = 7 << 64
        self.rows["SiltDelegation.Pools"] = [["SCI", "validator", 7, str(shares)]]
        self.rows["SiltDelegation.TotalStaked"] = [["SCI", 7]]
        self.rows["SiltDelegation.Members"] = [["SCI", "validator", "alice", str(2 << 64)],
                                               ["SCI", "validator", "bob", str(5 << 64)]]
        self.rows["Silt.Free"][0] -= 4
        self.rows["SiltTransactions.NativeTotals"][0][0] -= 4
        self.rows["SiltRewardBuy.Escrow"] = [4]
        self.rows["SiltRewardBuy.Plans"] = [["alice", "SCI", 1000, 3, 20, 4, 1, 28810]]
        self.rows["SiltRewardBuy.Queue"] = [["alice", None, None]]
        self.rows["SiltRewardBuy.Head"] = self.rows["SiltRewardBuy.Tail"] = ["alice"]

    def test_v11_reconciles_stake_shares_escrow_and_passive_book(self):
        self.seed_v11()
        result = reconcile(10, 8, self.rows.__getitem__, 11)
        self.assertEqual(result["custody"]["reward_purchases"], 4)
        self.assertEqual(result["subnets"]["SCI"]["staked"], 7)
        self.assertEqual(result["existing"], 1_500_000_000)
        for store in ("SiltDelegation.Pools", "SiltDelegation.TotalStaked", "SiltDelegation.Members",
                      "SiltRewardBuy.Plans", "SiltRewardBuy.Escrow", "SiltRewardBuy.Queue",
                      "SiltRewardBuy.Head", "SiltRewardBuy.Tail"):
            with self.subTest(store=store):
                with self.assertRaises(ValueError):
                    reconcile(10, 8, lambda name: [] if name == store else self.rows[name], 11)

    def test_v19_exit_principal_already_in_liquid_custody(self):
        self.seed_v11()
        advance = 2
        self.rows["SiltSubnets.Holdings"][0][1] += advance
        self.rows["SiltDelegation.TotalStaked"][0][1] -= advance
        units = str(2 << 64)
        self.rows["SiltDelegation.Exits"] = [["SCI", 0, 10, "validator", "alice", units, 2, 2]]
        self.rows["SiltDelegation.ExitBounds"] = [["SCI", 0, 1]]
        self.rows["SiltDelegation.ExitShares"] = [["SCI", "validator", "alice", units]]
        self.rows["SiltDelegation.ValidatorExitShares"] = [["SCI", "validator", units]]
        store = "SiltDelegation.ExitAdvances"
        self.rows[store] = [["SCI", advance]]
        result = reconcile(10, 8, self.rows.__getitem__, 19)
        self.assertEqual(result["subnets"]["SCI"]["staked"], 5)
        for invalid in ([], [["SCI", 3]], [["SCI", 8]], [["OTHER", 2]],
                        [["SCI", 1], ["SCI", 1]]):
            with self.subTest(invalid=invalid):
                self.rows[store] = invalid
                with self.assertRaises(ValueError):
                    reconcile(10, 8, self.rows.__getitem__, 19)
        self.rows[store] = [["SCI", advance]]
        self.rows["SiltDelegation.ExitBounds"] = [["SCI", 0, 2]]
        with self.assertRaisesRegex(ValueError, "incomplete"):
            reconcile(10, 8, self.rows.__getitem__, 19)

    def test_v25_reads_stake_in_either_layout_and_rejects_duplicate_owners(self):
        self.seed_v11()
        legacy = self.rows["SiltDelegation.Members"]
        compact = self.rows["SiltDelegation.MemberSharesV2"]
        for _ in range(len(legacy)):
            compact.append(legacy.pop())
            self.assertEqual(reconcile(10, 8, self.rows.__getitem__, 25)["subnets"]["SCI"]["staked"], 7)
        # A duplicated zero-share position would pass an aggregate-only check.
        zero = ["SCI", "validator", "exited", "0"]
        legacy.append(zero)
        compact.append(zero)
        with self.assertRaisesRegex(ValueError, "duplicate subnet stake position"):
            reconcile(10, 8, self.rows.__getitem__, 25)

    def test_v22_reconciles_legacy_asks_with_paged_bids_and_both_indices(self):
        self.seed_v11()
        self.rows["SiltMarket.Books"] = [["SCI", 2, [], [[10, 3, 2]]]]
        self.rows["SiltMarket.BookState"] = [["SCI", 3, 1, 1, 10]]
        self.rows["SiltMarket.OrderPages"] = [["SCI", "Buy", 3, 0, [[3, "alice", 3, 20]]]]
        self.rows["SiltMarket.ById"] = [["SCI", 3, "Buy", 3]]
        self.rows["SiltMarket.ByOwner"] = [["SCI", "alice", 3, "Buy", 3]]
        self.assertEqual(reconcile(10, 8, self.rows.__getitem__, 22)["subnets"]["SCI"]["asks"], 10)
        for store in ("BookState", "OrderPages", "ById", "ByOwner"):
            with self.subTest(store=store):
                with self.assertRaises(ValueError):
                    reconcile(10, 8, lambda name: [] if name == "SiltMarket." + store else self.rows[name], 22)
        self.rows["SiltMarket.ByOwner"][0][1] = "bob"
        with self.assertRaisesRegex(ValueError, "owner index"):
            reconcile(10, 8, self.rows.__getitem__, 22)

    def test_v15_burns_reconcile_to_gross_issuance_without_entering_custody(self):
        self.seed_v11()
        self.rows["SiltSubnets.Networks"][0][2] += 9
        self.rows["SiltSubnets.Burned"] = [["SCI", 9]]
        snapshot = reconcile(10, 8, self.rows.__getitem__, 15)["subnets"]["SCI"]
        self.assertEqual((snapshot["issued"], snapshot["circulating"], snapshot["burned"]), (44, 35, 9))
        for invalid in ([], [["SCI", 8]], [["SCI", 9], ["SCI", 9]], [["UNKNOWN", 9]]):
            with self.subTest(invalid=invalid):
                self.rows["SiltSubnets.Burned"] = invalid
                with self.assertRaises(ValueError):
                    reconcile(10, 8, self.rows.__getitem__, 15)

    def test_v11_checks_fifo_members_and_book_priority(self):
        self.seed_v11()
        self.rows["SiltRewardBuy.Queue"][0][2] = "alice"
        with self.assertRaisesRegex(ValueError, "execution queue"):
            reconcile(10, 8, self.rows.__getitem__, 11)
        self.rows["SiltRewardBuy.Queue"][0][2] = None
        self.rows["SiltMarket.Books"][0][2][0][1] = 4
        with self.assertRaisesRegex(ValueError, "crossed orderbook"):
            reconcile(10, 8, self.rows.__getitem__, 11)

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
