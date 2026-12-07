"""Only same-hash observations can measure the time from best tip to finality."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate" / "localnet"))
from sdk_finality_timing import compare_heads


class TimingTests(unittest.TestCase):
    def test_matches_by_hash_and_reports_poll_resolution(self):
        finalized = [(10, "a", 3.3, 3.35, .001), (11, "b", 6.6, 6.65, .001)]
        seen_best = {"a": (3.0, 3.05), "b": (6.3, 6.35), "fork-at-11": (6.1, 6.15)}
        rows, stats = compare_heads(finalized, seen_best)
        self.assertEqual(rows[0]["bestIntervalSeconds"], 3.3)
        self.assertEqual(rows[0]["bestToFinalSeconds"], .30)
        self.assertEqual(rows[0]["bestToFinalRangeSeconds"], [.25, .35])
        self.assertEqual(stats["matchedBestToFinalBlocks"], 1)

    def test_same_poll_missing_and_reordered_best_tips(self):
        finalized = [(10, "a", 3.0, 3.05, .001), (11, "b", 6.0, 6.05, .001),
                     (12, "c", 9.0, 9.05, .001), (13, "d", 12.0, 12.05, .001)]
        seen_best = {"a": (None, 3.01), "b": (6.04, 6.09), "c": (9.12, 9.17),
                     "losing-tip-at-13": (11.8, 11.85)}
        rows, stats = compare_heads(finalized, seen_best)
        self.assertIsNone(rows[0]["bestIntervalSeconds"])
        self.assertEqual(rows[0]["bestToFinalRangeSeconds"], [0, .01])
        self.assertIsNone(rows[1]["bestToFinalSeconds"])
        self.assertIsNone(rows[2]["bestToFinalSeconds"])
        self.assertIsNone(rows[2]["bestIntervalSeconds"])
        self.assertEqual(stats["canonicalBestIntervals"], 1)
        self.assertEqual(stats["matchedBestToFinalBlocks"], 1)
