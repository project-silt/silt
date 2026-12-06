import argparse
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/clients"))
import silt_weights_cli as cli


class ValidatorWeights(unittest.TestCase):
    def setUp(self):
        root = argparse.ArgumentParser()
        cli.arguments(root.add_subparsers(), lambda p: p.add_argument("--dry-run", action="store_true"))
        self.args = root.parse_args("weights set --netuid 2 --uids 2,0,1 --weights 0,2,1 -H score".split())
        self.chain = Mock()
        self.operator = [7] * 32
        self.hotkey = [3] * 32
        self.epoch = {"members": [{"permitted": True}, {}, {}], "config": {"mode": "Yuma"}}
        self.limits = {"min_allowed_weights": 0, "max_weights_limit": 65535, "weights_rate_limit": 0}
        self.policy = {"period": 0, "pending": None}
        self.state = {
            "SubnetSymbol": [83, 78], "Neurons": [{"uid": 0, "hotkey": self.hotkey, "account": self.operator}],
            "SubnetEpoch": self.epoch, "MechanismEpoch": self.epoch, "GradePolicy": {"active": self.limits},
            "WeightsVersion": {"minimum": 0}, "UidLimits": {"current": {"roster": 512, "weight_targets": 64}},
            "WeightCommitments": {"policy": self.policy}, "MechanismCommitments": {"policy": self.policy},
        }
        self.chain.query.side_effect = lambda query, at: self.state[next(iter(query))]

    def build(self, spec=35):
        return cli.build(self.args, self.chain, bytes(self.hotkey).hex(), {"account": bytes(self.hotkey).hex()},
                         104, "A", {"specName": "silt-pq", "specVersion": spec})

    def test_default_plain_and_versioned_rows_use_the_same_pinned_state(self):
        result = self.build()
        self.assertEqual(result["SetWeights"]["weights"], [(0, 65535), (1, 32768)])
        self.assertEqual(self.args.weight_summary["mode"], "public")
        self.assertTrue(all(call.args[1] == "A" for call in self.chain.query.call_args_list))
        self.args.version_key = 19
        self.assertEqual(self.build()["SetWeightsVersioned"]["version_key"], 19)
        self.args.mechanism = 1
        self.assertEqual(self.build()["SetMechanismWeights"]["mechanism"], 1)

    def test_protected_pq_submission_retains_exact_private_preimage(self):
        from silt_weight_commits import fields_from_file, weight_hash
        self.policy["period"] = 2
        with self.assertRaisesRegex(ValueError, "--save-reveal"):
            self.build()
        with tempfile.TemporaryDirectory() as private, patch("silt_timed_grades.encrypted_submission") as timed:
            for lane in (0, 1):
                self.args.mechanism = lane
                self.args.save_reveal = Path(private) / str(lane)
                call = self.build()
                digest = call["MechanismGrade"]["grade"]["Commit"] if lane else call["CommitWeights"]
                fields = fields_from_file(self.args.save_reveal, self.hotkey)
                self.assertEqual(fields["values"], [65535, 32768])
                self.assertEqual(digest["commit_hash"], list(weight_hash(2, fields, lane)))
                self.assertEqual(len(fields["salt"]), 16)
                self.assertEqual(self.args.save_reveal.stat().st_mode & 0o777, 0o600)
                with self.assertRaises(FileExistsError):
                    self.build()
            timed.assert_not_called()
            self.policy["period"] = 0
            with self.assertRaisesRegex(ValueError, "active commit/reveal"):
                self.build()

    def test_cooldown_uses_stable_operator_and_exact_inclusion_height(self):
        self.limits["weights_rate_limit"] = 8
        # Two (mechid, height) records in SCALE, deliberately different.
        self.chain.call.return_value = "0x0800620000000160000000"
        with self.assertRaisesRegex(ValueError, "eligible at block 106"):
            self.build()
        self.assertEqual(self.chain.call.call_args.args[0], "state_getStorage")
        self.args.mechanism = 1
        self.assertIn("SetMechanismWeights", self.build())
        self.assertTrue(self.chain.call.call_args.args[1].endswith(bytes(self.operator).hex()))
        self.chain.call.return_value = None
        self.args.mechanism = 0
        self.assertIn("SetWeights", self.build())

    def test_delegated_cli_uses_grantor_for_both_mechanisms_and_checks_grant_before_saving(self):
        from silt_weight_commits import fields_from_file, weight_hash
        grantor = [9] * 32
        self.args.for_hotkey = "validator-work-address"
        self.chain.account.return_value = grantor
        self.state["Neurons"][0]["hotkey"] = grantor
        self.state["MechWeightDelegate"] = self.hotkey
        with tempfile.TemporaryDirectory() as private:
            for lane in (0, 1):
                self.args.mechanism, self.args.save_reveal = lane, None
                self.policy["period"] = 0
                public = self.build(37)["SetMechanismWeightsFor"]
                self.assertEqual((public["hotkey"], public["mechanism"]), (grantor, lane))
                self.policy["period"] = 1
                self.args.save_reveal = Path(private) / str(lane)
                commit = self.build(37)["CommitMechanismWeightsFor"]
                fields = fields_from_file(self.args.save_reveal, grantor)
                self.assertEqual(commit["commit_hash"], list(weight_hash(2, fields, lane)))
            self.args.save_reveal = Path(private) / "after-replacement"
            for replacement in ([17] * 32, None):
                self.state["MechWeightDelegate"] = replacement
                with self.assertRaisesRegex(ValueError, "current weight delegate"):
                    self.build(37)
                self.assertFalse(self.args.save_reveal.exists())

    def test_key_permit_missing_target_and_version_fail_before_encryption(self):
        self.state["Neurons"] = []
        with self.assertRaisesRegex(ValueError, "not registered"):
            self.build()
        self.state["Neurons"] = [{"uid": 0, "hotkey": self.hotkey, "account": self.operator}]
        self.epoch["members"][0]["permitted"] = False
        with self.assertRaisesRegex(ValueError, "permit"):
            self.build()
        self.epoch["members"][0]["permitted"] = True
        self.epoch["members"][1] = None
        with self.assertRaisesRegex(ValueError, "target UID"):
            self.build()
        self.state["WeightsVersion"]["minimum"] = 4
        with self.assertRaisesRegex(ValueError, "minimum of 4"):
            self.build()

    def test_legacy_single_account_can_grade_and_an_explicitly_retired_key_cannot(self):
        self.state["Neurons"] = [{"uid": 0, "account": self.hotkey}]
        self.assertIn("SetWeights", self.build())
        self.state["Neurons"][0]["hotkey"] = None
        with self.assertRaisesRegex(ValueError, "not registered"):
            self.build()

    def test_designated_owner_may_grade_on_yuma_and_requires_a_permit_on_null(self):
        self.epoch["members"][0]["permitted"] = False
        self.state["SubnetOwnerHotkey"] = {"uid": 0, "hotkey": self.hotkey}
        self.assertIn("SetWeights", self.build(36))
        self.args.mechanism = 1
        self.assertIn("SetMechanismWeights", self.build(36))
        self.policy["period"] = 2
        with tempfile.TemporaryDirectory() as tmp:
            self.args.save_reveal = Path(tmp) / "private"
            self.assertIn("MechanismGrade", self.build(36))
        self.epoch["config"]["mode"] = "Null"
        with self.assertRaisesRegex(ValueError, "permit"):
            self.build(36)
        self.epoch["config"]["mode"] = "Yuma"
        self.state["SubnetOwnerHotkey"]["hotkey"] = [99] * 32
        with self.assertRaisesRegex(ValueError, "permit"):
            self.build(36)

    def test_sdk_quantization_clipping_and_zero_handling(self):
        limits = dict(self.limits, max_weights_limit=30000)
        self.assertEqual(cli.conform([0, 1, 2, 3], [6., 2., 1., 1.], 4, limits),
                         [(0, 65535), (1, 38813), (2, 19407), (3, 19407)])
        rounded = cli.conform([0, 1, 2, 3], [6., 2., 1., 1.], 9, dict(self.limits, max_weights_limit=32768))
        values = [v for _, v in rounded]
        self.assertEqual(max(values), 65535)
        self.assertLessEqual(65535**2, 32768 * sum(values))
        self.assertGreater(65535**2, 32768 * (sum(values) - 1))
        self.assertEqual(cli.conform([0, 1], [1., 0.00000001], 3, self.limits), [(0, 65535)])
        limits = dict(self.limits, min_allowed_weights=2, max_weights_limit=15000)
        self.assertEqual(cli.conform([2], [4.], 2, limits), [(2, 65535)])
        with self.assertRaisesRegex(ValueError, "too few nonzero"):
            cli.conform([2], [4.], 3, limits)

    def test_json_mapping_and_strict_raw_null_rows(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "weights.json"
            path.write_text('{"2": 22, "0": 4}')
            self.assertEqual(cli.inputs(None, None, path), ([0, 2], [4., 22.]))
            path.write_text('{"2": 22, "2": 4}')
            with self.assertRaisesRegex(ValueError, "duplicate UID"):
                cli.inputs(None, None, path)
        self.assertEqual(cli.inputs(None, '{"2":15,"1":1}'), ([1, 2], [1., 15.]))
        for uids, values in [("1,1", "1,1"), ("1", "-1"), ("2", "NaN"), ("2", "inf"),
                             ("1,2", "2"), ("1", "0"), ("65536", "2")]:
            with self.subTest(uids=uids, values=values), self.assertRaises(ValueError):
                cli.inputs(uids, values)
        self.args.raw_u16 = True
        with self.assertRaisesRegex(ValueError, "Null"):
            self.build()
        self.epoch["config"]["mode"] = "Null"
        self.assertEqual(self.build()["SetWeights"]["weights"], [(0, 2), (1, 1)])
        self.args.relative_weights = "0,1,0.25"
        with self.assertRaisesRegex(ValueError, "integers"):
            self.build()

    def test_minimum_coverage_counts_occupied_uids_and_excludes_the_burn_target(self):
        self.limits["min_allowed_weights"] = 32
        self.args.uids, self.args.relative_weights = "0,1,2", "1,1,1"
        result = self.build()["SetWeights"]["weights"]
        self.assertEqual([uid for uid, _ in result], [0, 1, 2])
        self.args.uids = "0,1,65535"
        with self.assertRaisesRegex(ValueError, "registered UIDs"):
            self.build()
        self.args.uids, self.args.relative_weights = "0,1", "1,0"
        self.assertEqual(self.build()["SetWeights"]["weights"], [(0, 65535)])


if __name__ == "__main__":
    unittest.main()
