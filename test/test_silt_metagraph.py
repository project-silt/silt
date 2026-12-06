"""Check Silt's worker ABI against stock Bittensor utilities when they are installed."""

import importlib.util
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/clients"))
from silt_subtensor import Metagraph, SiltSubtensor, endpoint_data, subnet_graph


def row(uid, *, weights=(), bonds=()):
    return dict(
        uid=uid,
        hotkey="hot" + str(uid),
        coldkey="cold" + str(uid),
        axon=None,
        stake_grains=2_000_000_000,
        registered=2,
        last_update=11,
        active=True,
        validator_permit=True,
        scores=[2**31, 2**30],
        consensus=65535,
        miner_grains=300_000_000,
        dividend_grains=25_000_000,
        weights=weights,
        bonds=bonds,
        display=dict(emission=100_000_000, incentive=2, dividends=0, validator_trust=32767),
    )


def graph(rows):
    return dict(size=4, netuid=1, symbol="VECTOR", limits=dict(roster=32, permits=32, weight_targets=32), config={"tempo": 10}, through=10, neurons=rows, mechanism_count=2, emissions_split=[70,30])


class WorkerQueries(unittest.TestCase):
    def setUp(self):
        self.s = SiltSubtensor.__new__(SiltSubtensor)
        self.s._snapshot = Mock(return_value=(13, "hash"))
        self.s.chain = Mock()
        self.s.chain.call.return_value = {"specName": "silt-sdk", "specVersion": 17}
        self.s.chain.query.side_effect = lambda q, h: {
            "SubnetSymbol": list(b"VECTOR"),
            "SubnetEpoch": dict(
                config={"tempo": 10}, through=10, members=[{"permitted": False}, None, {"permitted": True}]
            ),
        }[next(iter(q))]

    def test_read_aliases_and_absent_subnet(self):
        self.assertEqual(self.s.get_block_hash(13), "hash")
        self.assertEqual(self.s.get_subnet_validator_permits(1, 13), [False, False, True])
        self.assertEqual((self.s.tempo(1), self.s.blocks_since_last_step(1)), (10, 3))
        self.assertEqual((self.s.min_allowed_weights(1), self.s.max_weight_limit(1)), (0, 1.0))
        self.assertTrue(self.s.subnet_exists(1))
        self.s.chain.query.side_effect = lambda *_: None
        self.assertFalse(self.s.subnet_exists(9001))
        self.assertIsNone(self.s.min_allowed_weights(9001))
        self.assertIsNone(self.s.max_weight_limit(9001))
        self.assertIsNone(self.s.get_subnet_validator_permits(9001))

    def test_public_weight_version_reaches_signed_call(self):
        self.s._epoch = Mock(return_value={"finalized": True})
        self.s.set_weights("key", 1, [3], [1], version_key=7)
        self.assertEqual(
            self.s._epoch.call_args.args[2:],
            ("SetWeightsVersioned", {"weights": [(3, 65535)], "version_key": 7}),
        )
        self.s.set_weights("key", 1, [3], [1])
        self.assertEqual(self.s._epoch.call_args.args[2:], ("SetWeights", {"weights": [(3, 65535)]}))
        with self.assertRaises(ValueError):
            self.s.set_weights("key", 1, [3], [1], version_key=True)

    def test_normal_worker_selects_public_or_timelocked_submission_for_the_active_policy(self):
        self.s.chain.call.return_value = {"specVersion": 18}
        policy = {"period": 0, "pending":[1,2]}
        self.s.chain.query.side_effect = lambda q, h: ([65] if "SubnetSymbol" in q else {"policy":policy})
        self.s._epoch = Mock(return_value={"finalized":True})
        self.assertFalse(self.s.commit_reveal_enabled(1, 13))
        self.s.set_weights("key",1,[3],[4])
        self.assertEqual(self.s._epoch.call_args.args[2], "SetWeights")
        policy.update(period=1,pending=None)
        self.assertTrue(self.s.commit_reveal_enabled(1, 13))
        with patch("silt_timed_grades.encrypted_submission",return_value={"ciphertext":[7]}) as encrypt:
            for mechid in (0,1):
                self.s.set_weights("key",1,[3],[4],version_key=8,mechid=mechid)
                self.assertEqual(encrypt.call_args.args[3:], ([3],[65535],8,13,"hash",mechid,policy))
                name,fields = self.s._epoch.call_args.args[2:]
                self.assertEqual((name,fields), ("CommitTimedWeights",{"ciphertext":[7]}) if not mechid else
                                 ("MechanismGrade",{"mechanism":1,"grade":{"Timed":{"ciphertext":[7]}}}))

    def test_protected_pq_worker_commits_only_a_persisted_row(self):
        from silt_weight_commits import fields_from_file, weight_hash
        self.s.chain.call.return_value = {"specName":"silt-pq", "specVersion":36}
        policy = {"period":1, "pending":None, "epoch":4}
        queue = {"policy": policy, "commits":[]}
        views = {"SubnetSymbol":[65], "WeightCommitments":queue, "MechanismCommitments":queue,
                 "UidLimits":{"current":{"roster":256, "weight_targets":257}}}
        self.s.chain.query.side_effect = lambda q, h: views[next(iter(q))]
        self.s._epoch = Mock(return_value={"finalized":True})
        wallet = {"account":"03"*32}
        with tempfile.TemporaryDirectory() as tmp, patch("silt_timed_grades.seal") as seal:
            with self.assertRaisesRegex(ValueError, "save_reveal"):
                self.s.set_weights(wallet, 1, [3], [4])
            with self.assertRaisesRegex(ValueError, "Quicknet timelocks are disabled"):
                self.s.commit_timelocked_weights(wallet, 1, [3], [4])
            for lane in (0, 1):
                target = Path(tmp) / str(lane)
                self.s.set_weights(wallet, 1, [3], [4], mechid=lane, save_reveal=target)
                name, body = self.s._epoch.call_args.args[2:]
                self.assertEqual(name, "MechanismGrade" if lane else "CommitWeights")
                fields = fields_from_file(target, bytes.fromhex(wallet["account"]))
                self.assertEqual(fields["values"], [65535])
                digest = list(weight_hash(1, fields, lane))
                self.assertEqual(body["grade"]["Commit"] if lane else body, {"commit_hash":digest})
                queue["commits"] = [{"epoch":4, "hash":digest}]
                self.s._epoch.reset_mock()
                policy["epoch"] = 4
                with self.assertRaisesRegex(ValueError, "wait for reveal epoch 5"):
                    self.s.reveal_weights(wallet, 1, fields["uids"], fields["values"], fields["salt"], mechid=lane)
                self.s._epoch.assert_not_called()
                policy["epoch"] = 5
                self.s.reveal_weights(wallet, 1, fields["uids"], fields["values"], fields["salt"], mechid=lane)
                self.assertTrue(self.s._epoch.called)
            seal.assert_not_called()

    def test_delegate_commit_uses_grantor_hash_and_revocation_hides_reveal(self):
        from silt_weight_commits import fields_from_file, weight_hash
        signer, grantor = [3] * 32, [9] * 32
        wallet = {"account": bytes(signer).hex()}
        self.s.chain.call.return_value = {"specName": "silt-pq", "specVersion": 37}
        self.s.chain.account.return_value = grantor
        queue = {"policy": {"period": 1, "pending": None, "epoch": 4}, "commits": []}
        views = {"SubnetSymbol": [65], "WeightCommitments": queue, "MechanismCommitments": queue,
                 "UidLimits": {"current": {"roster": 256, "weight_targets": 257}}, "MechWeightDelegate": signer}
        self.s.chain.query.side_effect = lambda q, at: views[next(iter(q))]
        self.s._epoch = Mock(return_value={"finalized": True})
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "reveal.json"
            self.s.set_weights(wallet, 1, [3], [1], mechid=1, save_reveal=path, for_hotkey="validator")
            name, wire = self.s._epoch.call_args.args[2:]
            fields = fields_from_file(path, grantor)
            digest = list(weight_hash(1, fields, 1))
            self.assertEqual((name, wire), ("CommitMechanismWeightsFor",
                             dict(mechanism=1, hotkey=grantor, commit_hash=digest)))
            queue["commits"].append({"hash": digest, "epoch": 4})
            queue["policy"]["epoch"] = 5
            self.s.reveal_weights(wallet, 1, [3], [65535], fields["salt"], 1, for_hotkey="validator")
            self.assertEqual(self.s._epoch.call_args.args[2:], ("RevealMechanismWeightsFor", dict(fields, mechanism=1)))
            self.s._epoch.reset_mock()
            views["MechWeightDelegate"] = None
            with self.assertRaisesRegex(ValueError, "not the current weight delegate"):
                self.s.reveal_weights(wallet, 1, [3], [65535], fields["salt"], 1, for_hotkey="validator")
            self.s._epoch.assert_not_called()

    def test_v18_grading_queries_use_active_limits_at_the_requested_block(self):
        self.s.chain.call.return_value = {"specVersion": 18}
        active = dict(min_allowed_weights=11, weights_rate_limit=9, max_weights_limit=32768)
        self.s.chain.query.side_effect = lambda q, h: (
            list(b"VECTOR") if "SubnetSymbol" in q else {"active": active, "pending": [dict(active, min_allowed_weights=5), 2]}
        )
        self.assertEqual(self.s.min_allowed_weights(1, 13), 11)
        self.assertEqual(self.s.max_weight_limit(1, 13), 32768 / 65535)
        self.assertEqual(self.s.weights_rate_limit(1, 13), 9)
        self.assertTrue(all(call.args[-1] == "hash" for call in self.s.chain.query.call_args_list))

    def test_mechanism_split_default_pending_active_and_historical_reads(self):
        self.s._snapshot.side_effect = lambda block=None: (block, str(block))
        self.s.chain.call.side_effect = lambda name, block: {"specVersion": 17 if block == "13" else 18}
        shares = [45875, 19660]
        views = {
            "14": {"split": [65535], "pending": [shares, 2]},
            "15": {"split": shares, "pending": [[65535], 3]},
            "16": {"split": [65535], "pending": None},
        }
        self.s.chain.query.side_effect = lambda query, block: (
            (list(b"DUAL") if query["SubnetSymbol"]["netuid"] == 1 else None) if "SubnetSymbol" in query else views[block]
        )
        for height, expected in [(13,None), (14,None), (15,[70,30]), (16,None)]:
            self.assertEqual(self.s.get_mechanism_emission_split(1, block=height), expected)
            self.assertEqual(self.s.get_mechanism_count(1, block=height), 1 if expected is None else 2)
        self.assertIsNone(self.s.get_mechanism_emission_split(9001, block=15))

    def test_nine_and_ten_series_positional_metagraph_arguments(self):
        with patch("silt_subtensor.Metagraph") as build:
            for args, keywords in (
                ((1, False, 12, 0), {}),
                ((1, 0, False, 12), {}),
                ((1, 0), {"lite": False, "block": 12}),
                ((1,), {"lite": False, "block": 12, "mechid": 0}),
            ):
                self.s.metagraph(*args, **keywords)
                build.assert_called_with(self.s, 1, False, 12)
            with self.assertRaises(TypeError):
                self.s.metagraph(1, False, lite=True)
            self.s.metagraph(1, 1)
            build.assert_called_with(self.s, 1, True, None, 1)
            with self.assertRaises(ValueError):
                self.s.metagraph(1, 8)

    def test_serve_uses_actual_axon_version(self):
        axon = Mock(
            external_ip="192.0.2.14",
            external_port=8091,
            wallet=SimpleNamespace(hotkey=SimpleNamespace(ss58_address="public")),
        )
        axon.info.return_value = Mock(version=1003000, protocol=4)
        self.s.chain.account.return_value = [61] * 32
        self.s.chain.query.side_effect = [[1], []]
        self.s._epoch = Mock(return_value={"finalized": True})
        self.s.allow_legacy_plaintext_axons = True
        self.s.serve_axon(1, axon)
        endpoint = self.s._epoch.call_args.args[3]["endpoint"]
        self.assertEqual((endpoint["version"], endpoint["protocol"]), (1003000, 4))

    def test_secondary_epoch_only_shows_rows_for_its_own_completed_work(self):
        chain = Mock()
        chain.call.return_value = {"specName": "silt-sdk", "specVersion": 18, "apis": []}
        address = [3] * 32
        primary_scores = [99, 72]
        member = dict(account=address, registered=15, updated=16, permitted=True, weights=[], bonds=[])
        previous_epoch = dict(through=10, payouts=[[address, 100, 30]])
        state = dict(last=previous_epoch, members=[member], config=dict(activity_cutoff=40), through=10, consensus=[])
        record = dict(uid=0, account=address, axon=None, stake=100, scores=primary_scores)
        terms = dict(through=10, scores=[], metrics=[], payouts=[[address, 50, 20]])
        for completed in (None, terms):
            views = dict(SubnetSymbol=list(b"DUAL"), MechanismEpoch=state, Neurons=[record],
                         ScoringStake=[80], MechanismTerms=completed,
                         Mechanisms={"split":[45875,19660],"pending":[[65535],4]})
            chain.query.side_effect = lambda q, block: views[next(iter(q))]
            chain.reset_mock()
            with patch("silt_subtensor.uid_limits", return_value={"current": {}}), patch(
                "silt_subtensor.local", return_value={"address": "hot"}
            ):
                graph = subnet_graph(chain, 1, 17, "hash", include_metrics=True, mechid=1)
            only = graph["neurons"][0]
            self.assertEqual((graph["mechanism_count"], graph["emissions_split"]), (2,[70,30]))
            self.assertEqual(sum("Mechanisms" in call.args[0] for call in chain.query.call_args_list), 1)
            self.assertEqual(chain.call.call_count, 1)
            self.assertTrue(all(call.args[-1] == "hash" for call in chain.query.call_args_list))
            self.assertEqual(only["scores"], (0, 0))
            self.assertEqual(only["miner_grains"] + only["dividend_grains"], 0)
            self.assertEqual(only["display"], dict(incentive=0, dividends=0, validator_trust=0, emission=0))
            self.assertEqual((only["stake_grains"], only["own_pool_grains"]), (80, 100))

    def test_missing_legacy_metrics_do_not_request_an_unknown_query(self):
        chain = Mock()
        chain.call.return_value = {"specName":"silt-sdk", "specVersion":16, "apis": [["0x72e46ebc44a855fe", 2]]}
        chain.query.side_effect = [[1], {"last": None, "members": [], "config": {}, "through": 11}, []]
        self.assertEqual(subnet_graph(chain, 1, 13, "hash", include_metrics=True)["neurons"], [])
        self.assertEqual(chain.query.call_count, 3)
        chain.call.return_value["apis"][0][1] = 3
        chain.query.side_effect = [[1], {"last": None, "members": [], "config": {}, "through": 11}, [], []]
        subnet_graph(chain, 1, 13, "hash", include_metrics=True)
        self.assertEqual(chain.query.call_args.args, ({"NeuronMetrics": {"asset": [1]}}, "hash"))


