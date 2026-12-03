"""Stock SDK return shapes and coldkey authority across linked work-key rotation."""
import asyncio
import sys
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/clients"))
from silt_childkeys import U64_MAX
from silt_subtensor import SiltSubtensor
from silt_async_subtensor import AsyncSiltSubtensor


class ChildKeyTests(unittest.TestCase):
    def setUp(self):
        self.s = object.__new__(SiltSubtensor)
        self.s.chain = Mock(wallet="silt-wallet")
        self.s._snapshot = Mock(return_value=(88, "final"))
        self.s._epoch = Mock(return_value={"height": 89, "finalized": True})
        self.addresses = {"parent": [1]*32, "work": [2]*32, "old-work": [8]*32,
                          "parent-stake": [31]*32, "work-stake": [32]*32}
        self.s.chain.account.side_effect = self.addresses.__getitem__
        self.s.chain.call.return_value = {"specVersion": 18}
        self.family = {"active": {"take": 0, "children": []}, "pending": None}
        self.s.chain.query.side_effect = self.query

    def query(self, query, at):
        self.assertEqual(at, "final")
        kind, fields = next(iter(query.items()))
        if kind == "SubnetSymbol":
            self.assertEqual(fields["netuid"], 7)
            return [65, 65]
        self.assertEqual(fields["asset"], [65, 65])
        if kind == "Neurons":
            return [{"account": [n+30]*32, "hotkey": [n+10]*32, "hot_public": [n]*32} for n in (1, 2)]
        if kind == "ChildKeys":
            self.assertEqual(fields["operator"], self.addresses["parent-stake"])
            return self.family
        if kind == "SubnetEpoch":
            return {"through": 86, "config": {"tempo": 7}}
        if kind == "Mechanisms":
            return {"split": [30000,35535], "pending": [[65535], 4]}
        self.fail(f"unexpected query {kind}")

    def test_active_and_pending_return_external_hotkey_instead_of_stable_stake_account(self):
        children = [[U64_MAX//4, self.addresses["work-stake"]]]
        self.family["pending"] = {"take": 0, "children": children}
        with patch("silt_childkeys.local", return_value=["work"]) as encode:
            self.assertEqual(self.s.get_children("parent", 7, block=88), (True, [], ""))
            self.assertEqual(self.s.get_children_pending(hotkey="parent-stake", netuid=7), ([(0.25, "work")], 93))
            encode.assert_called_with("silt-wallet", "encode-addresses", data=[[2]*32])
            self.family["active"] = self.family["pending"]
            self.assertEqual(self.s.get_children("parent", 7), (True, [(0.25, "work")], ""))
            self.assertEqual(self.s.get_children_pending("parent", 7), ([], 0))
            self.family["pending"] = {"take": 0, "children": []}
            self.assertEqual(self.s.get_children_pending("parent", 7), ([], 93))
        self.assertEqual(self.s.get_children("old-work", 7), (True, [], ""))
        self.assertEqual(self.s.get_mechanism_count(7), 2)

    def test_writes_use_coldkey_and_validate_translated_key_aliases_and_rounding(self):
        for args in [(7, "parent"), ("parent", 7)]:
            result = self.s.set_children("wallet", *args, [(0.5, "work")], wait_for_finalization=False)
            self.assertTrue(result)
            self.s._epoch.assert_called_with("wallet", 7, "SetChildren",
                {"operator": self.addresses["parent-stake"], "children": [[U64_MAX//2, self.addresses["work-stake"]]]},
                cold=True, fee="Native", inclusion=True, final=False)
        self.s._epoch.reset_mock()
        for invalid in ([(0.2,"work"),(0.1,"work-stake")], [(0.3,"parent-stake")], [(1.1,"work")],
                        [(1e-100,"work")], [(float("nan"),"work")]):
            self.assertFalse(self.s.set_children("wallet", netuid=7, hotkey="parent", children=invalid))
        self.assertFalse(self.s.set_children("wallet", 7, "parent", [], mev_protection=True))
        with self.assertRaisesRegex(ValueError, "nonce"):
            self.s.set_children("wallet", 7, "parent", [], period=8, raise_error=True)
        self.s._epoch.assert_not_called()

    def test_authorized_async_call_and_older_runtime_read_defaults(self):
        async def run():
            client = object.__new__(AsyncSiltSubtensor)
            from concurrent.futures import ThreadPoolExecutor
            from unittest.mock import AsyncMock
            client._client = self.s
            client.initialize = AsyncMock(return_value=client)
            with ThreadPoolExecutor(max_workers=1) as executor:
                client._writes = executor
                self.assertEqual(await client.get_mechanism_count(7), 2)
                self.assertEqual(await client.get_children("parent", 7), (True, [], ""))
                self.assertTrue(await client.set_children("wallet", "parent", 7, [(1, "work")]))
        asyncio.run(run())
        self.s.chain.call.return_value = {"specVersion": 17}
        self.assertEqual(self.s.get_mechanism_count(7), 1)
        self.assertEqual(self.s.get_children("parent", 7), (True, [], ""))
        self.assertFalse(self.s.set_children("wallet", 7, "parent", []))
