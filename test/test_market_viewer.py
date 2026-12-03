"""Check the SDK-to-display conversion including integer lots and finalized state."""
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools/market-ui"))
from sdk_market import NativeMarkets, levels


class ViewerTests(unittest.TestCase):
    def test_levels_aggregate_equal_prices_and_preserve_grain_totals_across_lots(self):
        orders = [{"price": 7, "remaining": 300_000}, {"price": 5, "remaining": 100_000},
                  {"price": 7, "remaining": 100_000}]
        book = levels(orders, 100_000, True)
        self.assertEqual(book, [{"price": "0.00007", "quantity": "0.0004", "total": "0.000000028"},
                                {"price": "0.00005", "quantity": "0.0001", "total": "0.000000005"}])
        self.assertEqual(levels(orders, 100_000, False), book[::-1])
        with self.assertRaises(ValueError):
            levels([{"price": 7, "remaining": 1}], 100_000, False)

    def test_v22_view_reads_bounded_depth_on_the_same_finalized_block(self):
        chain = Mock()
        chain.call.return_value = {"specVersion": 22}
        chain.head.return_value = (42, "final")
        def query(request, at):
            self.assertEqual(at, "final")
            if request == "Supply":
                return {"fee": 1_000_000}
            if "Subnet" in request:
                return {"subnet": {"lot_size": 1}}
            fields = request["BookPage"]
            self.assertIsNone(fields["after"])
            self.assertEqual(fields["limit"], 64)
            if fields["side"] == "Sell":
                return {"total": 0, "orders": [], "next": None}
            return {"total": 1_100, "orders": [{"price": 3, "remaining": 1}]*64, "next": [3, 64]}
        chain.query.side_effect = query
        market = NativeMarkets(chain, ["SCI"]).state()["markets"][0]
        self.assertEqual((market["bidOrders"], market["askOrders"]), ("1100", "0"))
        self.assertEqual(market["bids"][0]["quantity"], "0.000000064")

    def test_registry_and_all_books_use_one_finalized_hash_and_refresh_after_new_blocks(self):
        chain = Mock()
        chain.call.return_value = {"specVersion": 21}
        chain.head.side_effect = [(8, "block-a"), (8, "block-a"), (9, "block-b")]
        def query(request, block):
            if request == "Supply":
                return {"fee": 1_000_000}
            key, params = next(iter(request.items()))
            if key == "Subnets":
                ids = [list(b"SCI")] if params["after"] is None else [list(b"VEC")]
                return {"ids": ids, "next_after": ids[0] if params["after"] is None else None}
            if key == "Subnet":
                return {"subnet": {"lot_size": 1000}}
            self.assertEqual(key, "Book")
            return {"asks": [], "bids": []}
        chain.query.side_effect = query
        markets = NativeMarkets(chain)
        first = markets.state()
        self.assertEqual([m["symbol"] for m in first["markets"]], ["SCI", "VEC"])
        self.assertTrue(first["readOnly"])
        self.assertFalse(first["tradeHistoryAvailable"])
        self.assertEqual(first["fee"], "0.001")
        self.assertTrue(all(c.args[1] == "block-a" for c in chain.query.call_args_list))
        chain.query.reset_mock()
        self.assertIs(markets.state(), first)
        chain.query.assert_not_called()
        self.assertEqual(markets.state()["finalizedHash"], "block-b")
        self.assertTrue(all(c.args[1] == "block-b" for c in chain.query.call_args_list))
