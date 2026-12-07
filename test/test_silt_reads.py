from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/clients"))
from silt_reads import SiltReads


class SiltReadsTests(unittest.TestCase):
    def setUp(self):
        self.transport = Mock()
        self.transport._snapshot.return_value = (19, "finalized19")
        self.client = SiltReads(self.transport, block=19)
        self.chain = self.transport.chain
        self.chain.call.return_value = {"specName": "silt-sdk", "specVersion": 28}
        self.chain.account.side_effect = {"5Hot":[3], "5Other":[5], "bittensor:5Hot":[4],
                                          "bittensor:5Cold":[7]}.__getitem__
        self.assets = {2:[90], 5:[67], 8:[65]}

        def query(q, h):
            self.assertEqual(h, "finalized19")
            name, params = next(iter(q.items()))
            if name == "SubnetSymbol":
                return self.assets.get(params["netuid"])
            if name == "Subnets":
                if params["after"] is None:
                    return {"ids":[[90]], "next_after":[90]}
                return {"ids":[[67], [65]], "next_after":None}
            if name == "Neurons":
                rows = {90:[(5,[3],[4])], 65:[(0,None,[3])]}
                return [dict(uid=i,hot_public=pub,hotkey=key) for i,pub,key in rows.get(params["asset"][0], ())]
            if name == "Netuid":
                return next(n for n,a in self.assets.items() if a == params["asset"])
            if name == "WeightCommitments":
                self.assertEqual(params["validator"], [0]*32)
                return {"policy":{"period": 2 if params["asset"] == [90] else 0}}
            if name == "SubnetPosition":
                self.assertEqual(params, {"asset":[90], "holder":[7], "validator":[4]})
                return {"stake":1000000003}
            self.fail(f"unknown query {name}")

        self.chain.query.side_effect = query

    def test_typed_and_named_reads_share_one_finalized_hash(self):
        c = self.client
        self.assertEqual(c.neurons.uid("5Hot",8), 0)
        self.assertEqual(c.read("uid",hotkey_ss58="5Hot",netuid=2), 5)
        self.assertIsNone(c.neurons.uid("5Other",2))
        self.assertIsNone(c.neurons.uid("5Hot",90))
        self.assertEqual(c.read("netuids_for_hotkey",hotkey_ss58="5Hot"), [2,8])
        self.assertEqual(c.neurons.netuids_for_hotkey("5Other"), [])
        self.assertTrue(c.subnets.commit_reveal_enabled(2))
        self.assertFalse(c.read("commit_reveal_enabled",netuid=8))
        self.assertEqual(c.read("reveal_period",netuid=2), 2)
        self.assertEqual(c.hyperparameters.reveal_period(8), 0)
        self.transport._snapshot.assert_called_once_with(19)

    def test_stake_preserves_every_grain_and_uses_linked_identities(self):
        fake = Mock()
        fake.Balance.from_rao.side_effect = lambda grains,netuid: (grains,netuid)
        with patch.dict(sys.modules, {"bittensor.utils.balance":fake}):
            c = self.client
            self.assertEqual(c.staking.get("5Cold","5Hot",2), (1000000003,2))
            self.assertEqual(c.staking.stake("5Cold","5Hot",2), (1000000003,2))
            self.assertEqual(c.read("stake",coldkey_ss58="5Cold",hotkey_ss58="5Hot",netuid=2), (1000000003,2))

    def test_native_stake_reads_use_the_same_finalized_hash_and_silt_addresses(self):
        self.chain.call.return_value = {"specName": "silt-pq", "specVersion": 32}
        self.chain.account.side_effect = {"5Cold": [7], "5Hot": [4]}.__getitem__
        fake = Mock()
        fake.Balance.from_rao.side_effect = lambda grains, netuid: (grains, netuid)
        with patch.dict(sys.modules, {"bittensor.utils.balance": fake}):
            self.assertEqual(self.client.staking.get("5Cold", "5Hot", 2), (1000000003, 2))
        self.chain.call.assert_called_once_with("state_getRuntimeVersion", "finalized19")

    def test_rejects_unknown_names_root_and_unexpected_arguments(self):
        c = self.client
        for name in ("state_call", "chain_getBlockHash", "get", "__dict__"):
            with self.assertRaises(ValueError):
                c.read(name)
        with self.assertRaises(ValueError):
            c.hyperparameters.reveal_period(0)
        with self.assertRaises(TypeError):
            c.read("uid",hotkey_ss58="5Hot",netuid=2,unverified=True)
        self.chain.query.assert_not_called()
