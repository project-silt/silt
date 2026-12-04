"""Recompute Silt epoch accounting using the public Stocktensor work receipt."""
import copy
import json
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "substrate/localnet"))
from sdk_stocktensor import verify_payout


class RecordedPayout(unittest.TestCase):
    def setUp(self):
        self.receipt = json.loads((ROOT / "substrate/localnet/verified-sdk-v21-stocktensor.json").read_text())

    def test_finalized_record_and_lifetime_earnings(self):
        verify_payout(self.receipt)

    def test_v28_unstake_stays_liquid_on_an_empty_book(self):
        record = json.loads((ROOT / "substrate/localnet/verified-sdk-v28-stocktensor.json").read_text())
        verify_payout(record)
        for path in (("book", "before", "bids"), ("book", "after", "asks"),
                     ("nextBlock", "liquid"), ("nextBlock", "staked")):
            with self.subTest(field=path):
                changed = copy.deepcopy(record)
                view = changed["payout"]["redemption"]
                for key in path[:-1]:
                    view = view[key]
                view[path[-1]] += 1
                with self.assertRaises(ValueError):
                    verify_payout(changed)

    def test_current_stake_exit_and_registration_burn_match_cli_readbacks(self):
        name = "verified-stocktensor-migration.json"
        record = json.loads((ROOT / "substrate/localnet" / name).read_text())
        verify_payout(record)
        for path in (("payout", "redemption", "cliBalance", "balance"),
                     ("payout", "redemption", "book", "after", "asks"),
                     ("registration", "ownerAfter"), ("registration", "burnedAfter")):
            with self.subTest(field=path):
                changed = copy.deepcopy(record)
                view = changed
                for key in path[:-1]:
                    view = view[key]
                view[path[-1]] += 1
                with self.assertRaises(ValueError):
                    verify_payout(changed)

    def test_reject_inconsistent_business_records(self):
        fields = [
            ("payout", "positions", "staker", "principal"),
            ("payout", "positions", "staker", "earnedBefore"),
            ("payout", "positions", "staker", "earnedAfter"),
            ("payout", "ownerAward"),
            ("payout", "backerWithdrawal"),
            ("payout", "alphaCustody", "liquid"),
            ("payout", "alphaCustody", "circulating"),
        ]
        for field in fields:
            with self.subTest(field=field):
                record = copy.deepcopy(self.receipt)
                parent = record
                for name in field[:-1]:
                    parent = parent[name]
                parent[field[-1]] += 1
                with self.assertRaises(ValueError):
                    verify_payout(record)
        self.receipt["receipts"]["back_validator"]["height"] = self.receipt["receipts"]["grade"]["height"]
        with self.assertRaises(ValueError):
            verify_payout(self.receipt)


if __name__ == "__main__":
    unittest.main()
