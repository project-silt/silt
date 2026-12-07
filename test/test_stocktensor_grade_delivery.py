"""Publication journal recovery with finalized time advanced across a reveal window."""
import hashlib
import json
from pathlib import Path
import sqlite3
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(ROOT / "substrate/clients"), str(ROOT / "substrate/localnet")]
import stocktensor_grade_delivery as delivery

V = "aa"*32
M = "bb"*32
ASSET = list(b"TEST")
SCOPE = dict(validator=V, miner=M, graderUid=1, minerUid=0, netuid=7, genesis="0x"+"00"*32, asset=ASSET)
IMAGE = "sha256:"+"12"*32


def block(n):
    return "0x"+f"{n:064x}"


def work_packet(version=1):
    return dict(scope=SCOPE, workerImage=IMAGE, weights=[[0,65535]], verification="digest", jobs=[1,2,3],
                bundle=dict(epoch=1, scoring_version=version, validator=V, netuid=7, weights={M:"1.000000"}),
                finalizedBeforeRound=[2,block(2)])


class Interrupted(Exception):
    pass


def stop_at(point):
    def checkpoint(mark):
        if mark == point:
            raise Interrupted(mark)
    return checkpoint


class FinalizedChain:
    wallet = "fixture"
    genesis = SCOPE["genesis"]
    timeout = 20

    def __init__(self):
        self.h = 3
        self.nonce = 0
        self.blocks = {}
        self.receipts = {}
        self.commits = []
        self.reveals = 0
        self.weights = []
        self.pending_actions = {}
        self.prepares = []
        self.minimum = 0

    def head(self):
        return self.h, block(self.h)

    def snapshot_nonce(self, height):
        return sum(1 for n in self.blocks if n <= height)

    def query(self, params, at=None):
        name, args = next(iter(params.items()))
        height = self.h if at is None else int(at,16)
        if name == "Netuid": return 7
        if name == "WeightsVersion": return {"minimum": self.minimum}
        if name == "Neurons":
            return [dict(uid=i,hotkey=list(bytes.fromhex(a)),account=[i]*32) for i,a in enumerate((M,V))]
        if name == "MechanismEpoch":
            return {"members":[dict(registered=i+1,permitted=True,weights=self.weights) for i in range(2)]}
        if name == "Account": return dict(nonce=self.snapshot_nonce(height))
        if name == "WeightCommitments":
            return dict(commits=[c for c in self.commits if c["height"] <= height],policy=dict(epoch=height//5,period=1))
        if name == "Receipt": return self.receipts[(height,bytes(args["tx"]).hex())]
        raise AssertionError(name)

    def call(self, method, arg):
        if method == "chain_getBlockHash": return block(arg)
        if method == "chain_getBlock":
            height = int(arg,16)
            return {"block":dict(header=dict(number=hex(height),parentHash=block(height-1)),
                                 extrinsics=self.blocks.get(height,[]))}
        raise AssertionError(method)

    def prepare(self, key, action):
        self.prepares.append(action)
        return dict(height=self.h, block=block(self.h), nonce=self.nonce, account=list(bytes.fromhex(V)))

    def local(self, wallet, cmd, key, data=None):
        if cmd == "address": return dict(account=V)
        assert cmd == "sign"
        raw = json.dumps(data,sort_keys=True).encode()
        txid = hashlib.sha256(raw).hexdigest()
        self.pending_actions[txid] = data["action"]["Paid"]["call"]["Epoch"]
        return dict(account=V,nonce=data["nonce"],extrinsic="0x"+raw.hex(),tx_id=txid,
                    extrinsic_hash="0x"+hashlib.blake2b(raw,digest_size=32).hexdigest(),genesis=self.genesis)

    def submit(self, signed):
        self.h += 1
        self.blocks[self.h] = [signed["extrinsic"]]
        name, fields = next(iter(self.pending_actions[signed["tx_id"]].items()))
        if name == "CommitWeights":
            self.commits.append(dict(hash=fields["commit_hash"],epoch=self.h//5,height=self.h))
        else:
            assert name == "RevealWeights"
            self.weights = [[0,65535]]
            self.reveals += 1
        self.receipts[self.h,signed["tx_id"]] = dict(nonce=self.nonce,account=list(bytes.fromhex(V)),error=None)
        self.nonce += 1

    def wait(self, signed, since, finalized, parent):
        assert finalized and parent == block(since)
        return dict(height=self.h, block=block(self.h), extrinsic_hash=signed["extrinsic_hash"],
                    receipt=self.receipts[self.h,signed["tx_id"]])


class GradeDelivery(unittest.TestCase):
    def test_full_commit_queue_race_records_failed_nonce_and_recovers(self):
        chain = FinalizedChain()
        send = chain.submit
        def race(signed):
            send(signed)
            if chain.nonce == 1:
                chain.commits.clear()
                chain.receipts[chain.h, signed["tx_id"]]["error"] = list(b"ten unrevealed weight commitments already exist")
        chain.submit = race
        work = work_packet()
        with tempfile.TemporaryDirectory() as home, patch.object(delivery,"local",chain.local), \
             patch.object(delivery,"verify_archive",return_value="digest"), \
             patch.object(delivery.time,"sleep",side_effect=lambda _:setattr(chain,"h",chain.h+1)):
            result = delivery.deliver_grade(chain,"key",work,home,verifier_image=IMAGE)
            self.assertEqual((chain.nonce, chain.reveals, len(chain.commits)),(3,1,1))
            self.assertEqual(result,delivery.deliver_grade(chain,"key",work,home,verifier_image=IMAGE))

    def test_expired_commit_reissued_and_lost_reveal_ack_reconciled(self):
        chain = FinalizedChain()
        work = work_packet()
        with tempfile.TemporaryDirectory() as home, patch.object(delivery,"local",chain.local), \
             patch.object(delivery,"verify_archive",return_value="digest"), \
             patch.object(delivery.time,"sleep",side_effect=lambda _:setattr(chain,"h",chain.h+1)):
            def publish(checkpoint=None, packet=work):
                return delivery.deliver_grade(chain,"key",packet,home,verifier_image=IMAGE,checkpoint=checkpoint)
            with self.assertRaises(Interrupted):
                publish(stop_at("commit-finalized"))
            chain.h = 11  # irrevocably past the original commit's reveal epoch
            with self.assertRaises(Interrupted):
                publish(stop_at("reveal-submitted"))
            chain.h += 15  # a successful reveal is still recognizable after its window closes
            receipt = publish()
            self.assertEqual(publish(),receipt)
            self.assertEqual(len(chain.commits),2)
            self.assertNotEqual(chain.commits[0]["hash"],chain.commits[1]["hash"])
            self.assertEqual((chain.reveals, chain.nonce, len(chain.prepares)),(1,3,3))
            with self.assertRaisesRegex(ValueError,"different forecast"):
                publish(packet=dict(work,jobs=[4,5,6]))

class ScoredPublication(unittest.TestCase):
    def setUp(self):
        self.chain = FinalizedChain()
        home = tempfile.TemporaryDirectory()
        self.addCleanup(home.cleanup)
        self.home = home.name
        self.work = work_packet()
        for hook in (patch.object(delivery, "local", self.chain.local),
                     patch.object(delivery, "verify_archive", return_value="digest"),
                     patch.object(delivery.time, "sleep", side_effect=self.advance)):
            hook.start()
            self.addCleanup(hook.stop)

    def advance(self, _seconds):
        self.chain.h += 1

    def send(self, checkpoint=None):
        return delivery.deliver_grade(self.chain, "key", self.work, self.home,
                                      verifier_image=IMAGE, checkpoint=checkpoint)

    def state(self):
        db = sqlite3.connect(Path(self.home) / "grade-delivery.sqlite")
        try:
            return json.loads(db.execute("SELECT state FROM publications").fetchone()[0])
        finally:
            db.close()

    def legacy(self, checkpoint):
        make_fields = delivery.reveal_fields
        def zero(hotkey, uids, weights, salt, version):
            return make_fields(hotkey, uids, weights, salt, 0)
        with patch.object(delivery, "reveal_fields", side_effect=zero), self.assertRaises(Interrupted):
            self.send(stop_at(checkpoint))

    def test_new_attempt_signs_authenticated_version_and_never_upgrades_the_score(self):
        self.chain.minimum = 2
        with self.assertRaisesRegex(ValueError, "scoring version 1 is below subnet minimum 2"):
            self.send()
        self.assertEqual(self.chain.prepares, [])
        self.chain.minimum = 1
        self.send()
        self.assertEqual(self.state()["attempts"][0]["fields"]["version_key"], 1)
        reveal = self.chain.prepares[-1]["Paid"]["call"]["Epoch"]["RevealWeights"]
        self.assertEqual(reveal["version_key"], 1)

    def test_bool_is_not_a_scoring_version(self):
        self.work = work_packet(True)
        with self.assertRaisesRegex(ValueError, "invalid Stocktensor bundle scoring_version"):
            self.send()
        self.assertEqual(self.chain.prepares, [])

    def test_valid_legacy_commit_can_complete_at_its_signed_version(self):
        self.legacy("commit-finalized")
        self.send()
        attempts = self.state()["attempts"]
        self.assertEqual([a["fields"]["version_key"] for a in attempts], [0])
        self.assertEqual((len(self.chain.commits), self.chain.reveals, self.chain.nonce), (1, 1, 2))

    def test_incompatible_legacy_waits_for_expiry_before_resigning_at_bundle_version(self):
        self.legacy("reveal-prepared")
        self.chain.minimum = 1
        self.send()
        attempts = self.state()["attempts"]
        self.assertEqual([a["fields"]["version_key"] for a in attempts], [0, 1])
        self.assertTrue(attempts[0]["expired"])
        self.assertGreater(self.chain.commits[1]["epoch"], attempts[0]["reveal_epoch"])
        old_wire = attempts[0]["reveal"]["signed"]["extrinsic"]
        self.assertNotIn(old_wire, [wire for body in self.chain.blocks.values() for wire in body])
        self.assertEqual((len(self.chain.commits), self.chain.reveals, self.chain.nonce), (2, 1, 3))

    def test_legacy_reveal_finalized_before_raised_minimum_wins_over_retry(self):
        self.legacy("reveal-submitted")
        self.chain.minimum = 2
        self.chain.h += 20
        self.assertEqual(self.send()["reveal"]["height"], 6)
        self.assertEqual((len(self.chain.prepares), self.chain.reveals, self.chain.nonce), (2, 1, 2))

    def test_submit_lost_before_delivery_reuses_envelope_then_lost_reveal_ack_recovers(self):
        accepted = self.chain.submit
        wires = []
        def unreliable(signed):
            wires.append(signed["extrinsic"])
            if len(wires) == 1:
                raise delivery.RpcReplyLost("request never arrived")
            accepted(signed)
            if len(wires) == 3:
                raise delivery.RpcReplyLost("response lost after acceptance")
        with patch.object(self.chain, "submit", side_effect=unreliable):
            receipt = self.send()
        self.assertEqual(self.send(), receipt)
        self.assertEqual(len(wires), 3)
        self.assertEqual(wires[0], wires[1])
        self.assertNotEqual(wires[1], wires[2])
        self.assertEqual((len(self.chain.prepares), self.chain.reveals, self.chain.nonce), (2, 1, 2))

    def test_repeated_dropped_submissions_stop_and_later_resume_the_same_bytes(self):
        with patch.object(self.chain, "submit", side_effect=delivery.RpcReplyLost("offline")) as dropped:
            with self.assertRaisesRegex(delivery.RpcReplyLost, "offline"):
                self.send()
        envelopes = [args.args[0]["extrinsic"] for args in dropped.call_args_list]
        self.assertEqual(len(envelopes), 4)
        self.assertEqual(len(set(envelopes)), 1)
        self.assertEqual(self.chain.nonce, 0)
        self.assertEqual(self.state()["attempts"][0]["commit"]["signed"]["extrinsic"], envelopes[0])
        self.send()
        self.assertEqual(self.chain.blocks[min(self.chain.blocks)], [envelopes[0]])
        self.assertEqual((len(self.chain.prepares), self.chain.reveals, self.chain.nonce), (2, 1, 2))
