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

V1 = "0x3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b"
B400 = "0x" + "cd" * 32


EXPORT_SHA = "11" * 32


def pred(v1=V1, height=400_000, block=B400, export_sha=EXPORT_SHA):
    r = (bytes([1]) + bytes.fromhex(v1[2:]) + height.to_bytes(4, "little") + bytes.fromhex(block[2:])
         + b"\x00" * 32 + bytes.fromhex(export_sha) + b"\x22" * 32)
    return "0x" + r.hex()


def case(chain="silt-mainnet-v2", height=400_000, v1=V1, record=None):
    export = {"source": {"genesis_hash": v1, "block_hash": B400, "block_number": height}}
    top = {"0x3a636f6465": "0x00",
           "0x" + mgm.PREDECESSOR_KEY.hex(): record or pred(v1=v1, height=height)}
    raw = {"id": chain, "genesis": {"raw": {"top": top, "childrenDefault": {}}}}
    g = mgm.genesis_hash_of(raw)
    report = {"genesis_hash": g, "export_sha256": "11" * 32, "raw_spec_sha256": "22" * 32, "chain_id": chain,
              "old_chain": {"genesis_hash": v1, "block_hash": B400, "block_number": height}}
    return export, raw, report


class Manifest(unittest.TestCase):
    def test_mainnet_exact_bytes(self):
        export, raw, report = case()
        m = mgm.manifest(export, "11" * 32, raw, "22" * 32, report, 1)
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
            mgm.manifest(export, "11" * 32, raw, "22" * 32, report, 1)

    def test_rehearsal_gets_the_rehearsal_format(self):
        export, raw, report = case(chain="silt-v2-rehearsal-h5", height=190_770)
        m = mgm.manifest(export, "11" * 32, raw, "22" * 32, report, 1)
        self.assertEqual(m["format"], "silt-rehearsal-genesis-v1")

    def test_other_chains_and_report_mismatches_are_refused(self):
        export, raw, report = case(chain="silt-testnet")
        with self.assertRaises(mgm.ManifestError):
            mgm.manifest(export, "11" * 32, raw, "22" * 32, report, 1)
        export, raw, report = case()
        report["raw_spec_sha256"] = "33" * 32
        with self.assertRaises(mgm.ManifestError):
            mgm.manifest(export, "11" * 32, raw, "22" * 32, report, 1)

    def test_sequence_is_required_and_at_least_1(self):
        export, raw, report = case()
        self.assertEqual(mgm.manifest(export, "11" * 32, raw, "22" * 32, report, 2)["sequence"], 2)
        for bad in (0, -1, None, "1", True, 1.0):
            with self.assertRaises(mgm.ManifestError):
                mgm.manifest(export, "11" * 32, raw, "22" * 32, report, bad)
        with self.assertRaises(SystemExit):
            mgm.main(["--export", "e", "--raw-spec", "r", "--report", "p"])  # no --sequence

    def test_mainnet_pins_v1_genesis(self):
        other = "0x" + "ee" * 32
        export, raw, report = case(v1=other)
        with self.assertRaises(mgm.ManifestError):
            mgm.manifest(export, "11" * 32, raw, "22" * 32, report, 1)

    def test_predecessor_record_must_match(self):
        for record in (pred(height=399_999), pred(block="0x" + "99" * 32), pred(export_sha="44" * 32),
                       pred(v1="0x" + "ee" * 32)):
            export, raw, report = case(record=record)
            with self.assertRaises(mgm.ManifestError):
                mgm.manifest(export, "11" * 32, raw, "22" * 32, report, 1)
        export, raw, report = case()
        del raw["genesis"]["raw"]["top"]["0x" + mgm.PREDECESSOR_KEY.hex()]
        with self.assertRaises(mgm.ManifestError):
            mgm.manifest(export, "11" * 32, raw, "22" * 32, report, 1)


if __name__ == "__main__":
    unittest.main()
