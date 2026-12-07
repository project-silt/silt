"""Offline comparisons of short-handoff operator observations."""
import copy
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "packages/silt-testnet"))
from silt_operator import verify_evidence


def block(height):
    return dict(height=height, kind="pow" if height < 33 else "pos", hash=str(height), parent=str(height - 1),
                stateRoot="s", extrinsicsRoot="x", powIssued=8_000_000_000,
                posIssued=(height - 32) * 250_000_000, existing=8_000_000_000, committee=[])


def evidence(source):
    return dict(format=1, genesis="genesis", first_pos=33, launch_manifest={"election_height": 20},
                blocks=[block(32), block(33)], finalized=35, binary_sha256="build", evidence_source=source)


class HandoffEvidence(unittest.TestCase):
    def compare(self, *reports):
        with tempfile.TemporaryDirectory() as tmp:
            paths = []
            for i, report in enumerate(reports):
                path = Path(tmp) / str(i)
                path.write_text(json.dumps(report, indent=i))
                paths.append(path)
            return verify_evidence(paths)

    def test_two_distinct_observers_agree(self):
        self.assertEqual(self.compare(evidence("a"), evidence("b"))["agreeing_heights"], [32, 33])

    def test_repeated_capture_or_source_cannot_count_twice(self):
        first = evidence("a")
        second = copy.deepcopy(first)
        second["finalized"] += 1
        with self.assertRaisesRegex(ValueError, "repeated"):
            self.compare(first, second)
        del first["evidence_source"]
        with self.assertRaisesRegex(ValueError, "repeated"):
            self.compare(first, first)

    def test_reported_blocks_must_be_finalized_and_unique(self):
        second = evidence("b")
        second["finalized"] = 32
        with self.assertRaisesRegex(ValueError, "unfinalized"):
            self.compare(evidence("a"), second)
        second["finalized"] = 35
        second["blocks"].append(block(33))
        with self.assertRaisesRegex(ValueError, "duplicate"):
            self.compare(evidence("a"), second)

    def test_two_reports_disagreeing_at_an_optional_height_are_checked(self):
        first, second, third = (evidence(s) for s in "abc")
        first["blocks"].append(block(34))
        second["blocks"].append(dict(block(34), stateRoot="different"))
        with self.assertRaisesRegex(ValueError, "disagrees at height 34 on stateRoot"):
            self.compare(first, second, third)
