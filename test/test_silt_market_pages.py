"""Read-only order paging and finalized-cursor compatibility."""
from argparse import Namespace
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/clients"))
from silt_market_pages import read_page, format_page


class MarketPages(unittest.TestCase):
    block = "0x" + "ab"*32
    old = "0x" + "cd"*32

    def test_new_book_uses_exclusive_cursor_and_same_historical_finalized_hash(self):
        chain = Mock()
        chain.head.return_value = (100,self.block)
        chain.call.side_effect = [{"number":"0x50"},self.old,{"specName":"silt-sdk","specVersion":24}]
        chain.query.return_value = {"last_id":10,"total":9,"orders":[],"next":None}
        args = Namespace(ticker="ALPHA",market_view="book",side="bid",after=[10,4],limit=2,at=self.old)
        result = read_page(chain,args)
        self.assertEqual(result["height"],80)
        chain.query.assert_called_once_with({"BookPage":{"asset":list(b"ALPHA"),"side":"Buy","after":[10,4],"limit":2}},self.old)
        self.assertIn("Standing orders on this side: 9",format_page(result))
        args.at = None
        with self.assertRaisesRegex(ValueError,"--at"):
            read_page(chain,args)

    def test_legacy_pages_keep_price_time_priority_and_account_order(self):
        chain = Mock()
        chain.head.return_value = (90,self.block)
        chain.call.return_value = {"specName":"silt-sdk","specVersion":21}
        owner, other = [1]*32,[2]*32
        def row(i,who,price): return {"id":i,"owner":who,"price":price,"remaining":10}
        chain.query.return_value={"last_id":7,"bids":[row(5,owner,9),row(7,other,9),row(2,owner,5)],
                                 "asks":[row(4,owner,12)]}
        args=Namespace(ticker="ALPHA",market_view="book",side="bid",after=[9,5],limit=1,at=self.block)
        result=read_page(chain,args)
        self.assertEqual([r["id"] for _,r in result["orders"]],[7])
        self.assertEqual(result["next"],[9,7])
        args.market_view,args.after="orders",2
        result=read_page(chain,args,owner)
        self.assertEqual(result["orders"],[("Sell",row(4,owner,12))])
        self.assertEqual(result["next"],4)

    def test_disallows_unfinalized_or_noncanonical_snapshot(self):
        chain=Mock()
        chain.head.return_value=(5,self.block)
        chain.call.side_effect=[{"number":"0x06"}]
        args=Namespace(ticker="ALPHA",market_view="orders",after=None,limit=1,at=self.old)
        with self.assertRaisesRegex(ValueError,"finalized chain"):
            read_page(chain,args,[1]*32)
        chain.query.assert_not_called()

    def test_current_codec_refuses_unknown_runtime_and_nonadvancing_cursor(self):
        chain = Mock()
        chain.head.return_value = (31, self.block)
        args = Namespace(ticker="ALPHA", market_view="book", side="bid", after=None, limit=1, at=None)
        chain.call.return_value = {"specName":"silt-sdk", "specVersion":30}
        with self.assertRaisesRegex(ValueError, "runtime"):
            read_page(chain, args)
        chain.query.assert_not_called()
        chain.call.return_value = {"specName":"silt-sdk", "specVersion":22}
        chain.query.return_value = {"total":2, "last_id":3, "next":[3,1],
                                    "orders":[{"id":2,"owner":[1]*32,"price":3,"remaining":1000}]}
        with self.assertRaisesRegex(ValueError, "cursor"):
            read_page(chain, args)


if __name__ == "__main__":
    unittest.main()
