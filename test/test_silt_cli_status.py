"""Status reads delegate trust to the genesis-pinned node and distinguish votes from election."""
import hashlib
import struct
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
from silt_cli_status import MIN_LAUNCH_KEY, consensus, format_status, launch_params, pending_rewards, status


def as_hash(data):
    return "0x" + data.hex()


GENESIS = as_hash(bytes(32))
ACCOUNT = bytes([0x11]) * 32
PUBLIC = bytes([0x22]) * 1952
OTHER_PUBLIC = bytes([0x33]) * 1952


def signer(pub):
    return hashlib.sha384(b"silt-ml-dsa-65-account-v9\0" + pub).digest()[:32]


def h(n):
    return as_hash(n.to_bytes(32, "big"))


def vote(pub):
    return struct.pack("<H", (1952 << 2) + 1) + pub + struct.pack("<H", (3309 << 2) + 1) + bytes(3309)


def certificate(n, prepared, committed):
    proposal = bytes(8) + bytes(32) + bytes.fromhex(h(n-1)[2:]) + struct.pack("<Q", n) + bytes.fromhex(h(n)[2:])
    return as_hash(proposal + bytes([len(prepared)*4]) + b"".join(map(vote, prepared))
                   + bytes([len(committed)*4]) + b"".join(map(vote, committed)))


def consensus_wire(height):
    election = b"\x01" + struct.pack("<I", 20) + b"\x01" + struct.pack("<I", 32) if height >= 20 else bytes(2)
    members = b"\x04" + signer(PUBLIC) + struct.pack("<Q", 170_000_000) if height >= 20 else bytes(1)
    return as_hash(election + bytes([int(height > 32)]) + members
                   + struct.pack("<IQIQQIII", 3, 450_000_000, 18000000, 100, 1, 20, 24, 32))


class Node:
    genesis = GENESIS

    def __init__(self, best, final):
        self.best, self.final = best, final
        self.proofs = {}
        self.account = ACCOUNT
        self.bond = 150_000_000
        self.claim = None
        self.body_reads, self.account_reads = [], []

    def head(self, finalized):
        n = self.final if finalized else self.best
        return n, h(n)

    def call(self, method, *args):
        if method == "state_getRuntimeVersion":
            return {"specName": "silt-sdk", "specVersion": 10}
        if method == "system_chain":
            return "Testing"
        if method == "state_getStorage":
            if len(args[0]) == 66:
                return as_hash(struct.pack("<IIIHIQQI", 32, 24, 18000000, 4, 3, 450000000, 150000000, 1))
            return self.claim
        if method == "state_call":
            assert args[:2] == ("SiltApi_consensus_state", "0x")
            return consensus_wire(int(args[2], 16))
        if method == "chain_getBlock":
            slot = int(args[0], 16)
            self.body_reads.append(slot)
            return {"block": {"header": {"number": hex(slot), "parentHash": h(slot-1)}},
                    "justifications": self.proofs.get(slot)}
        raise AssertionError(method)

    def query(self, what, block):
        self.account_reads.append(block)
        if "Maturity" in what:
            return [list(ACCOUNT), 250_000_000]
        assert what == {"Account": {"account": list(self.account)}}
        return {"free": 250_000_000, "nonce": 0, "stake": {
            "bonded": self.bond, "nomination": [700, []], "signing_key": list(signer(PUBLIC)),
            "suspended_until_generation": None, "active_exposure": 0}}


