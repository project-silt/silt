"""Distinguish a mined reorg from inconsistent historical SDK RPC indexes."""

import copy
import hashlib
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/localnet"))
from sdk_checkpoints import observe, verify_paths


def hx(data):
    return "0x" + data.hex()


def checksum(data):
    return hx(hashlib.blake2b(data, digest_size=32).digest())


class Branch:
    def __init__(self):
        self.genesis = hx(bytes(32))
        self.hashes = {22: checksum(b"checkpoint")}
        self.headers = {}
        for height in range(23, 50):
            parent = self.hashes[height - 1]
            root = hashlib.sha256(str(height).encode()).digest()
            xt = bytes([9]) * 32
            digests = []
            if height == 32:
                digests = [
                    b"\x06SILT\x30"
                    + (1000).to_bytes(8, "little")
                    + (1).to_bytes(4, "little"),
                    b"\x05SILT\x20" + bytes(8),
                ]
            fixed = bytes.fromhex(parent[2:]) + bytes([height << 2]) + root + xt
            block = checksum(fixed + bytes([4 * len(digests)]) + b"".join(digests))
            self.hashes[height] = block
            self.headers[block] = {
                "number": hex(height),
                "parentHash": parent,
                "stateRoot": hx(root),
                "extrinsicsRoot": hx(xt),
                "digest": {"logs": [hx(d) for d in digests]},
            }

    def call(self, method, arg=None):
        if method == "chain_getHeader":
            return self.headers[arg]
        if method == "chain_getFinalizedHead" or arg is None:
            return self.hashes[49]
        if method == "chain_getBlockHash":
            return self.hashes[arg]
        raise AssertionError(method)


class HandoffEvidence(unittest.TestCase):
    def setUp(self):
        self.chain = Branch()
        result = observe(self.chain.call)
        self.views = [{"node": i, **copy.deepcopy(result)} for i in range(5)]
        self.groups = [
            {"24": self.chain.hashes[24], "32": self.chain.hashes[32]},
            {"24": checksum(b"other snapshot"), "32": checksum(b"other terminal")},
        ]

    def check(self, live):
        return verify_paths(
            self.views, self.chain.hashes[23], self.groups, live, self.chain.genesis
        )

    def test_third_terminal_requires_live_mode_and_mined_work(self):
        self.assertTrue(self.check(False)["selected_observed_terminal"])
        self.groups[0]["32"] = checksum(b"previous isolated terminal")
        with self.assertRaisesRegex(ValueError, "additional mined terminal"):
            self.check(False)
        self.assertEqual(
            self.check(True)["terminal_relation"], "additional_mined_terminal"
        )
        for view in self.views:
            view["terminal_header"]["digest"]["logs"].pop()
        with self.assertRaisesRegex(ValueError, "missing terminal mining digests"):
            self.check(True)

    def test_both_modes_reject_stale_historical_index_even_if_heads_match(self):
        self.views[1]["indexes"]["32"] = checksum(b"orphan")
        for live in (False, True):
            with (
                self.subTest(live=live),
                self.assertRaisesRegex(ValueError, "node 1 .*at 32"),
            ):
                self.check(live)

    def test_parent_and_hash_of_staking_header_are_required(self):
        for view in self.views:
            view["staking_header"]["stateRoot"] = checksum(b"other state")
        with self.assertRaisesRegex(ValueError, "staking header hash differs"):
            self.check(False)


if __name__ == "__main__":
    unittest.main()
