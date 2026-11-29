"""Charged base calls and paid calls both require an actual successful receipt."""

import hashlib
import sys
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
import sdk_wallet


class ReceiptTests(unittest.TestCase):
    def test_grant_and_redemption_bind_to_worker_nonce_chain_and_call(self):
        c = object.__new__(sdk_wallet.Chain)
        c.wallet, c.genesis = "wallet", "0x" + "55" * 32
        c.head, c.query = Mock(return_value=(9, "tip")), Mock(return_value={"nonce": 4})
        c.account, c.send = Mock(return_value=[7] * 32), Mock()
        call = {"Subnet": {"CloseRound": {"id": [65]}}}
        request = {"genesis": c.genesis, "nonce": 4, "expires": 13,
                   "account": [2] * 32, "call": call, "call_hash": "ab" * 32}
        with patch("sdk_wallet.local", side_effect=lambda _, method, *args, **kw:
                   "ab" * 32 if method == "hash-call" else {"account": "02" * 32}):
            c.fund_or_use_grant("sponsor.key", request)
            c.send.assert_called_once_with("sponsor.key", {"Paid": {"fee": "Native", "call": {"Grant": {
                "worker": [2] * 32, "nonce": 4, "expires": 13, "call_hash": [171] * 32}}}})
            c.send.reset_mock()
            c.fund_or_use_grant("worker.key", request, sponsor="public address")
            c.send.assert_called_once_with("worker.key", {"Paid": {"fee": {"Grant": {"sponsor": [7] * 32}},
                                                               "call": call}}, expected_nonce=4)
            c.send.reset_mock()
            for change in ({"genesis": "12" * 32}, {"nonce": 5}, {"expires": 9},
                           {"call_hash": "1a" * 32}, {"account": [3] * 32}):
                with self.subTest(change=change), self.assertRaises(ValueError):
                    c.fund_or_use_grant("worker.key", {**request, **change}, sponsor="public address")
            c.send.assert_not_called()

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
                            "extrinsics": [self.wire],
                        }
                    }
                raise AssertionError(f"unexpected RPC {method}")

            def query(self, query, block):
                return {"fee": 1000000}

        signed = {
            "extrinsic": "0x0102",
            "tx_id": "00" * 32,
            "extrinsic_hash": "0x" + hashlib.blake2b(b"\x01\x02", digest_size=32).hexdigest(),
        }
        node = Fork()
        for wire in ([1, 2], "0x0102"):
            node.wire = wire
            observed = node.wait(signed, 5, False, "orphan5")
            self.assertEqual(
                (observed["height"], observed["block"], observed["finalized"]),
                (5, "new5", False),
            )
        with self.assertRaisesRegex(ValueError, "hash differs"):
            node.wait({**signed, "extrinsic_hash": "f0" * 32}, 5, False, "orphan5")
        for wire in ([True, 2], [256], "0x1", "12", [], [None]):
            with self.subTest(wire=wire), self.assertRaises(ValueError):
                sdk_wallet.extrinsic_bytes(wire)



if __name__ == "__main__":
    unittest.main()
