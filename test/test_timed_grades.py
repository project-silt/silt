import argparse
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch
from urllib.error import HTTPError

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/clients"))
from silt_subnet import arguments
from silt_timed_grades import (
    QUICKNET_GENESIS,
    encrypted_submission,
    open_grade,
    pulse_signature,
    relay_one,
    seal,
)

SIG_1000 = "b44679b9a59af2ec876b1a6b1ad52ea9b1615fc3982b19576350f93447cb1125e342b73a8dd2bacbe47e4b6b63ed5e39"


class TimedGrades(unittest.TestCase):
    def test_secondary_relay_preview_decodes_the_shared_scale_response(self):
        from unittest.mock import Mock, patch
        from sdk_wallet import Chain
        chain = Chain.__new__(Chain)
        chain.wallet = "wallet"
        chain.call = Mock(return_value="0x55")
        for result in [None, "validator no longer has a permit"]:
            with patch("sdk_wallet.local", side_effect=["0x33", {"CheckTimedGrade": result}]):
                self.assertEqual(chain.query({"CheckMechanismRelay": {}}, "block"), result)

    @unittest.skipUnless(
        importlib.util.find_spec("bittensor_core") or importlib.util.find_spec("bittensor_drand"),
        "install optional Bittensor timelock bindings for the encryption vector",
    )
    def test_full_513_target_row_and_tampering_against_real_quicknet_signature(self):
        genesis = "0x" + "73" * 32
        uids = [*range(512), 65535]
        scores = [*range(1, 513), 65535]
        envelope = seal(genesis, 67676, bytes(range(32)), uids, scores, 4, 1000)
        fields = open_grade(genesis, 67676, envelope, SIG_1000)
        self.assertTrue(0 < len(envelope["ciphertext"]) <= 4096)
        self.assertEqual((fields["uids"], fields["values"], len(fields["salt"])), (uids, scores, 16))
        with self.assertRaisesRegex(ValueError, "another chain or subnet"):
            open_grade(genesis, 67677, envelope, SIG_1000)
        with self.assertRaisesRegex(ValueError, "another chain or subnet"):
            open_grade("0x" + "17" * 32, 67676, envelope, SIG_1000)
        with self.assertRaisesRegex(ValueError, "signed hash"):
            open_grade(genesis, 67676, {**envelope, "commit_hash": [0] * 32}, SIG_1000)
        # A second encryption of identical grades generates both a fresh salt and ciphertext.
        second = seal(genesis, 67676, bytes(range(32)), uids, scores, 4, 1000)
        self.assertNotEqual(envelope["commit_hash"], second["commit_hash"])
        self.assertNotEqual(envelope["ciphertext"], second["ciphertext"])
        with self.assertRaisesRegex(ValueError, "could not be decrypted"):
            open_grade(genesis, 67676, envelope, "00" * 48)
        secondary = seal(genesis, 67676, bytes(range(32)), uids, scores, 4, 1000, mechanism=2)
        with self.assertRaisesRegex(ValueError, "another mechanism"):
            open_grade(genesis, 67676, secondary, SIG_1000, mechanism=1)
        self.assertEqual(open_grade(genesis, 67676, secondary, SIG_1000, mechanism=2)["values"], scores)

    def test_not_due_never_fetches_a_beacon_or_signs(self):
        chain = Mock()
        chain.head.return_value = 55, "block55"
        chain.query.side_effect = [{"reveal_epoch": 9}, {"policy": {"epoch": 8}}]
        sig = Mock()
        result = relay_one(chain, "relay-key", list(b"VECTOR"), 1, [1] * 32, Mock(), sig)
        self.assertIsNone(result)
        sig.assert_not_called()
        chain.send.assert_not_called()

    def test_wallet_selects_future_beacon_at_the_projected_reveal_epoch(self):
        chain = Mock(genesis="0x" + "12" * 32)
        chain.call.return_value = {"specVersion": 18}
        policy = {"period": 1, "pending": None}
        views = {
            "Netuid": 4,
            "SubnetEpoch": {"config": {"tempo": 8}, "through": 20},
            "WeightCommitments": {"policy": policy},
            "WeightsVersion": {"minimum": 1},
        }
        chain.query.side_effect = lambda query, block: views[next(iter(query))]
        with (
            patch(
                "silt_timed_grades.uid_limits",
                return_value={"current": {"roster": 256, "weight_targets": 257}},
            ),
            patch("silt_timed_grades.wallet_hotkey", return_value=bytes(32)),
            patch("silt_timed_grades.time.time", return_value=QUICKNET_GENESIS + 999 * 3),
            patch("silt_timed_grades.seal") as sealed,
        ):
            for current, period, expected in [(26, 1, 1002), (27, 1, 1009), (27, 2, 1017), (28, 1, 1008)]:
                policy["period"] = period
                encrypted_submission(chain, [65], "key", [1], [1], 1, current, "hash", mechanism=2)
                self.assertEqual(sealed.call_args.args[-2:], (expected, 2))

    def test_one_shot_relay_waits_for_an_unpublished_beacon_without_signing(self):
        chain = Mock()
        chain.head.return_value = 55, "block55"
        chain.query.side_effect = [{"reveal_epoch": 9, "round": 12}, {"policy": {"epoch": 9}}]
        sig = Mock(side_effect=HTTPError("https://example.invalid", 425, "Too Early", {}, None))
        self.assertIsNone(relay_one(chain, "relay-key", list(b"VECTOR"), 1, [1] * 32, Mock(), sig))
        sig.assert_called_once_with(12)
        chain.send.assert_not_called()

    def test_pulse_file_must_be_for_the_requested_round_and_size_bounded(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp, "1000.json")
            path.write_text(json.dumps({"round": 1001, "signature": SIG_1000}))
            with self.assertRaisesRegex(ValueError, "wrong Quicknet"):
                pulse_signature(1000, tmp)
            path.write_bytes(b" " * 4097)
            with self.assertRaisesRegex(ValueError, "too large"):
                pulse_signature(1000, tmp)
            path.write_text(json.dumps({"round": 1000, "signature": SIG_1000}))
            self.assertEqual(pulse_signature(1000, tmp), SIG_1000)

    def test_relay_command_requires_operator_scope(self):
        parser = argparse.ArgumentParser()
        arguments(parser.add_subparsers(dest="command"), int)
        args = parser.parse_args(
            ["subnet", "relay-grades", "--netuid", "123", "--operator", "a", "--operator", "b", "--once"]
        )
        self.assertEqual((args.netuid, args.operator, args.once), (123, ["a", "b"], True))
