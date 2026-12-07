"""Founding bond and genesis message checks for the pinned runtime."""

import unittest

from prepare import (
    BOND_FEE, CODE_KEY, FIRST_ELECTION, INITIAL_SUBSIDY, MAX_MESSAGE_BYTES,
    MESSAGE_KEY, check_founding_bonds, commit_message,
)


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


class FoundingMessageTests(unittest.TestCase):
    def test_exact_utf8_and_preservation_of_other_storage(self):
        top = {CODE_KEY: "0x0102"}
        message = "  Silt — cafe\u0301.  "
        commit_message({"genesis": {"raw": {"top": top}}}, message)
        self.assertEqual(top, {CODE_KEY: "0x0102", MESSAGE_KEY: "0x" + message.encode().hex()})
        self.assertEqual(bytes.fromhex(MESSAGE_KEY[2:]), b"silt:genesis:message")

    def test_rejects_invalid_text_and_existing_key(self):
        spec = {"genesis": {"raw": {"top": {}}}}
        for message in ("", "   ", "two\nlines", "ab\x00cd", "prefix\u202etail",
                        "é" * (MAX_MESSAGE_BYTES // 2 + 1), "\ud800"):
            with self.subTest(message=ascii(message)[:30]), self.assertRaises(ValueError):
                commit_message(spec, message)
            self.assertEqual(spec["genesis"]["raw"]["top"], {})
        commit_message(spec, "é" * (MAX_MESSAGE_BYTES // 2))
        before = dict(spec["genesis"]["raw"]["top"])
        with self.assertRaisesRegex(ValueError, "already exists"):
            commit_message(spec, "replacement")
        self.assertEqual(spec["genesis"]["raw"]["top"], before)
