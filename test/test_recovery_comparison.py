import copy
import json
from pathlib import Path
import sys
import unittest

SOURCES=Path(__file__).resolve().parents[1]/"substrate/localnet/cadence_rehearsal"
sys.path.insert(0,str(SOURCES))
from recovery_comparison import build_run, ledger, network, verify_queue_continuity


class RecoveryComparisonTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.name="verified-sustained-market-recovery.json"
        cls.receipt=json.loads((SOURCES/cls.name).read_text())

    def test_compact_receipt_contains_source_and_audits_without_account_addresses(self):
        report=build_run(SOURCES,"control",self.name,"-")
        self.assertEqual(report["ledger"]["agreeingNodes"],5)
        self.assertEqual(report["ledger"]["successfulBuys"],len(self.receipt["trades"]))
        self.assertEqual(len(report["sourcesSha256"][self.name]),64)
        serialized=json.dumps(report)
        for a in self.receipt["marketAudit"]["before"]["accounts"]:
            self.assertNotIn(a,serialized)
        self.assertNotIn(str(SOURCES),serialized)

    def test_continuity_measures_all_saved_queues_and_keeps_release_uncertainty(self):
        def queues(generation):
            return {str(n):[dict(device=f"eth{i}",interfaceIndex=i+1,qdiscHandle="beef:",root=True,
                                 qdiscOptions={"delay":{"delay":.070,"jitter":.025},"loss-random":{"loss":.02}},
                                 packets=generation*1000,drops=generation*20) for i in range(2)] for n in range(4)}
        window=dict(notBeforeMonotonicNs=100,notAfterMonotonicNs=300,
                    perNode=[dict(node=n,notBeforeMonotonicNs=110,notAfterMonotonicNs=290,
                                  sources={"neighbor":{"active":False}}) for n in range(5)])
        data=dict(queueContinuity=dict(interfaces=8,stableQdiscConfiguration=True,nondecreasingPacketsAndDrops=True),
                  impairment={"interfaces":queues(0)}, partition=dict(queuesBeforeIsolation=queues(1),queuesAfterIsolation=queues(2)),
                  heal=dict(queuesBeforeRelease=queues(3),queuesAfterRelease=queues(4),filterRemovalWindow=window,
                            linksChangedMonotonicNs=300), countersBeforeClear=queues(5),clear={"interfacesBeforeClear":queues(6)},
                  firstFinalityAfterFilterReleaseRangeMs={"lower":-0.1,"upper":0.1},firstFinalityAfterLinksReturnedMs=-0.1)
        self.assertTrue(verify_queue_continuity(data)["stableConfiguration"])
        data["heal"]["queuesAfterRelease"]["1"][0]["qdiscOptions"]["loss-random"]["loss"]=0
        with self.assertRaises(ValueError):
            verify_queue_continuity(data)

    def test_execution_mutations_fail_even_when_pass_flag_is_set(self):
        for mutation in ("receipt","duplicate","divergent","early-clear"):
            changed=copy.deepcopy(self.receipt)
            if mutation=="receipt":
                changed["marketAudit"]["fills"][0]["feeSiltGrains"]+=1
            elif mutation=="duplicate":
                changed["trades"].append(changed["trades"][0])
            elif mutation=="divergent":
                changed["blockAudit"]["independentNodeDigests"]["observer"]="0"*64
            else:
                changed["impairmentClearingStartedMs"]=0
            with self.subTest(mutation=mutation), self.assertRaises(ValueError):
                network(changed) if mutation=="early-clear" else ledger(changed)
