"""Charged base calls and paid calls both require an actual successful receipt."""

import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
import sdk_wallet


class ReceiptTests(unittest.TestCase):
    def chain(self, receipt):
        class Responder(sdk_wallet.Chain):
            def __init__(self):
                self.wallet = "wallet"
                self.genesis = "00" * 32

            def prepare(self, key, action, finalized=True):
                return {"nonce": 3, "height": 5, "account": [1] * 32}

            def submit(self, signed):
                return signed

            def wait(self, signed, since, finalized=True):
                return {"block": "0x123", "receipt": receipt}

        return Responder()

    @patch("sdk_wallet.local", return_value={})
    def test_charged_mining_bond_and_transfer_failures_are_reported(self, _):
        for action in (
            {"Bond": {"amount": 4}},
            {"Transfer": {"to": [7] * 32, "amount": 4}},
        ):
            with self.subTest(action=action):
                r = {
                    "account": [1] * 32,
                    "nonce": 3,
                    "error": list(b"insufficient free balance"),
                }
                with self.assertRaisesRegex(
                    ValueError, "charged dispatch failure.*insufficient free balance"
                ):
                    self.chain(r).send("own.key", action, finalized=False)

    @patch("sdk_wallet.local", return_value={})
    def test_missing_or_wrong_receipt_cannot_establish_success(self, _):
        for receipt in (
            None,
            {"account": [2] * 32, "nonce": 3, "error": None},
            {"account": [1] * 32, "nonce": 4, "error": None},
        ):
            with self.subTest(receipt=receipt), self.assertRaises(ValueError):
                self.chain(receipt).send(
                    "own.key", {"Nominate": {"amount": 7, "targets": [[8] * 32]}}
                )
        ok = {"account": [1] * 32, "nonce": 3, "error": None}
        self.assertEqual(
            self.chain(ok).send("own.key", {"Bond": {"amount": 7}})["receipt"], ok
        )


if __name__ == "__main__":
    unittest.main()
