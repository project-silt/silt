import argparse
import sys
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/clients"))
from silt_subnet import arguments
from silt_subtensor import SiltSubtensor, emitted_weights, endpoint_data, resolve, subnet_graph


class SubnetCompatibilityTests(unittest.TestCase):
    def test_aliases_pin_identifier_and_still_accept_original_calls(self):
        parser = argparse.ArgumentParser()
        arguments(parser.add_subparsers(dest="command"), int)
        for line, op in (
            ("subnets show --netuid 1", "metagraph"),
            ("subnet register --netuid 2", "enroll"),
            ("subnet set-weights --netuid 1 2=4", "weights"),
            ("subnet weights VECTOR 2=4", "weights"),
        ):
            args = parser.parse_args(line.split())
            self.assertEqual((args.command, args.op), ("subnet", op))
        with self.assertRaises(ValueError):
            resolve(Mock(), -1, "pinned")

    def test_pq_work_key_accepts_its_custody_invitation(self):
        client = SiltSubtensor.__new__(SiltSubtensor)
        client._snapshot = Mock(return_value=(12, "final"))
        client.chain = Mock()
        client.chain.call.return_value = {"specName": "silt-pq", "specVersion": 32}
        cold = [7] * 32
        client.chain.account.side_effect = {"5Cold": cold}.__getitem__
        client.chain.query.side_effect = [list(b"VEC"), {"subnet": {"version": 3}}]
        client._call = Mock(return_value={"finalized": True})
        key = Path("work.key")
        self.assertTrue(client.register(key, 1, custody_address="5Cold", max_admission=10))
        client._call.assert_called_once_with(
            key, 1, "Subnet", "RegisterUid", dict(version=3, proof_nonce=None, coldkey=cold, max_admission=10),
            cold=False, fee="Native",
        )

    def test_endpoint_uses_silt_work_key_and_can_skip_a_duplicate_advertisement(self):
        client = SiltSubtensor.__new__(SiltSubtensor)
        client._snapshot = Mock(return_value=(12, "final"))
        client.chain = Mock()
        client.chain.call.return_value = {"specName": "silt-pq", "specVersion": 32}
        key_file, account = Path("work.key"), bytes([7] * 32)
        axon = SimpleNamespace(external_ip="192.0.2.1", external_port=8091, wallet=object())
        endpoint = endpoint_data(axon.external_ip, axon.external_port, 8, 4)
        client._epoch = Mock(return_value={"finalized": True})
        asset = list(b"VEC")
        client.chain.query.side_effect = [asset, [], asset, [dict(hotkey=list(account), axon=[10, endpoint])]]
        with patch("silt_subtensor.local", return_value={"account": account.hex()}):
            self.assertTrue(client.serve_axon(1, axon, wallet=key_file, version=8, protocol=4))
            self.assertTrue(client.serve_axon(1, axon, wallet=key_file, version=8, protocol=4))
            with self.assertRaisesRegex(ValueError, "ML-DSA-65"):
                client.serve_axon(1, axon, version=8, protocol=4)
        client._epoch.assert_called_once_with(key_file, 1, "ServeAxon", {"endpoint": endpoint},
                                              fee="Native", inclusion=True, final=True)

    def test_pq_register_and_sign_do_not_unlock_bittensor_coldkey(self):
        client = SiltSubtensor.__new__(SiltSubtensor)
        client._snapshot = Mock(return_value=(12, "final"))
        client.chain = Mock()
        client.chain.call.return_value = {"specName": "silt-pq", "specVersion": 32}
        client.chain.query.return_value = list(b"VEC")
        wallet = object()  # Has neither a private coldkey nor a hotkey.
        with self.assertRaisesRegex(ValueError, "ML-DSA-65 work key"):
            client.register(wallet, 1)
        with self.assertRaisesRegex(ValueError, "ML-DSA-65 key file"):
            client.stake_alpha(wallet, 1, "5Val", 42)
        client.chain.prepare.assert_not_called()
        client.chain.send_prepared.assert_not_called()

    def test_canonical_weight_scaling(self):
        self.assertEqual(emitted_weights([2, 4, 1], [1, 4, 0]), [(2, 16384), (4, 65535)])
        self.assertEqual(emitted_weights([2, 3], [0, 0]), [])
        self.assertEqual(emitted_weights([4, 2], [0.5, 1]), [(4, 32768), (2, 65535)])
        for ids, scores in (([1, 1], [1, 1]), ([2], [float("inf")]), ([3], [-1]), ([2], [])):
            with self.assertRaises(ValueError):
                emitted_weights(ids, scores)

    def test_graph_joins_by_uid_and_current_registration_at_one_hash(self):
        c = Mock()
        c.call.return_value = {"specName": "silt-sdk", "specVersion": 16}
        id_a, hot, cold = ([n] * 32 for n in (1, 2, 3))
        ep = endpoint_data("2001:db8::5", 8091, 5)

        def query(q, pinned):
            self.assertEqual(pinned, "hash10")
            return {
                "SubnetSymbol": list(b"VEC"),
                "Neurons": [
                    dict(uid=1, account=id_a, hotkey=hot, coldkey=cold, axon=(9, ep), stake=27, scores=None)
                ],
                "SubnetEpoch": dict(
                    last=dict(through=7, payouts=[(id_a, 5, 6)]),
                    through=7,
                    config=dict(activity_cutoff=8),
                    members=[
                        None,
                        dict(registered=8, updated=8, account=id_a, weights=[], bonds=[], permitted=True),
                    ],
                    consensus=[],
                ),
            }[next(iter(q))]

        c.query.side_effect = query
        with patch("silt_subtensor.local", side_effect=lambda wallet, op, hexkey: {"address": hexkey}):
            g = subnet_graph(c, 1, 10, "hash10")
        (row,) = g["neurons"]
        self.assertEqual(
            (row["uid"], row["hotkey"], row["staking_address"]), (1, bytes(hot).hex(), bytes(id_a).hex())
        )
        self.assertEqual(row["axon"]["ip"], "2001:db8::5")
        self.assertEqual((row["miner_grains"], row["dividend_grains"]), (0, 0))
