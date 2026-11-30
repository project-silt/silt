"""Charged base calls and paid calls both require an actual successful receipt."""

import hashlib
import sys
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
import sdk_wallet


class ServiceTests(unittest.TestCase):
    buyer = [1] * 32
    provider = [2] * 32
    invoice_asset = list(b"SCI")
    fee_asset = list(b"VEC")
    fee_grains = 1_000_000
    offer_id = [3] * 32

    def setUp(self):
        self.chain = object.__new__(sdk_wallet.Chain)
        self.chain.wallet = "wallet"
        self.chain.head = Mock(return_value=(9, "snapshot"))
        self.chain.query = self.query
        self.chain.submit = Mock()
        self.signer = self.buyer
        self.holdings = {b"SCI": 1, b"VEC": self.fee_grains}
        self.free = 0
        self.offer = {"asset": self.invoice_asset, "price": 1, "provider": self.provider,
                      "sponsorship": 2 * self.fee_grains}
        self.buy = {"offer": self.offer_id, "request": [4] * 48, "max_price": 1, "valid_until": 10}
        self.order_id = [5] * 32
        self.purchase = {"provider": self.provider, "buyer": self.buyer, "deadline": 10,
                         "refund_fee": self.fee_grains}
        signer = patch("sdk_wallet.local", side_effect=self.local)
        signer.start()
        self.addCleanup(signer.stop)

    def local(self, wallet, command, *args, **kwargs):
        if command == "address":
            self.assertEqual(args[0], "buyer.key" if self.signer == self.buyer else "provider.key")
            return {"account": bytes(self.signer).hex()}
        if command == "hash-call":
            self.assertEqual(kwargs["data"], {"Service": {"Buy": self.buy}})
            return "ab" * 32
        self.fail(f"unexpected local wallet command {command}")

    def query(self, query, block):
        self.assertEqual(block, "snapshot")
        if query == "Supply":
            return {"fee": self.fee_grains}
        name, args = next(iter(query.items()))
        if name == "Account":
            self.assertEqual(args["account"], self.signer)
            return {"free": self.free, "nonce": 7}
        if name == "Offer":
            self.assertEqual(args["id"], self.offer_id)
            return self.offer
        if name == "Purchase":
            self.assertEqual(args["id"], self.order_id)
            return self.purchase
        if name == "Holding":
            self.assertEqual(args["account"], self.buyer)
            return {"balance": self.holdings[bytes(args["asset"])]}
        if name == "FeeQuote":
            self.assertEqual(args["payer"], self.buyer)
            return {"tokens_sold": self.fee_grains, "native_change": 0}
        if name == "Grant":
            self.assertEqual(args, {"sponsor": self.provider, "worker": self.buyer, "nonce": 7})
            return [[171] * 32, 10]
        self.fail(f"unexpected holder query {name}")

    def book(self, asset):
        return {"Book": {"asset": asset, "min_price": 1, "max_tokens": self.fee_grains,
                         "max_change": 0, "valid_until": 10}}

    def action(self, fee):
        return {"Paid": {"fee": fee, "call": {"Service": {"Buy": self.buy}}}}

    def assert_rejected(self, action, reason):
        key = "buyer.key" if self.signer == self.buyer else "provider.key"
        with self.assertRaisesRegex(ValueError, reason):
            self.chain.send(key, action)
        self.chain.submit.assert_not_called()

    def test_invoice_and_book_fee_share_the_last_grain(self):
        action = self.action(self.book(self.invoice_asset))
        self.holdings[b"SCI"] = self.fee_grains
        self.assert_rejected(action, "insufficient subnet grains")
        self.holdings[b"SCI"] += 1
        quote = self.chain.prepare("buyer.key", action, finalized=False)
        self.chain.head.assert_called_with(False)
        self.assertEqual(quote["invoice"]["grains"], 1)
        self.assertEqual(quote["fee_quote"]["tokens_sold"], self.fee_grains)

    def test_other_fee_sources_leave_exact_invoice_balance_spendable(self):
        for fee in (self.book(self.fee_asset), "Native", {"Grant": {"sponsor": self.provider}}, "Service"):
            with self.subTest(fee=fee):
                self.free = self.fee_grains if fee == "Native" else 0
                action = self.action(fee)
                self.holdings[b"SCI"] = 0
                self.assert_rejected(action, "insufficient subnet grains")
                self.holdings[b"SCI"] = 1
                self.assertEqual(self.chain.prepare("buyer.key", action)["invoice"]["grains"], 1)

    def test_provider_and_offer_limits_are_checked_before_signing(self):
        action = self.action("Service")
        self.offer["provider"] = self.buyer
        self.assert_rejected(action, "buyer must differ")
        self.offer["provider"] = self.provider
        self.offer["sponsorship"] -= 1
        self.assert_rejected(action, "insufficient service sponsorship")
        self.offer["sponsorship"] += 1
        self.buy["valid_until"] = 9
        self.assert_rejected(action, "expired or repriced offer")

    def test_delivery_checks_provider_and_last_eligible_block(self):
        action = {"Paid": {"fee": "Native", "call": {"Service": {"Deliver": {
            "order": self.order_id, "result": [4] * 48, "buyer_acceptance": {}}}}}}
        self.free = self.fee_grains
        self.assert_rejected(action, "only the provider")
        self.signer = self.provider
        self.assertEqual(self.chain.prepare("provider.key", action)["action"], action)
        action["Paid"]["fee"] = "Service"
        self.assert_rejected(action, "sponsorship unavailable for delivery")
        action["Paid"]["fee"] = "Native"
        self.purchase["deadline"] = 9
        self.assert_rejected(action, "delivery window expired")
        self.purchase = None
        self.assert_rejected(action, "purchase is closed")

    def test_refund_checks_buyer_first_eligible_block_and_reserve(self):
        action = {"Paid": {"fee": "Service", "call": {"Service": {"Refund": {"order": self.order_id}}}}}
        self.assert_rejected(action, "before the deadline passes")
        self.purchase["deadline"] = 9
        self.signer = self.provider
        self.assert_rejected(action, "only the buyer")
        self.signer = self.buyer
        self.assertEqual(self.chain.prepare("buyer.key", action)["action"], action)
        self.purchase["refund_fee"] = 0
        self.assert_rejected(action, "no reserved refund fee")
        action["Paid"]["fee"] = self.book(self.fee_asset)
        self.assertEqual(self.chain.prepare("buyer.key", action)["action"], action)
        self.purchase = None
        self.assert_rejected(action, "purchase is closed")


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
                return {"nonce": 3, "height": 5, "block": "old", "account": [1] * 32, "action": action}

            def submit(self, signed):
                return signed

            def wait(self, signed, since, finalized=True, parent=None):
                return {"block": "0x123", "receipt": receipt}

        return Responder()

    @patch("sdk_wallet.local", return_value={"account": "01" * 32, "nonce": 3})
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

    def test_signer_or_nonce_change_aborts_before_broadcast(self):
        chain = self.chain(None)
        action = {"Bond": {"amount": 7}}
        for account, nonce in [("02" * 32, 3), ("01" * 32, 4)]:
            with patch("sdk_wallet.local", return_value={"account": account, "nonce": nonce}), \
                    patch.object(chain, "submit") as submit:
                with self.assertRaisesRegex(ValueError, "differs from preflight"):
                    chain.send("own.key", action)
                submit.assert_not_called()

    @patch("sdk_wallet.local", return_value={"account": "01" * 32, "nonce": 3})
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

    def finalized_chain(self, heads):
        block_hash = lambda n: "0x" + f"{n:064x}"
        blocks = {
            block_hash(n): {"block": {"header": {"number": hex(n), "parentHash": block_hash(n - 1)},
                                      "extrinsics": []}}
            for n in range(4, 9)
        }
        signed = {"extrinsic": "0x0102", "tx_id": "00" * 32,
                  "extrinsic_hash": "0x" + hashlib.blake2b(bytes([1, 2]), digest_size=32).hexdigest()}
        blocks[block_hash(7)]["block"]["extrinsics"] = [signed["extrinsic"]]
        tips = iter(heads)

        def rpc(method, *args):
            if method == "chain_getFinalizedHead":
                n = next(tips)
                return None if n is None else block_hash(n)
            self.assertIsNotNone(args[0], "an unspecified hash would read the best chain")
            if method == "chain_getBlockHash":
                # An unavailable or stale best-chain height index.
                return None if args[0] == 5 else block_hash(88)
            block = blocks.get(args[0])
            if method == "chain_getHeader":
                return block["block"]["header"] if block is not None else None
            if method == "chain_getBlock":
                return block
            self.fail(f"unexpected RPC {method}")

        c = object.__new__(sdk_wallet.Chain)
        c.call, c.query, c.timeout = Mock(side_effect=rpc), Mock(return_value={"fee": 1_000_000}), 2
        return c, signed, blocks, block_hash

    @patch("sdk_wallet.time.sleep")
    def test_finalized_receipt_uses_exact_ancestor_across_polls(self, _):
        c, signed, _, h = self.finalized_chain([6, 8])
        observed = c.wait(signed, 4, parent=h(4))
        self.assertEqual((observed["height"], observed["block"], observed["finalized"]), (7, h(7), True))
        c.query.assert_called_once_with({"Receipt": {"tx": [0] * 32}}, h(7))
        self.assertFalse(any(call.args[0] == "chain_getBlockHash" for call in c.call.call_args_list))
        self.assertEqual([call.args[1] for call in c.call.call_args_list if call.args[0] == "chain_getBlock"],
                         [h(5), h(6), h(7)])

    def test_unavailable_or_disconnected_finalized_history_returns_no_receipt(self):
        for problem in ("missing head hash", "missing ancestry", "wrong height", "wrong parent"):
            c, signed, blocks, h = self.finalized_chain([None if problem == "missing head hash" else 8])
            if problem == "missing ancestry":
                del blocks[h(7)]
            elif problem == "wrong height":
                blocks[h(7)]["block"]["header"]["number"] = "0x6"
            elif problem == "wrong parent":
                blocks[h(7)]["block"]["header"]["parentHash"] = h(66)
            with self.subTest(problem=problem), self.assertRaises(ValueError):
                c.wait(signed, 6, parent=h(6))
            c.query.assert_not_called()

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