class StatusTests(unittest.TestCase):
    def test_founding_requirement_is_independent_of_ongoing_quorum(self):
        class LaunchNode(Node):
            founding = "0x04000000"

            def call(self, method, *args):
                if method == "state_getRuntimeVersion":
                    return {"specName": "silt-sdk", "specVersion": 28}
                if method == "state_getStorage" and args[0] == MIN_LAUNCH_KEY:
                    return self.founding
                return super().call(method, *args)

        node = LaunchNode(18, 0)
        view = status(node)
        self.assertEqual((view["minimumLaunchValidators"], view["minSigners"]), (4, 3))
        self.assertIn("Launch needs 4", format_status(view))
        node.founding = None
        self.assertEqual(status(node)["minimumLaunchValidators"], 3)

    def test_genesis_param_fields_read_minimum_and_maturity_in_runtime_order(self):
        view = launch_params(Node(18, 0), h(18))
        self.assertEqual(view, {"seats": 4, "minimumBondGrains": 150_000_000, "maturityBlocks": 1})

    def test_rotated_key_signing_for_another_stash_is_not_itself_elected(self):
        node = Node(34, 34)
        node.account = signer(PUBLIC)
        node.bond = 0
        node.claim = as_hash(ACCOUNT)
        node.proofs[34] = [[list(b"SILT"), certificate(34, [OTHER_PUBLIC], [PUBLIC])]]
        view = status(node, node.account.hex())
        self.assertFalse(view["account"]["eligible"])
        self.assertFalse(view["account"]["elected"])
        self.assertEqual(view["account"]["electedBackingGrains"], 0)
        self.assertEqual(view["account"]["signingFor"], ACCOUNT.hex())
        self.assertTrue(view["signing"]["observed"])

    def test_unfinalized_mining_balance_and_election_are_explicit(self):
        node = Node(18, 0)
        view = status(node, ACCOUNT.hex())
        self.assertEqual(view["phase"], "PoW")
        self.assertEqual(view["snapshot"], {"height": 18, "hash": h(18), "finalized": False})
        self.assertEqual(set(node.account_reads), {h(18)})
        self.assertTrue(view["account"]["eligible"])
        self.assertFalse(view["account"]["elected"])
        self.assertEqual(view["account"]["nextMaturityHeight"], 19)
        self.assertEqual(view["account"]["immatureGrains"], 250_000_000)
        self.assertFalse(view["signing"]["observed"])
        self.assertIn("provisional mined tip 18", format_status(view))

    def test_membership_is_independent_of_recent_participation_and_rotation(self):
        node = Node(39, 38)
        node.proofs[38] = [[list(b"SILT"), certificate(38, [OTHER_PUBLIC], [OTHER_PUBLIC])]]
        node.proofs[37] = [[as_hash(b"SILT"), certificate(37, [PUBLIC], [OTHER_PUBLIC])]]
        view = status(node, ACCOUNT.hex())
        self.assertEqual(view["phase"], "PoS")
        self.assertEqual(set(node.account_reads), {h(38)})
        self.assertEqual(node.body_reads, [38, 37])
        self.assertTrue(view["account"]["elected"])
        self.assertEqual(view["signing"]["lastObservedHeight"], 37)
        self.assertEqual(view["signing"]["phases"], ["prepare"])

        node.proofs[37] = None
        view = status(node, ACCOUNT.hex())
        self.assertFalse(view["signing"]["observed"])
        self.assertIsNone(view["signing"]["lastObservedHeight"])
        self.assertEqual(view["signing"]["certificatesRead"], 1)
        self.assertIn("key absent", format_status(view))

    def test_wrong_checkpoint_evidence_rejected(self):
        node = Node(33, 33)
        node.proofs[33] = [[list(b"SILT"), certificate(32, [PUBLIC], [PUBLIC])]]
        with self.assertRaisesRegex(ValueError, "different checkpoint"):
            status(node, ACCOUNT.hex())

    def test_switch_is_reported_after_finality(self):
        node = Node(33, 32)
        view = status(node, ACCOUNT.hex())
        self.assertEqual(view["phase"], "PoW")
        self.assertTrue(view["snapshot"]["finalized"])
        self.assertEqual(set(node.account_reads), {h(32)})

    def test_long_maturity_window_is_bounded_and_partial_total_is_explicit(self):
        node = Node(12, 0)
        result = pending_rewards(node, ACCOUNT.hex(), 12, h(12), 512, None)
        self.assertFalse(result["maturityScanComplete"])
        self.assertEqual(len(node.account_reads), 8)
        self.assertIsNone(result["immatureGrains"])
        self.assertEqual(result["nextMaturityHeight"], 13)

    def test_malformed_consensus_state_is_rejected(self):
        node = Node(10, 0)
        for data in ("0xff", "0x000002", consensus_wire(10) + "00", "0x000000fc"):
            with self.subTest(wire=data):
                node.call = lambda *args: data
                with self.assertRaises(ValueError):
                    consensus(node, h(10))


if __name__ == "__main__":
    unittest.main()
