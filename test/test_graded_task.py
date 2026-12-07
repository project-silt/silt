import copy
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "localnet"))
from graded_task import (
    grade_task, publish_task, run_miner, run_validator, sign_artifact, solve_task,
    verify_artifact,
)


class GradedArithmetic(unittest.TestCase):
    def setUp(self):
        # silt-wallet address for the public test seed bytes([0x5a]) * 32.
        self.owner = "93e27cbc0be68830572120d100ec36cfdfcda586b6d5de2bec9d531149170f79"
        self.miner, self.other, self.vali = "02" * 32, "03" * 32, "04" * 32
        self.context = ["11" * 32, "SUM", self.owner, 31, "22" * 32]
        self.task = publish_task(*self.context, epoch_end=40)

    def test_scores_follow_submitted_work(self):
        good = solve_task(self.task, self.miner)
        partial = solve_task(self.task, self.other, "positive-only")
        grade = grade_task(self.task, [good, partial], self.vali, expected_miners=[self.other, self.miner])
        self.assertEqual(grade["expected"], [sum(row) for row in self.task["cases"]])
        self.assertEqual(grade["weights"], {self.miner: 4, self.other: 1})
        self.assertEqual(grade["scores"][self.other]["checks"], [True, False, False, False])
        # Changing a worker's algorithm changes their measured weight under the same task.
        improved = solve_task(self.task, self.other)
        regrade = grade_task(self.task, [good, improved], self.vali)
        self.assertEqual(regrade["weights"], {self.miner: 4, self.other: 4})
        second = grade_task(self.task, [partial, good], "05" * 32)
        self.assertEqual(grade["scores"], second["scores"])
        self.assertNotEqual(grade["digest"], second["digest"])

    def test_scope_and_roster(self):
        original = solve_task(self.task, self.miner)
        self.assertEqual(self.task, publish_task(*self.context, epoch_end=40))
        for index, value in enumerate(["12" * 32, "ALT", self.other, 30, "33" * 32]):
            other = self.context.copy()
            other[index] = value
            with self.subTest(field=index), self.assertRaisesRegex(ValueError, "another task"):
                grade_task(publish_task(*other, epoch_end=40), [original], self.vali)
        with self.assertRaisesRegex(ValueError, "another task"):
            grade_task(publish_task(*self.context, epoch_end=48), [original], self.vali)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            grade_task(self.task, [original, original], self.vali)
        with self.assertRaisesRegex(ValueError, "roster"):
            grade_task(self.task, [original], self.vali, expected_miners=[self.miner, self.other])
        original["answers"][0] += 1
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            grade_task(self.task, [original], self.vali)

    def test_sdk_identity_signs_artifacts(self):
        with tempfile.TemporaryDirectory() as directory:
            key = Path(directory) / "test.key"
            key.write_bytes(bytes([0x5a]) * 32)
            answer = solve_task(self.task, self.owner)
            grade = grade_task(self.task, [answer], self.owner)
            for artifact in [self.task, answer, grade]:
                proof = sign_artifact(artifact, key)
                self.assertTrue(verify_artifact(artifact, proof, self.owner))
                with self.assertRaisesRegex(ValueError, "expected signer"):
                    verify_artifact(artifact, proof, self.miner)
                altered = copy.deepcopy(proof)
                altered["signature"] = "00" * 3309
                with self.assertRaisesRegex(ValueError, "signature"):
                    verify_artifact(artifact, altered, self.owner)
            original_proof = sign_artifact(self.task, key)
            with self.assertRaisesRegex(ValueError, "signature"):
                verify_artifact(publish_task(*self.context, epoch_end=41), original_proof, self.owner)
            with self.assertRaisesRegex(ValueError, "key does not own"):
                sign_artifact(solve_task(self.task, self.other), key)

    def test_workers_and_graders_verify_the_other_participants(self):
        miner = "fdcfda4215745b4dfcae38128bf5bc2d04f8f08823f38371088b2141fdabaf92"
        validator = "18c900f5b61b4133a1c49ecf534ebb48489c36ae6701635c643618d90143436f"
        with tempfile.TemporaryDirectory() as directory:
            owner_key, miner_key, validator_key = [Path(directory) / f"{role}.key"
                                                   for role in ("owner", "miner", "validator")]
            for key, byte in [(owner_key, 0x5a), (miner_key, 10), (validator_key, 11)]:
                key.write_bytes(bytes([byte]) * 32)
            task = {"artifact": self.task, "proof": sign_artifact(self.task, owner_key)}
            partial = run_miner(task, self.owner, miner, miner_key, "positive-only")
            graded = run_validator(task, self.owner, [partial], [miner], validator, validator_key)
            self.assertEqual(graded["artifact"]["weights"], {miner: 1})
            with self.assertRaisesRegex(ValueError, "expected signer"):
                run_miner(task, validator, miner, miner_key)
            partial["proof"] = task["proof"]
            with self.assertRaisesRegex(ValueError, "public key does not match"):
                run_validator(task, self.owner, [partial], [miner], validator, validator_key)


if __name__ == "__main__":
    unittest.main()
