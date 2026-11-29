import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
from sdk_holder import digest, prepare


class OneGrainPurchase(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        file = Path(tmp.name) / "terms"
        file.write_bytes(b"return agreed data")
        self.args = SimpleNamespace(command="buy", ticker="SCI", provider="provider", buyer="buyer",
                                    terms=file, request=file, offer="offer.json", origin="https://test.invalid", fee="book")
        self.chain = Mock()
        self.chain.head.return_value = (100, "block")
        self.chain.account.side_effect = lambda key: [1 if key == "provider" else 2] * 32
        self.offer = {"price": 1, "asset": list(b"SCI"), "provider": [1]*32, "terms": digest(file),
                      "endpoint": list(self.args.origin.encode()), "window": 120, "sponsorship": 2000000}
        self.held = 1000000
        self.calls = []

        def query(q, block):
            self.assertEqual(block, "block")
            name = q if isinstance(q, str) else next(iter(q))
            self.calls.append(name)
            return {"Offer": self.offer, "Supply": {"fee": 1000000}, "Holding": {"balance": self.held},
                    "FeeQuote": {"tokens_sold": 1000000, "native_change": 0}}[name]

        self.chain.query.side_effect = query
        oid = patch("sdk_holder.object_id", return_value=[3]*32)
        oid.start()
        self.addCleanup(oid.stop)

    def test_book_buyer_keeps_an_invoice_grain_after_the_fee_sale(self):
        with self.assertRaisesRegex(ValueError, "both the invoice and the fee"):
            prepare(self.chain, self.args)
        self.held += 1
        action = prepare(self.chain, self.args)["Paid"]
        self.assertEqual(action["fee"]["Book"]["max_tokens"], 1000000)
        self.assertEqual(action["call"]["Service"]["Buy"]["max_price"], 1)

    def test_sponsor_handles_empty_book_and_needs_two_fees_in_reserve(self):
        self.args.fee, self.held = "sponsored", 1
        self.assertEqual(prepare(self.chain, self.args)["Paid"]["fee"], "Service")
        self.assertNotIn("FeeQuote", self.calls)
        self.offer["sponsorship"] -= 1
        with self.assertRaisesRegex(ValueError, "sponsor purchase and refund"):
            prepare(self.chain, self.args)

    def test_offer_and_origin_must_match_the_buyers_expected_terms(self):
        self.args.origin += "/different"
        with self.assertRaisesRegex(ValueError, "live offer differs"):
            prepare(self.chain, self.args)


if __name__ == "__main__":
    unittest.main()
