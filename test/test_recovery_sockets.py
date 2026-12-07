from datetime import datetime, timezone
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/localnet/cadence_rehearsal"))
from recovery_sockets import parse_row, summarize

IP = ["172.20.0." + str(10 + n) for n in range(4)]


def wire(a, b, rx, ack, cookie=None):
    extra = " sk:"+cookie if cookie is not None else ""
    return f"ESTAB 0 1234 {IP[a]}:30333 {IP[b]}:30333 timer:(on,5sec,4){extra} cubic rto:11200 bytes_acked:{ack} bytes_received:{rx}"


class RecoverySocketTests(unittest.TestCase):
    def test_old_multiline_probe_cannot_borrow_backoff_or_counters_from_another_socket(self):
        line = wire(0,2,200,150) + " ts sack cubic wscale:6,6 rto:991 backoff:7 bytes_received:996 unacked:15"
        a,b,stats=parse_row(line)
        self.assertEqual((a,b,stats["bytes_received"],stats["rto"]),(IP[0],IP[2],200,11200))
        self.assertNotIn("backoff",stats)
        self.assertNotIn("unacked",stats)
        self.assertIsNone(parse_row(line.replace(IP[0]+":30333",IP[0]+":42600")))
        self.assertIsNone(parse_row(line.replace("ESTAB","SYN-SENT")))

    def test_only_existing_tuples_contribute_to_first_received_payload(self):
        t0=1000_000_000_000
        utc=datetime.fromtimestamp(t0/1e9,timezone.utc).isoformat()
        receipt=dict(heal=dict(linksChangedUtc=utc,linksChangedMonotonicNs=100_000_000,startedMonotonicNs=80_000_000))
        raw = {}
        for n in range(4):
            peers=[p for p in range(4) if p//2!=n//2]
            samples=[]
            for idx,relative in enumerate([-100,40,300,650]):
                rows=[]
                for p in peers:
                    count=100+(60 if idx>=2 else 0)
                    cookie = "abc" if (n,p)==(0,2) and idx>=1 else "def"
                    # Recreated sockets and the fixture's observer cannot constitute the first recovered validator path.
                    rows.extend([wire(n,p,count,count,cookie)])
                rows.append(rows[0].replace(IP[peers[0]]+":30333","172.20.0.14:30333"))
                start=t0+relative*1_000_000
                samples.append([start,start+1_000_000,rows])
            raw[n]=dict(peers={**{IP[p]:p for p in peers},"172.20.0.14":4},samples=samples)
        report=summarize(receipt,raw)
        self.assertEqual(report["baselineEndpointDirections"],8)
        self.assertEqual(report["endpointDirectionsWithRx"],7)
        self.assertEqual(report["firstObservedPayloadReceived"]["intervalMs"],[40,301])
        lost=next(r for r in report["directions"] if (r["node"],r["peer"])==(0,2))
        self.assertIsNone(lost["firstRx"])
        self.assertEqual(lost["coverage"],"socket missing or replaced")
