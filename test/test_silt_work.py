"""Subnet work channels and manual grading preimage regression cases."""

import copy
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import sqlite3
import sys
import tempfile
import unittest
from unittest.mock import patch

CLIENTS = Path(__file__).resolve().parents[1] / "substrate/clients"
sys.path.insert(0, str(CLIENTS))
from sdk_wallet import local  # noqa: E402
from silt_weight_commits import fields_from_file, prepare_reveal_file, weight_hash  # noqa: E402
from silt_work import DelegatedGrading, WorkChannel, enrolled_worker_endpoint, worker_endpoint_pin  # noqa: E402


class WorkerDiscovery(unittest.TestCase):
    def test_only_current_typed_pin_authorizes_the_advertised_endpoint(self):
        scope = dict(genesis="0x" + "ab" * 32, netuid=1, miner="23" * 32, uid=3,
                     tls_name="miner.test", ca_der=b"dedicated miner CA")
        pin = worker_endpoint_pin(host="192.0.2.4", port=8443, **scope)
        axon = dict(ip_type=4, ip=[0] * 12 + [192, 0, 2, 4], port=8443, protocol=4)
        view = {"axon": [17, axon], "certificate": {"algorithm": pin[0], "public_key": list(pin[1:])}}
        self.assertEqual(enrolled_worker_endpoint(view, **scope), ("192.0.2.4", 8443))
        for updated in (dict(uid=4), dict(netuid=2), dict(genesis="dd"*32), dict(miner="01"*32),
                        dict(tls_name="different.test"), dict(ca_der=b"another miner CA")):
            with self.subTest(changes=tuple(updated)), self.assertRaisesRegex(ValueError, "commitment"):
                enrolled_worker_endpoint(view, **{**scope, **updated})
        for invalid in (dict(axon=[18, {**axon, "port": 8080}]), dict(certificate=None),
                        dict(certificate={"algorithm": 1, "public_key": list(pin[1:])})):
            with self.subTest(changes=tuple(invalid)), self.assertRaises(ValueError):
                enrolled_worker_endpoint({**view, **invalid}, **scope)


class ManualGrades(unittest.TestCase):
    def test_secret_output_unique_and_never_overwritten(self):
        with tempfile.TemporaryDirectory() as tmp:
            source, a, b = (Path(tmp, name) for name in ("scores", "a", "b"))
            source.write_text(json.dumps({"uids": [2], "weights": [55], "version_key": 0}))
            self.assertEqual(prepare_reveal_file(source, a), {"file": str(a)})
            self.assertEqual(a.stat().st_mode & 0o777, 0o600)
            prepare_reveal_file(source, b)
            first, second = (fields_from_file(p, bytes(32)) for p in (a, b))
            self.assertEqual(len(first["salt"]), 16)
            self.assertNotEqual(weight_hash(1, first), weight_hash(1, second))
            before = a.read_bytes()
            with self.assertRaises(FileExistsError):
                prepare_reveal_file(source, a)
            self.assertEqual(a.read_bytes(), before)
            source.write_text('{"uids":[true],"weights":[7],"version_key":0}')
            with self.assertRaises(ValueError):
                prepare_reveal_file(source, Path(tmp, "bad"))
            self.assertFalse(Path(tmp, "bad").exists())


