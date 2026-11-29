import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "clients"))
from sdk_arithmetic_worker import arithmetic_result
from sdk_round import digest_file, public_rules, scores, submit


class ArithmeticWorker(unittest.TestCase):
    def test_recomputes_each_claim(self):
        self.assertEqual(
            arithmetic_result(b"Check if 7 + 5 = 11"), b"7+5=12 (claim is incorrect)"
        )
        self.assertEqual(
            arithmetic_result(b"Check if 7 + 5 = 12"), b"7+5=12 (claim is correct)"
        )
        with self.assertRaises(ValueError):
            arithmetic_result(b"unrecognized task")


class Ballots(unittest.TestCase):
    def test_proof_refers_to_same_files_as_published_round(self):
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp)
            brief, artifact, rules = [d / name for name in ("a", "b", "rules")]
            brief.write_bytes(b"task")
            artifact.write_bytes(b"work")
            rules.write_bytes(b"independent check")
            subnet = {
                "rules": {"policy": {"Review": {"rules": list(rules.read_bytes())}}}
            }
            work = {
                "jobs": [
                    [[1], {"Review": {"brief": digest_file(brief)}}],
                    [[2], {"Review": {"brief": digest_file(brief)}}],
                ],
                "outputs": [None, None],
            }
            public_rules(subnet, rules)
            work["outputs"][0] = submit(work, [1], brief, artifact)
            inputs = [
                {"worker": [2], "brief": "a", "artifact": None, "score": 0},
                {"worker": [1], "brief": "a", "artifact": "b", "score": 17},
            ]
            self.assertEqual(
                scores(work, inputs, d, lambda v: v),
                [[digest_file(artifact), 17], [None, 0]],
            )
            for label, change in [
                ("rules", lambda: rules.write_bytes(b"other rubric")),
                ("artifact", lambda: artifact.write_bytes(b"changed")),
            ]:
                change()
                with self.subTest(label=label), self.assertRaises(ValueError):
                    if label == "rules":
                        public_rules(subnet, rules)
                    else:
                        scores(work, inputs, d, lambda v: v)
            artifact.write_bytes(b"work")
            inputs[0]["score"] = 1
            with self.assertRaises(ValueError):
                scores(work, inputs, d, lambda v: v)
            inputs[0]["score"] = 0
            inputs[0]["worker"] = [1]
            with self.assertRaises(ValueError):
                scores(work, inputs, d, lambda v: v)


if __name__ == "__main__":
    unittest.main()
