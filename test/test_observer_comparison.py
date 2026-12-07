"""Evidence checks for the matched observer delivery comparison."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/localnet/cadence_rehearsal"))
from observer_comparison import by_height, distribution
from observer_delivery import summarize


class ObserverComparisonTests(unittest.TestCase):
    def test_statistics_count_unavailable_heights_and_keep_the_slow_tail(self):
        self.assertEqual(distribution([None, 4, 10, 6, 30]),
                         {"measured": 4, "missing": 1, "median": 8.0, "p95": 30, "maximum": 30})
        self.assertEqual(distribution([None]), {"measured": 0, "missing": 1})

    def test_hash_clock_and_unknown_source_are_separate(self):
        block = {"height": 47, "block": "0x12", "signedTransactions": []}
        origin = {"event": "local_certified", "node": 0, "atMs": 40, "alignmentMs": 3}
        rpc = {"header": {"event": "header", "node": "rpc client", "atMs": 65, "alignmentMs": 0}}
        row = summarize(47, "0x12", [origin], rpc, 47)
        public = by_height(row, block)
        self.assertEqual(public["certificateToWalletMs"], 25)
        self.assertEqual(public["alignmentUncertaintyMs"], 3)
        self.assertEqual(public["deliveryPath"], "unknown")
        with self.assertRaisesRegex(ValueError, "audited finalized block"):
            by_height(row, dict(block, block="0x34"))
        row['phasesMs']['certificateToWallet'] = 0.5
        with self.assertRaisesRegex(ValueError, "disagrees"):
            by_height(row, block)

    def test_historical_pull_interval_matches_both_current_segments(self):
        def event(name, node, millis, **fields):
            return dict(event=name, node=node, atMs=millis, monoUs=1000 * millis,
                        alignmentMs=0, **fields)

        events = [
            event("local_certified", 0, 40),
            event("observer_packet", 4, 42, peer=0, path="pull", bytes=128),
            event("observer_pull_handled", 4, 46, peer=0, path="pull"),
            event("observer_verified", 4, 48, peer=0, path="import"),
            event("observer_import_requested", 4, 49, peer=0),
            event("database_advanced", 4, 50),
        ]
        rpc = {"header": event("header", "rpc client", 55)}
        row = summarize(47, "0x12", events, rpc, 47)
        for key in ("phasesMs", "alignmentUncertaintyMs"):
            row[key]["observerVerify"] += row[key].pop("observerPullWait")
        block = {"height": 47, "block": "0x12", "signedTransactions": []}
        self.assertEqual(by_height(row, block)["deliveryPath"], "pull")
        row["phasesMs"]["observerVerify"] -= 1
        with self.assertRaisesRegex(ValueError, "disagrees with raw events"):
            by_height(row, block)
