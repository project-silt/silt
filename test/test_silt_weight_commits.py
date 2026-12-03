import argparse
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/clients"))
from silt_subnet import arguments
from silt_weight_commits import fields_from_file, reveal_fields, wallet_hotkey, weight_hash
from sdk_wallet import Chain
from unittest.mock import Mock, patch


class ManualWeightCommitTests(unittest.TestCase):
    # Substrate's published Alice key. Uses a two-byte SCALE compact vector
    # length for the salt and an explicit little-endian u64 version.
    public = bytes.fromhex("d43593c715fdd31c61141abd04a99fd6822c8558854ccde39a5684e7a56da27d")

    def test_pq_grading_binds_the_native_account_and_rejects_classical_work_keys(self):
        pq = {"specName": "silt-pq", "specVersion": 32}
        legacy = {"specName": "silt-sdk", "specVersion": 28}
        with patch("silt_weight_commits.local", return_value={"account": self.public.hex()}) as address:
            self.assertEqual(wallet_hotkey("wallet", Path("work.key"), pq), self.public)
            address.return_value = {"scheme": "sr25519", "account": "ff"*32, "public_key": self.public.hex()}
            self.assertEqual(wallet_hotkey("wallet", Path("work.key"), legacy), self.public)
            with self.assertRaisesRegex(ValueError, "ML-DSA-65"):
                wallet_hotkey("wallet", Path("work.key"), pq)
        with self.assertRaisesRegex(ValueError, "ML-DSA-65"):
            wallet_hotkey("wallet", object(), pq)

    def test_scale_hash_on_both_sides_of_the_subtensor_id_range(self):
        fields = reveal_fields(self.public, [3, 9], [24, 65535], range(64), 513)
        self.assertEqual(weight_hash(4, fields).hex(), "756e6362072be2242eff64b03b46d1ffd337bee2e2c5372a461715090a8feb45")
        self.assertEqual(weight_hash(70000, fields).hex(), "086c4a05bcb046176fc86adee2e1e73de5db8605e66e89dba2f705d576cd639e")
        self.assertNotEqual(weight_hash(4, fields), weight_hash(65540, fields))

    def test_reveal_file_bounds_and_cli_aliases(self):
        doc = dict(uids=[3], weights=[65535], salt=[1, 2, 3], version_key=513)
        with tempfile.TemporaryDirectory() as tmp:
            file = Path(tmp, "private.json")
            file.write_text(json.dumps(doc))
            self.assertEqual(fields_from_file(file, self.public)["values"], [65535])
            file.write_text(json.dumps({**doc, "salt": [0] * 257}))
            with self.assertRaises(ValueError):
                fields_from_file(file, self.public)
            file.write_text(" " * 65_537)
            with self.assertRaises(ValueError):
                fields_from_file(file, self.public)
        parser = argparse.ArgumentParser()
        arguments(parser.add_subparsers(dest="command"), int)
        for op in ("commit-weights", "reveal-weights"):
            args = parser.parse_args(["subnets", op, "--netuid", "17", "--reveal-file", "private.json"])
            self.assertEqual((args.op, args.netuid, args.reveal_file), (op, 17, "private.json"))

    def test_cannot_change_signer_or_version_without_changing_commitment(self):
        args = ([3], [490], [777], 19)
        a = weight_hash(1, reveal_fields(self.public, *args))
        self.assertNotEqual(a, weight_hash(1, reveal_fields(bytes(32), *args)))
        self.assertNotEqual(a, weight_hash(1, reveal_fields(self.public, *args[:-1], 20)))
        for uids, weights, salt in (([1, 1], [12, 3], []), ([1], [65536], []), ([1], [], [])):
            with self.assertRaises(ValueError):
                reveal_fields(self.public, uids, weights, salt, 0)

    def test_preflight_refuses_obsolete_public_and_revealed_versions_before_fee_quotation(self):
        chain = Mock()
        chain.head.return_value = 102, "final"
        chain.call.return_value = {"specName":"silt-sdk", "specVersion":16, "transactionVersion":1}
        asset = list(b"VECTOR")
        def query(request, block):
            self.assertEqual(block,"final")
            if "Account" in request:
                return {"nonce": 1}
            self.assertEqual(request, {"WeightsVersion":{"asset":asset}})
            return {"minimum":17,"pending":None}
        chain.query.side_effect = query
        for name, extra in (("SetWeights",{}),("SetWeightsVersioned",{"version_key":16}),
                            ("RevealWeights",{"version_key":16})):
            action={"Paid":{"fee":"Native","call":{"Epoch":{name:{"asset":asset,**extra}}}}}
            with self.assertRaisesRegex(ValueError, "minimum of 17"):
                Chain.prepare(chain, None, action, identity={"account":self.public.hex()})
