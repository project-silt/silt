from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/localnet/cadence_rehearsal"))
from observer_delivery import segment, summarize


class ObserverDeliveryTests(unittest.TestCase):
    def row(self, event, node, at, **kwargs):
        return dict(event=event, node=node, atMs=at, alignmentMs=12, monoUs=at * 1000, **kwargs)

    def test_segment_clocks_and_wire_bytes(self):
        events = [
            self.row("local_certified", 0, 12),
            self.row("publication_sent", 0, 14, peer=4, path="cached_commit", bytes=521),
            self.row("observer_cached", 4, 8, peer=0, path="commit", bytes=811),
            self.row("observer_packet", 4, 34, peer=0, path="cached_commit", bytes=521),
            self.row("observer_verified", 4, 35, peer=0),
            self.row("observer_import_requested", 4, 36, peer=0),
            self.row("database_advanced", 4, 39),
        ]
        host = {
            key: dict(node="rpc client", atMs=at, alignmentMs=0, monoUs=at * 1000)
            for key, at in [("start", 40), ("hash", 41), ("header", 42), ("scan", 45)]
        }
        row = summarize(47, "hash", events, host, 47)
        self.assertEqual((row["publicationPath"], row["encodedBytes"]), ("cached_commit", 521))
        self.assertEqual(row["phasesMs"]["certificateToWallet"], 30)
        self.assertEqual(row["phasesMs"]["observerVerify"], 1)
        self.assertEqual(row["phasesMs"]["dispatchToObserver"], 20)
        self.assertEqual(row["phasesMs"]["walletToTradeScan"], 3)
        self.assertEqual(row["alignmentUncertaintyMs"]["dispatchToObserver"], 24)
        self.assertEqual(row["alignmentUncertaintyMs"]["observerVerify"], 0)
        self.assertEqual(row["alignmentUncertaintyMs"]["certificateToWallet"], 12)
        self.assertEqual(segment(None, host["hash"]), (None, None))

    def test_preserves_uncertainty_for_fallback_and_competing_imports(self):
        events = [
            self.row("local_certified", 1, 5),
            self.row("observer_packet", 4, 7, peer=1, path="stored", bytes=400),
            self.row("observer_packet", 4, 10, peer=1, path="full", bytes=3000),
            self.row("observer_verified", 4, 12, peer=1),
            self.row("observer_import_requested", 4, 13, peer=1),
            self.row("database_advanced", 4, 15),
        ]
        row = summarize(47, "hash", events, {}, None)
        self.assertIsNone(row["publicationPath"])
        self.assertIsNone(row["encodedBytes"])
        self.assertIsNone(row["phasesMs"]["observerVerify"])
        self.assertEqual(row["phasesMs"]["verifiedToDatabase"], 3)
        events.pop(1)
        events.append(self.row("observer_import_requested", 4, 14, peer=2))
        row = summarize(47, "hash", events, {}, None)
        self.assertIsNone(row["publicationPath"])
        self.assertEqual(row["importsRequestedBeforeDatabase"], 2)

    def test_pull_wait_kept_separate_from_verification(self):
        events = [
            self.row("local_certified", 1, 5),
            self.row("observer_packet", 4, 20, peer=0, path="pull", bytes=3000),
            self.row("observer_pull_handled", 4, 120, peer=0, path="pull"),
            self.row("observer_verified", 4, 122, peer=0),
            self.row("observer_import_requested", 4, 123, peer=0),
            self.row("database_advanced", 4, 130),
        ]
        row = summarize(47, "hash", events, {}, None)
        self.assertEqual(row["publicationPath"], "pull")
        self.assertEqual(row["phasesMs"]["observerPullWait"], 100)
        self.assertEqual(row["phasesMs"]["observerVerify"], 2)
        self.assertIsNone(row["phasesMs"]["dispatchToObserver"])

    def test_compact_pull_tracks_original_request_and_same_peer_push_race(self):
        events = [
            self.row("local_certified", 1, 5),
            self.row("observer_pull_requested", 4, 1, peer=1, path="cached_pull", bytes=5),
            self.row("observer_cached", 4, 3, peer=1, path="commit", bytes=2400),
            self.row("observer_packet", 4, 18, peer=1, path="cached_commit", bytes=300),
            self.row("observer_packet", 4, 20, peer=1, path="cached_pull", bytes=301, requestMonoUs=1000),
            self.row("observer_pull_handled", 4, 25, peer=1, path="cached_pull"),
            self.row("observer_verified", 4, 27, peer=1, path="cached_pull"),
            self.row("observer_import_requested", 4, 28, peer=1, path="block"),
            self.row("database_advanced", 4, 40),
        ]
        row = summarize(47, "hash", events, {}, None)
        self.assertEqual(row["publicationPath"], "cached_pull")
        self.assertEqual(row["encodedBytes"], 301)
        self.assertEqual(row["phasesMs"]["pullRequestToReply"], 19)
        self.assertTrue(row["winningPullStartedBeforeCache"])
        self.assertEqual(row["phasesMs"]["observerPullWait"], 5)
        self.assertEqual(row["phasesMs"]["observerVerify"], 2)
        self.assertIsNone(row["phasesMs"]["dispatchToObserver"])

    def test_sdk_import_before_custom_publication_does_not_claim_a_push_hit(self):
        row = summarize(
            47,
            "hash",
            [
                self.row("local_certified", 1, 5),
                self.row("database_advanced", 4, 10),
                self.row("observer_packet", 4, 13, peer=1, path="full", bytes=500),
            ],
            {},
            None,
        )
        self.assertIsNone(row["publicationPath"])
        self.assertIsNone(row["phasesMs"]["verifiedToDatabase"])
        self.assertIsNone(row["phasesMs"]["certificateToWallet"])