@unittest.skipUnless(
    os.environ.get("SILT_WORK_TEST_WALLET"), "set SILT_WORK_TEST_WALLET to run against the native signer"
)
class NativeWork(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.wallet = os.environ["SILT_WORK_TEST_WALLET"]
        self.gkey, self.mkey = self.home / "grader", self.home / "miner"
        self.grader = local(self.wallet, "keygen", self.gkey)["account"]
        self.miner = local(self.wallet, "keygen", self.mkey)["account"]
        self.genesis = "aa" * 32
        self.req, self.worker = self.channel("val.db"), self.channel("miner.db")
        self.job, self.result = b"1 + 2", b"3"

    def channel(self, name, **changes):
        scope = dict(genesis=self.genesis, netuid=1, validator=self.grader, miner=self.miner)
        return WorkChannel(self.home / name, wallet=self.wallet, **{**scope, **changes})

    def test_authenticated_work_and_replay_after_restart_and_concurrent_delivery(self):
        req = self.req.issue(self.gkey, self.job)
        self.worker.accept_job(req, self.job)
        with self.assertRaisesRegex(ValueError, "already accepted"):
            self.channel("miner.db").accept_job(req, self.job)
        with self.assertRaisesRegex(ValueError, "enrolled key"):
            self.worker.answer(self.gkey, req, self.job, self.result)
        ans = self.worker.answer(self.mkey, req, self.job, self.result)
        self.assertEqual(ans, self.channel("miner.db").answer(self.mkey, req, self.job, self.result))
        with self.assertRaisesRegex(ValueError, "different answer"):
            self.worker.answer(self.mkey, req, self.job, b"4")
        with self.assertRaisesRegex(ValueError, "no outstanding"):
            self.channel("stranger.db").accept_answer(ans, self.result)
        with self.assertRaisesRegex(ValueError, "signed bytes"):
            self.req.accept_answer(ans, b"4")

        def accept(_):
            try:
                return self.channel("val.db").accept_answer(ans, self.result)
            except ValueError as err:
                return str(err)

        with ThreadPoolExecutor(2) as pool:
            self.assertCountEqual(
                pool.map(accept, range(2)), [self.miner, "no outstanding request for this answer"]
            )
        self.assertEqual((self.home / "val.db").stat().st_mode & 0o777, 0o600)

    def test_application_receipt_and_transport_acceptance_commit_together(self):
        def response():
            req = self.req.issue(self.gkey, self.job)
            return self.worker.run_job(self.mkey, req, self.job, lambda _: self.result)[0]

        def credit(db):
            db.execute("INSERT INTO credits VALUES (?,?)", ("forecast-1", self.result))

        def interrupted(db):
            credit(db)
            raise RuntimeError("could not persist forecast")

        with sqlite3.connect(self.req.database) as db:
            db.execute("CREATE TABLE credits (task TEXT PRIMARY KEY, answer BLOB)")
        first = response()
        with self.assertRaisesRegex(RuntimeError, "persist forecast"):
            self.req.accept_answer(first, self.result, record=interrupted)
        self.assertEqual(self.channel("val.db").accept_answer(first, self.result, record=credit), self.miner)
        with self.assertRaisesRegex(ValueError, "no outstanding"):
            self.req.accept_answer(first, self.result, record=credit)
        second = response()
        with self.assertRaises(sqlite3.IntegrityError):
            self.req.accept_answer(second, self.result, record=credit)
        with sqlite3.connect(self.req.database) as db:
            self.assertEqual(db.execute("SELECT * FROM credits").fetchall(), [("forecast-1", self.result)])
            self.assertEqual(db.execute("SELECT COUNT(*) FROM work_jobs WHERE role='validator' AND result IS NOT NULL")
                             .fetchone()[0], 1)

    def test_sdk_worker_checks_current_roster_and_signed_job_before_running_application(self):
        from silt_subtensor import SiltSubtensor
        sdk = SiltSubtensor.__new__(SiltSubtensor)
        sdk.chain = unittest.mock.Mock(genesis="0x" + self.genesis, wallet=self.wallet)
        sdk.chain.head.return_value = (8, "block")
        sdk._snapshot = unittest.mock.Mock(return_value=(8, "block"))
        sdk.chain.call.return_value = {"specName": "silt-pq", "specVersion": 37}
        roster = [{"uid": u, "hotkey": list(bytes.fromhex(h))} for u, h in ((0, self.grader), (1, self.miner))]
        epoch = {"members": [{"permitted": True}]}
        views = {"SubnetSymbol": list(b"TEST"), "Netuid": 1, "Neurons": roster, "MechanismEpoch": epoch}
        sdk.chain.query.side_effect = lambda q, at: views[next(iter(q))]
        def channel(db):
            return sdk.work_channel(1, validator_uid=0, miner_uid=1, journal=self.home / db)
        grader, miner = channel("sdk-grader"), channel("sdk-miner")
        request = grader.issue(self.gkey, self.job)
        perform = unittest.mock.Mock(return_value=self.result)
        with self.assertRaisesRegex(ValueError, "work packet"):
            miner.run_job(self.mkey, {"message":request["message"]}, self.job, perform)
        perform.assert_not_called()
        epoch["members"][0]["permitted"] = False
        with self.assertRaisesRegex(ValueError, "permit"):
            miner.run_job(self.mkey, request, self.job, perform)
        perform.assert_not_called()
        epoch["members"][0]["permitted"] = True
        reply, result = miner.run_job(self.mkey, request, self.job, perform)
        perform.assert_called_once_with(self.job)
        self.assertEqual(grader.accept_answer(reply, result), self.miner)
        with self.assertRaisesRegex(ValueError, "already accepted"):
            miner.run_job(self.mkey, request, self.job, perform)
        self.assertEqual(perform.call_count, 1)

    def test_delegated_jobs_require_current_lane_authority_at_both_ends(self):
        grantor = "01" * 32
        chain = unittest.mock.Mock(genesis="0x"+self.genesis)
        chain.head.return_value = (8, "block-8")
        grants, permits = {0: self.grader, 1: self.grader}, {0: True, 1: True}
        roster = [{"uid": u, "hotkey": list(bytes.fromhex(h))} for u, h in ((0, grantor), (1, self.miner))]

        def state(request, at):
            self.assertEqual(at, chain.head.return_value[1])
            (name, fields), = request.items()
            if name == "Netuid":
                return 1
            if name == "Neurons":
                return roster
            lane = fields["mechanism"]
            if name == "MechanismEpoch":
                return {"members": [{"permitted": permits[lane]}]}
            self.assertEqual((name, fields["hotkey"]), ("MechWeightDelegate", list(bytes.fromhex(grantor))))
            return list(bytes.fromhex(grants[lane])) if grants[lane] else None

        chain.query.side_effect = state

        def channel(db, lane):
            return self.channel(db, delegation=DelegatedGrading(chain, b"TEST", grantor, lane, 0, 1))

        grader, worker = channel("val.db", 0), channel("miner.db", 0)
        request = grader.issue(self.gkey, self.job)
        for wrong in (self.worker, channel("miner.db", 1)):
            with self.assertRaisesRegex(ValueError, "signed bytes"):
                wrong.accept_job(request, self.job)
        worker.accept_job(request, self.job)
        answer = worker.answer(self.mkey, request, self.job, self.result)
        with self.assertRaisesRegex(ValueError, "no outstanding"):
            channel("val.db", 1).accept_answer(answer, self.result)
        queued = grader.issue(self.gkey, self.job)
        chain.head.return_value = (9, "block-9")
        for replacement in (None, "02"*32):
            grants[0] = replacement
            for method, args in ((grader.issue, (self.gkey, self.job)), (worker.accept_job, (queued, self.job)),
                                 (worker.answer, (self.mkey, request, self.job, self.result)),
                                 (grader.accept_answer, (answer, self.result))):
                with self.assertRaisesRegex(ValueError, "no current finalized grant"):
                    method(*args)
        grants[0] = self.grader
        permits[0] = False
        with self.assertRaisesRegex(ValueError, "permit"):
            grader.accept_answer(answer, self.result)
        permits[0] = True
        roster[1]["hotkey"] = [99]*32
        with self.assertRaisesRegex(ValueError, "UID enrollment changed"):
            worker.accept_job(queued, self.job)

    def test_worker_only_unlocks_for_accepted_unexpired_jobs(self):
        with patch("silt_work.time.time", return_value=500):
            req = self.req.issue(self.gkey, self.job, lifetime=2)
            with patch.object(self.worker, "_sign") as signer, self.assertRaisesRegex(ValueError, "never accepted"):
                self.worker.answer(self.mkey, req, self.job, self.result)
            signer.assert_not_called()
            self.worker.accept_job(req, self.job)
        with patch("silt_work.time.time", return_value=502), self.assertRaisesRegex(ValueError, "expired"):
            self.worker.answer(self.mkey, req, self.job, self.result)
        with patch("silt_work.time.time", return_value=500), self.assertRaisesRegex(ValueError, "expired"):
            self.channel("miner.db").answer(self.mkey, req, self.job, self.result)

    def test_encrypted_native_work_key_uses_the_normal_wallet_unlock(self):
        protected = self.home / "encrypted-work-key"
        created = local(self.wallet, "keygen-encrypted", protected, data={"password": "test-only-password"})
        channel = self.channel("encrypted.db", validator=created["account"])
        with patch("sdk_wallet.wallet_password", return_value="incorrect"):
            with self.assertRaisesRegex(ValueError, "incorrect wallet password"):
                channel.issue(protected, b"test job")
        with patch("sdk_wallet.wallet_password", return_value="test-only-password"):
            packet = channel.issue(protected, b"test job")
        channel.accept_job(packet, b"test job")

    def test_role_context_forgery_wrong_subnet_expiry_and_key_rotation(self):
        with patch("silt_work.time.time", return_value=500):
            req = self.req.issue(self.gkey, self.job, lifetime=4)
            for scope in (
                dict(genesis="bb" * 32),
                dict(netuid=2),
                dict(miner=self.grader),
                dict(validator=self.miner),
            ):
                with self.subTest(scope=scope), self.assertRaisesRegex(ValueError, "enrolled work accounts"):
                    self.channel("other.db", **scope).accept_job(req, self.job)
            changed = copy.deepcopy(req)
            changed["message"]["challenge"] = "ab" * 32
            with self.assertRaisesRegex(ValueError, "invalid work proof"):
                self.worker.accept_job(changed, self.job)
            with self.assertRaisesRegex(ValueError, "signed bytes"):
                self.worker.accept_job(req, b"2 + 2")
            with self.assertRaisesRegex(ValueError, "enrolled key"):
                self.req.issue(self.mkey, self.job)
            self.worker.accept_job(req, self.job)
            answer = self.worker.answer(self.mkey, req, self.job, self.result)
            spoof = {**answer, "proof": req["proof"]}
            with self.assertRaisesRegex(ValueError, "invalid work proof"):
                self.req.accept_answer(spoof, self.result)
        with patch("silt_work.time.time", return_value=504), self.assertRaisesRegex(ValueError, "expired"):
            self.req.accept_answer(answer, self.result)
        with patch("silt_work.time.time", return_value=501), self.assertRaisesRegex(ValueError, "expired"):
            self.req.accept_answer(answer, self.result)
