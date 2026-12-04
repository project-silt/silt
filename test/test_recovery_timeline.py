from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/localnet/cadence_rehearsal"))
from recovery_timeline import align, analyze, event, workload_markers


class RecoveryTimelineTests(unittest.TestCase):
    def test_reports_first_eligible_remote_event_and_only_winning_attempt(self):
        h, block = 47, "abc"
        report = dict(firstRestoredHeight=h, firstRestoredHash=block, firstFinalityAfterLinksReturnedMs=900,
                      linksReturnedRunMs=8000, trades=[
                          dict(height=47, seenFinalMs=8900, phase="healthy"),
                          dict(height=48, seenFinalMs=9950, phase="isolated")],
                      heal=dict(linksChangedMonotonicNs=100_000_000, queuesRestoredMonotonicNs=150_000_000,
                                verifiedMonotonicNs=450_000_000))
        def entry(t, name, phase=None, **others):
            value = dict(atMs=t, clockAlignmentEstimateMs=2, height=h, node=0, view=4, event=name, **others)
            if phase: value["phase"]=phase
            if name=="peer_accepted": value.setdefault("fromNode", 2)
            return value
        events = [
            entry(-1000,"view_observed"),
            entry(1,"peer_accepted","wish",crossesSplit=True),  # falls inside the bridge timestamp uncertainty
            entry(50,"peer_accepted","wish",crossesSplit=False),
            entry(60,"peer_accepted","wish",crossesSplit=True,fromNode=4),
            entry(100,"peer_accepted","wish",crossesSplit=True),
            entry(150,"quorum","prepare",hash=block),  # the same candidate, an older attempt
            entry(170,"quorum","promise"),
            entry(350,"quorum","promise"),
            entry(400,"exchange_start","prepare",hash=block),
            entry(450,"quorum","prepare",hash="different"),
            entry(500,"quorum","prepare",hash=block),
            entry(650,"quorum","commit",hash=block),
            entry(700,"local_certified",hash=block,onNodeElapsedMs=420)]
        detail=analyze(report,events,{})
        m = detail["markersMs"]
        self.assertEqual((m["winningCoordinatorRoundStarted"],m["winningPromiseQuorum"],m["winningPrepareQuorum"]),
                         (280,350,500))
        self.assertEqual((m["firstCrossHalfWishRequestAccepted"],m["winningViewFirstObserved"],m["firstIsolatedTrade"]),
                         (100,-1000,1950))
        self.assertIsNone(m["firstCrossHalfRequestOrReplyAccepted"])
        early = entry(70,"wish_reply_accepted","wish",crossesSplit=True,fromNode=3)
        capability = [dict(node=n,event="wish_reply_trace_ready",atMs=-5000) for n in range(4)]
        richer = analyze(report,events+[early,*capability],{})["markersMs"]
        self.assertEqual(richer["firstCrossHalfWishRequestAccepted"],100)
        self.assertEqual(richer["firstCrossHalfWishRequestOrReplyAccepted"],70)
        self.assertEqual(richer["firstCrossHalfWishReplyAccepted"],70)
        self.assertIsNone(analyze(report,events+[early,*capability[:3]],{})["markersMs"]["firstCrossHalfRequestOrReplyAccepted"])
        self.assertTrue(detail["coverage"]["canonicalPhaseEvidence"])
        self.assertEqual(sum(s["elapsedMs"] for s in detail["chronologicalSegments"]),900)
        archived = dict(report, trades=[dict(phase="isolated",height=48,seenFinalMs=9950)])
        del archived["linksReturnedRunMs"]
        self.assertIsNone(workload_markers(archived)["firstIsolatedTrade"])

    def test_cross_host_offset_and_unknown_peer_remain_explicit(self):
        sample = dict(startNs=80_000_000,endNs=120_000_000,guestWallNs=500_000_000)
        origin = 125_000_000
        self.assertEqual(align(550_000_000,[sample,sample],origin),(25,20))
        record = event(1,dict(phase="wish",event="peer_accepted",unix_us="550000",view="3",height="10",peer="unmapped"),
                       {},{1:0},[sample,sample],origin)
        self.assertIsNone(record["crossesSplit"])
        self.assertIsNone(record["fromNode"])
