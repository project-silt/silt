"""Funding boundaries for the four founding candidates on the pinned runtime."""

import unittest

from prepare import BOND_FEE, FIRST_ELECTION, INITIAL_SUBSIDY, check_founding_bonds


class FoundingBondTests(unittest.TestCase):
    def test_four_independently_funded_candidates(self):
        # Exactly four mature payouts on the parent. Each can fund one bond and fee.
        maturity = FIRST_ELECTION - 5
        check_founding_bonds(INITIAL_SUBSIDY - BOND_FEE, maturity)
        with self.assertRaisesRegex(ValueError, "self-bond and fee"):
            check_founding_bonds(INITIAL_SUBSIDY - BOND_FEE + 1, maturity)

    def test_maturity_in_election_block_is_excluded_from_cli_budget(self):
        with self.assertRaisesRegex(ValueError, "self-bond and fee"):
            check_founding_bonds(INITIAL_SUBSIDY - BOND_FEE, FIRST_ELECTION - 4)
        check_founding_bonds(1_000_000_000, 8)
