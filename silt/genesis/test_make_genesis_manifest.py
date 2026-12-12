"""python3 -I -m unittest discover -s silt/genesis"""
import hashlib
import importlib.util
import json
import os
import sys
import unittest

here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("mgm", os.path.join(here, "make-genesis-manifest.py"))
mgm = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mgm)

V1 = "0x" + "ab" * 32
B400 = "0x" + "cd" * 32


def case(chain="silt-mainnet-v2", height=400_000):
    export = {"source": {"genesis_hash": V1, "block_hash": B400, "block_number": height}}
    raw = {"id": chain, "genesis": {"raw": {"top": {"0x3a636f6465": "0x00"}, "childrenDefault": {}}}}
    g = mgm.genesis_hash_of(raw)
    report = {"genesis_hash": g, "export_sha256": "11" * 32, "raw_spec_sha256": "22" * 32, "chain_id": chain,
              "old_chain": {"genesis_hash": V1, "block_hash": B400, "block_number": height}}
    return export, raw, report


class Manifest(unittest.TestCase):
    def test_mainnet_exact_bytes(self):
        export, raw, report = case()
        m = mgm.manifest(export, "11" * 32, raw, "22" * 32, report)
        data = mgm.encode(m)
        self.assertTrue(data.endswith(b"}\n") and data.count(b"\n") == 1)
        self.assertEqual(list(json.loads(data)), ["format", "sequence", "chain", "genesis_hash", "v1_genesis_hash",
                                                  "v1_height", "v1_block_400000_hash", "export_sha256",
                                                  "raw_spec_sha256"])
        self.assertTrue(data.startswith(b'{"format":"silt-mainnet-genesis-v1","sequence":1,"chain":"silt-mainnet-v2",'))
        self.assertEqual(data, data.lower())

    def test_mainnet_must_be_block_400000(self):
        export, raw, report = case(height=399_999)
        with self.assertRaises(mgm.ManifestError):
            mgm.manifest(export, "11" * 32, raw, "22" * 32, report)

    def test_rehearsal_gets_the_rehearsal_format(self):
        export, raw, report = case(chain="silt-v2-rehearsal-h5", height=190_770)
        m = mgm.manifest(export, "11" * 32, raw, "22" * 32, report)
        self.assertEqual(m["format"], "silt-rehearsal-genesis-v1")

    def test_other_chains_and_report_mismatches_are_refused(self):
        export, raw, report = case(chain="silt-testnet")
        with self.assertRaises(mgm.ManifestError):
            mgm.manifest(export, "11" * 32, raw, "22" * 32, report)
        export, raw, report = case()
        report["raw_spec_sha256"] = "33" * 32
        with self.assertRaises(mgm.ManifestError):
            mgm.manifest(export, "11" * 32, raw, "22" * 32, report)


if __name__ == "__main__":
    unittest.main()