@unittest.skipUnless(
    importlib.util.find_spec("bittensor") and importlib.util.find_spec("numpy"),
    "requires optional Bittensor SDK",
)
class StockGraphTests(unittest.TestCase):
    def setUp(self):
        self.s = SiltSubtensor.__new__(SiltSubtensor)
        self.s.network = "silt"
        self.s.chain = Mock()
        self.s._snapshot = Mock(return_value=(13, "hash"))

    def test_bytes_match_stock_weight_and_bond_conversions(self):
        self.s.allow_legacy_plaintext_axons = True
        self.s.chain.call.return_value = {"specName":"silt-sdk", "specVersion":17}
        import numpy as np
        from bittensor.utils.weight_utils import (
            convert_bond_uids_and_vals_to_tensor,
            convert_weight_uids_and_vals_to_tensor,
        )

        rows = [
            row(0, weights=[(2, 1), (3, 7)], bonds=[0, 0, 11, 65535]),
            row(2, weights=[(0, 7), (65535, 11)]),
            row(3, weights=[(65535, 1)]),
        ]
        with patch("silt_subtensor.subnet_graph", return_value=graph(rows)):
            g = Metagraph(self.s, 1, lite=False)
        expected = convert_weight_uids_and_vals_to_tensor(4, [2, 3], [1, 7])
        self.assertEqual(g.W[0].tobytes(), expected.astype(np.float32).tobytes())
        expected = convert_bond_uids_and_vals_to_tensor(4, [2, 3], [11, 65535])
        self.assertEqual(g.B[0].tobytes(), expected.astype(np.float32).tobytes())
        self.assertEqual(g.uids.tolist(), [0, 2, 3])
        self.assertEqual(g.addresses[1], "")
        self.assertEqual(g.addresses[0], g.axons[0].ip_str())
        np.testing.assert_allclose(g.W.sum(axis=1) + g.burn_weights, [1, 0, 1, 1])
        self.assertEqual(g.W[2, 0], np.float32(7 / 18))
        self.assertEqual(g.burn_weights[3], 1)
        self.assertIs(g.S, g.total_stake)
        self.assertIs(g.AS, g.alpha_stake)
        self.assertEqual(g.TS.tolist(), [0, 0, 0, 0])
        self.assertEqual(g.num_uids, 3)
        self.assertEqual((g.mechanism_count, g.emissions_split), (2,[70,30]))
        from bittensor.core import settings

        self.assertEqual(
            g.metadata(), dict(netuid=1, n=4, block=13, network="silt", version=settings.__version__)
        )

    def test_metagraph_never_gives_plain_dendrites_a_current_runtime_dial_target(self):
        miner = row(0)
        miner["axon"] = dict(ip="192.0.2.5", port=8443, ip_type=4, version=1, protocol=4)
        with patch("silt_subtensor.subnet_graph", return_value=graph([miner])):
            for version in (35, 36, 37):
                self.s.chain.call.return_value = {"specName":"silt-pq", "specVersion":version}
                self.s.allow_legacy_plaintext_axons = False
                self.assertIsNone(Metagraph(self.s, 1).axons[0])
                self.s.allow_legacy_plaintext_axons = True
                self.assertEqual(Metagraph(self.s, 1).axons[0] is None, version >= 36)

    def test_upstream_axon_server_is_rejected_even_with_enrolled_wallet_and_ca(self):
        from bittensor import Axon
        axon = Axon.__new__(Axon)
        axon.fast_server = Mock()
        axon.external_ip, axon.external_port, axon.ip = "192.0.2.5", 8443, "127.0.0.1"
        self.s.chain.call.return_value = {"specName":"silt-pq", "specVersion":37}
        with patch("silt_subtensor.local", return_value={"account": "01" * 32}), patch("silt_axon.verify_worker_ca"):
            with self.assertRaisesRegex(ValueError, "upstream Axon"):
                self.s.serve_axon(1, axon, wallet=Path("miner.key"), tls_name="miner.test",
                                  ca_der=b"CA", version=0, protocol=4)
        self.s.chain.query.assert_not_called()

    def test_epoch_display_amount_is_separate_from_settled_earnings(self):
        import numpy as np

        rows = [row(0), row(2)]
        rows[1]["display"] = None
        with patch("silt_subtensor.subnet_graph", return_value=graph(rows)):
            g = Metagraph(self.s, 1)
        self.assertEqual(g.E[0], np.float32(0.1))
        self.assertEqual(g.payout_grains[0], 325_000_000)
        self.assertEqual(g.I[0], np.float32(2 / 65535))
        self.assertEqual(g.Tv[0], np.float32(32767 / 65535))
        self.assertEqual(g.D[0], 0)
        self.assertTrue(np.isnan([g.E[2], g.I[2], g.D[2], g.Tv[2]]).all())
        self.assertEqual(g.payout_grains[2], 325_000_000)
        self.assertIs(g.emission, g.E)
        self.assertIs(g.validator_trust, g.Tv)

    def test_stock_axon_serve_skips_duplicate_advertisement_and_fee(self):
        from bittensor import Axon

        key = [4] * 32
        self.s.chain.call.return_value = {"specName": "silt-sdk", "specVersion": 28}
        wallet = SimpleNamespace(hotkey=SimpleNamespace(ss58_address="work"))
        ep = endpoint_data("192.0.2.4", 8091, 7, 4)
        self.s.chain.account.return_value = key
        self.s.chain.query.side_effect = [[5], [dict(hotkey=key, axon=[12, ep])]]
        axon = SimpleNamespace(
            wallet=wallet,
            external_ip="192.0.2.4",
            external_port=8091,
            info=lambda: SimpleNamespace(version=7, protocol=4),
        )
        self.s._epoch = Mock()
        self.s.allow_legacy_plaintext_axons = True
        self.assertIs(Axon.serve(axon, netuid=1, subtensor=self.s), axon)
        self.s._epoch.assert_not_called()
        for args in ({"certificate": b"TLS"}, {"period": 32}):
            with self.assertRaises(ValueError):
                self.s.serve_axon(1, axon, **args)
        self.s._epoch.assert_not_called()

    def test_stock_worker_preprocesses_grades(self):
        import numpy as np
        from bittensor.utils.weight_utils import process_weights_for_netuid

        self.s.chain.call.return_value = {"specName": "silt-sdk", "specVersion": 17}
        self.s.chain.query.side_effect = lambda q, h: {"SubnetSymbol": [1], "SubnetEpoch": {"members": []}}[
            next(iter(q))
        ]
        g = Mock(n=4)
        ids, weights = process_weights_for_netuid(
            np.array([0, 2, 3]), np.array([0.0, 1.0, 3.0]), 1, self.s, g
        )
        np.testing.assert_array_equal(ids, [2, 3])
        np.testing.assert_allclose(weights, [0.25, 0.75])
        self.s.chain.call.return_value = {"specVersion": 18}
        self.s.chain.query.side_effect = lambda q,h: {"SubnetSymbol":[1], "GradePolicy":{"active":{
            "min_allowed_weights":2, "max_weights_limit":32768, "weights_rate_limit":9}}}[next(iter(q))]
        ids, weights = process_weights_for_netuid(np.array([0,2,3]), np.array([0.0,1.0,3.0]), 1, self.s, g)
        np.testing.assert_array_equal(ids,[2,3])
        np.testing.assert_allclose(weights,[0.5,0.5],atol=2e-5)

    def test_prepare_weights_handles_vacancies_fallback_and_explicit_burn(self):
        import numpy as np

        g = Metagraph.__new__(Metagraph)
        g.n, g.uids = 4, np.array([0, 2, 3])
        g.uid_limits = dict(roster=32, permits=32, weight_targets=32)
        ids, w = g.prepare_weights([0, 1, 2, 3], [0, 0, 0, 0])
        self.assertEqual(ids.tolist(), [0, 2, 3])
        np.testing.assert_allclose(w, [1 / 3, 1 / 3, 1 / 3])
        self.assertEqual(g.prepare_weights([], [], on_empty="clear")[0].size, 0)
        self.assertEqual(g.prepare_weights([1], [1])[0].size, 0)
        ids, w = g.prepare_weights([1, 3, 65535], [8, 1, 3])
        self.assertEqual(ids.tolist(), [3, 65535])
        np.testing.assert_allclose(w, [0.25, 0.75])
        for ids, scores in (([0, 0], [1, 1]), ([9], [1]), ([3], [float("inf")]), ([0], [-1])):
            with self.assertRaises(ValueError):
                g.prepare_weights(ids, scores)
        g.n, g.uids = 0, np.array([], dtype=np.int64)
        self.assertEqual(g.prepare_weights([], [])[0].size, 0)
