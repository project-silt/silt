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
                return {"nonce": 3, "height": 5, "block": "old", "account": [1] * 32}

            def submit(self, signed):
                return signed

            def wait(self, signed, since, finalized=True, parent=None):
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

    def test_provisional_inclusion_follows_replacement_at_preview_height(self):
        class Fork(sdk_wallet.Chain):
            timeout = 1

            def __init__(self):
                pass

            def head(self, finalized):
                return 5, "new5"

            def call(self, method, arg):
                if method == "chain_getBlockHash":
                    return {4: "shared4", 5: "new5"}[arg]
                if method == "chain_getHeader":
                    return {"parentHash": "shared4"}
                if method == "chain_getBlock" and arg == "new5":
                    return {
                        "block": {
                            "header": {"parentHash": "shared4"},
                            "extrinsics": ["tx"],
                        }
                    }
                raise AssertionError(f"unexpected RPC {method}")

            def query(self, query, block):
                return {"fee": 1000000}

        signed = {"extrinsic": "tx", "tx_id": "00" * 32, "extrinsic_hash": "blake"}
        observed = Fork().wait(signed, 5, False, "orphan5")
        self.assertEqual(
            (observed["height"], observed["block"], observed["finalized"]),
            (5, "new5", False),
        )


if __name__ == "__main__":
    unittest.main()
