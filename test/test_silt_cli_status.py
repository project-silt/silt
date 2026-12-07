"""Status reads delegate trust to the genesis-pinned node and distinguish votes from election."""
import hashlib
import struct
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
from silt_cli_status import IMMATURE_PREFIX, MIN_LAUNCH_KEY, consensus, format_status, launch_params, pending_rewards, status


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

        self.storage_reads = []
        self.mining_rows = {}
        if best:
            self.add_reward(min(best, 32) + 1, ACCOUNT, 250_000_000)

    def add_reward(self, unlock, miner, grains):
        # Map iteration follows hashed keys, independently of chronological unlock order.
        suffix = (2**64 - 1 - unlock).to_bytes(8, "big") + unlock.to_bytes(4, "little")
        self.mining_rows[IMMATURE_PREFIX + suffix.hex()] = as_hash(miner + grains.to_bytes(8, "little"))

    def head(self, finalized):
        n = self.final if finalized else self.best
        return n, h(n)

    def call(self, method, *args):
        if method == "state_getKeysPaged":
            prefix, page_size, after, block = args
            assert prefix == IMMATURE_PREFIX
            self.storage_reads.append((method, block))
            return sorted(key for key in self.mining_rows if after is None or key > after)[:page_size]
        if method == "state_queryStorageAt":
            keys, block = args
            self.storage_reads.append((method, block))
            return [{"block": block, "changes": [[key, self.mining_rows[key]] for key in reversed(keys)]}]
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
        assert what == {"Account": {"account": list(self.account)}}
        return {"free": 250_000_000, "nonce": 0, "stake": {
            "bonded": self.bond, "nomination": [700, []], "signing_key": list(signer(PUBLIC)),
            "suspended_until_generation": None, "active_exposure": 0}}


