"""Subnet work channels and manual grading preimage regression cases."""

import copy
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

CLIENTS = Path(__file__).resolve().parents[1] / "substrate/clients"
sys.path.insert(0, str(CLIENTS))
from sdk_wallet import local  # noqa: E402
from silt_weight_commits import fields_from_file, prepare_reveal_file, weight_hash  # noqa: E402
from silt_work import WorkChannel  # noqa: E402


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
