import argparse
import sys
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/clients"))
from silt_subnet import arguments
from silt_subtensor import emitted_weights, endpoint_data, resolve, subnet_graph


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
