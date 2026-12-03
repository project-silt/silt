import sys
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/clients"))
from sdk_wallet import check_targets, uid_limits
from silt_subnet import parse_scores
from silt_subtensor import emitted_weights, subnet_graph
from silt_weight_commits import reveal_fields, weight_hash


class ClientUidCapacity(unittest.TestCase):
    def test_runtime_capacity_preflight_and_explicit_burn_column(self):
        client = Mock()
        asset = list(b"VEC")
        old = uid_limits(client, asset, "old", 16)["current"]
        client.query.assert_not_called()
        with self.assertRaisesRegex(ValueError, "32"):
            check_targets([32], old)
        with self.assertRaisesRegex(ValueError, "32"):
            check_targets(list(range(32)) + [65535], old)
        limits = dict(roster=512, permits=64, weight_targets=513)
        client.query.return_value = dict(current=limits)
        current = uid_limits(client, asset, "new", 17)["current"]
        client.query.assert_called_once_with({"UidLimits": {"asset": asset}}, "new")
        targets = list(range(512)) + [65535]
        check_targets(targets, current)
        with self.assertRaisesRegex(ValueError, "below 512"):
            check_targets([512], current)
        row = parse_scores(",".join(f"{'burn' if uid == 65535 else uid}=1" for uid in targets))
        sdk = emitted_weights(targets, [1] * len(targets))
        self.assertEqual([u for u, w in row], [u for u, w in sdk])
        self.assertEqual(sdk[511], (511, 65535))

    def test_compact_commitment_matches_stock_above_255_uids(self):
        try:
            from bittensor.utils.weight_utils import generate_weight_hash
            from bittensor_wallet import Keypair
        except ImportError:
            self.skipTest("stock Bittensor worker SDK unavailable")
        hot = Keypair.create_from_uri("//Alice")
        row = reveal_fields(hot.public_key, [*range(512), 65535], [63] * 513, [7, 12], 99)
        stock = generate_weight_hash(address=hot.ss58_address, netuid=1, uids=row["uids"], values=row["values"],
                                     salt=row["salt"], version_key=row["version_key"])
        self.assertEqual("0x" + weight_hash(1, row).hex(), stock)

    def test_large_metagraph_uses_one_native_ss58_batch_and_keeps_high_uid(self):
        chain = Mock()
        chain.call.return_value = {"specName":"silt-sdk", "specVersion":17}
        asset = list(b"VEC")
        sparse = list(range(32)) + [358]
        accounts = {uid: list(uid.to_bytes(32, "big")) for uid in sparse}
        slots = [None] * 359
        directory = []
        for uid in sparse:
            who = accounts[uid]
            slots[uid] = dict(account=who, registered=1, updated=11, permitted=True, weights=[], bonds=[])
            directory.append(dict(uid=uid, account=who, hotkey=who, coldkey=who, axon=None, stake=0, scores=None))
        def query(q, at):
            self.assertEqual(at,"head")
            return {"SubnetSymbol": asset, "SubnetEpoch": dict(config={"activity_cutoff":10}, last=None,
                    through=10, members=slots, consensus=[]),"Neurons": directory,"UidLimits":dict(
                        current=dict(roster=512, permits=32, weight_targets=513))}[next(iter(q))]
        chain.query.side_effect = query
        with patch("silt_subtensor.local",side_effect=lambda wallet, cmd, data: [bytes(k).hex() for k in data]) as batch:
            g = subnet_graph(chain,1,12,"head")
        self.assertEqual(batch.call_count,1)
        self.assertEqual(g["neurons"][-1]["uid"],358)
        self.assertEqual(g["limits"]["roster"],512)