class StatusTests(unittest.TestCase):
    def test_vote_reward_height_depends_on_runtime(self):
        from silt_cli_status import decode_bonded_status
        height = 400022
        owner = signer(PUBLIC)
        roster = as_hash(b"\x00\x04" + struct.pack("<H", len(PUBLIC) * 4 + 1) + PUBLIC)
        credits = as_hash(struct.pack("<I", height) + b"\x04" + owner + struct.pack("<Q", 17))
        for version, vote_height in ((43, height - 1), (44, height - 3)):
            with self.subTest(version=version):
                view = decode_bonded_status(roster, credits, height, owner.hex(), runtime_version=version)
                self.assertEqual(view["voteHeight"], vote_height)
                self.assertEqual(view["grossVoteRewardGrains"], 17)

    def test_scheduled_voting_key_uses_next_height_and_original_payment_account(self):
        from silt_cli_status import decode_bonded_status
        owner, incoming = signer(PUBLIC), signer(OTHER_PUBLIC)
        def key(raw):
            return struct.pack("<H", (len(raw) << 2) + 1) + raw
        rotation = {"votingChange": as_hash(struct.pack("<I", 400009) + key(OTHER_PUBLIC))}
        for height, public in ((400007, PUBLIC), (400008, OTHER_PUBLIC), (400012, OTHER_PUBLIC)):
            with self.subTest(height=height):
                roster = as_hash(b"\x00\x04" + key(public))
                credits = as_hash(struct.pack("<I", height) + b"\x04" + owner + struct.pack("<Q", 23))
                status = decode_bonded_status(roster, credits, height, owner.hex(), runtime_version=45, rotation=rotation)
                self.assertTrue(status["accountEligible"])
                self.assertEqual(status["nextVotingKeyId"], (owner if height == 400007 else incoming).hex())
                self.assertEqual(status["grossVoteRewardGrains"], 23)
                self.assertEqual(status["voteHeight"], height - 3)

    def test_pruned_finalized_state_only_permits_a_mining_snapshot(self):
        for best, final, pruned_at in ((18, 0, "state_getRuntimeVersion"), (28, 20, "state_call"),
                                       (33, 32, "state_getRuntimeVersion"), (39, 38, "state_call")):
            with self.subTest(best=best, final=final, pruned_at=pruned_at):
                node = Node(best, final)
                read = node.call

                def call(method, *params):
                    if method == pruned_at and params[-1] == h(final):
                        raise ValueError("Client error: Api called for an unknown Block: State already discarded")
                    return read(method, *params)

                node.call = call
                if best > 32:
                    with self.assertRaisesRegex(ValueError, "finalized state has been pruned"):
                        status(node, ACCOUNT.hex())
                    self.assertEqual(node.account_reads, [])
                else:
                    report = status(node, ACCOUNT.hex())
                    self.assertEqual(report["snapshot"], {"height": best, "hash": h(best), "finalized": False})
                    self.assertEqual(report["finalized"]["height"], final)
                    self.assertEqual(report["phase"], "PoW")
                    self.assertEqual(node.account_reads, [h(best)])

    def test_other_finalized_errors_are_reported(self):
        node = Node(18, 0)
        def fail(method, *params):
            self.assertEqual((method, params), ("state_getRuntimeVersion", (h(0),)))
            raise ValueError("RPC access denied")
        node.call = fail
        with self.assertRaisesRegex(ValueError, "RPC access denied"):
            status(node, ACCOUNT.hex())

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
        self.assertIn(f"Genesis hash    {GENESIS}", format_status(view))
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

    def test_all_outstanding_rewards_across_pages_and_fee_inclusive_next(self):
        node = Node(140, 0)
        node.mining_rows.clear()
        other = bytes([0x55]) * 32
        for i in range(140):
            node.add_reward(513 + i, ACCOUNT if i % 3 == 0 else other, 250_000_000 + i + 1)
        result = pending_rewards(node, ACCOUNT.hex(), 140, h(140), 512, None)
        expected = [{"height": 513 + i, "grains": 250_000_000 + i + 1} for i in range(0, 140, 3)]
        self.assertEqual(result["pendingRewards"], expected)
        self.assertEqual(result["immatureGrains"], sum(row["grains"] for row in expected))
        self.assertTrue(result["maturityScanComplete"])
        self.assertEqual((result["nextMaturityHeight"], result["nextMaturityGrains"]), (513, 250_000_001))
        self.assertEqual({block for _, block in node.storage_reads}, {h(140)})
        self.assertEqual(len(node.storage_reads), 4)

    def test_post_handoff_reward_then_final_drain(self):
        node = Node(105, 105)
        node.mining_rows.clear()
        node.add_reward(107, ACCOUNT, 150_000_009)
        view = pending_rewards(node, ACCOUNT.hex(), 105, h(105), 100, 7)
        self.assertEqual(view["nextMaturityGrains"], 150_000_009)
        self.assertEqual(view["maturityCheckedThrough"], 107)
        self.assertEqual(pending_rewards(node, "00" * 32, 105, h(105), 100, 7)["immatureGrains"], 0)
        node.storage_reads.clear()
        node.mining_rows.clear()
        drained = pending_rewards(node, ACCOUNT.hex(), 107, h(107), 100, 7)
        self.assertEqual((drained["immatureGrains"], drained["nextMaturityHeight"], drained["nextMaturityGrains"]),
                         (0, None, None))
        self.assertEqual(node.storage_reads, [])

    def test_sparse_queue_with_smaller_server_pages(self):
        node = Node(100, 0)
        node.mining_rows.clear()
        for unlock in (101, 151, 200):
            node.add_reward(unlock, ACCOUNT, 250_000_000)
        original = node.call

        def capped(method, *args):
            values = original(method, *args)
            return values[:2] if method == "state_getKeysPaged" else values

        node.call = capped
        view = pending_rewards(node, ACCOUNT.hex(), 100, h(100), 100, None)
        self.assertEqual(view["immatureGrains"], 750_000_000)
        self.assertEqual([row["height"] for row in view["pendingRewards"]], [101, 151, 200])
        self.assertEqual(len(node.storage_reads), 5)

    def test_incomplete_or_wrong_block_page_never_presents_partial_total(self):
        node = Node(9, 0)
        read = node.call
        for rows in ([{"block": h(9), "changes": []}], [{"block": h(10), "changes": []}]):
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                node.call = lambda method, *args: rows if method == "state_queryStorageAt" else read(method, *args)
                pending_rewards(node, ACCOUNT.hex(), 9, h(9), 1, None)
        node.call = read
        node.add_reward(8, ACCOUNT, 250_000_000)
        with self.assertRaisesRegex(ValueError, "unlock height"):
            pending_rewards(node, ACCOUNT.hex(), 9, h(9), 1, None)

    def test_malformed_consensus_state_is_rejected(self):
        node = Node(10, 0)
        for data in ("0xff", "0x000002", consensus_wire(10) + "00", "0x000000fc"):
            with self.subTest(wire=data):
                node.call = lambda *args: data
                with self.assertRaises(ValueError):
                    consensus(node, h(10))


if __name__ == "__main__":
    unittest.main()
