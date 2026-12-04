"""Read TCP_INFO from the four existing validator connections crossing a localnet split."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime
import json
from pathlib import Path
import subprocess
import re

from recovery_timeline import align, restore_reference

# No packets are sent by this process. Each one-line entry is a single socket.
# Numeric addresses and socket cookies are used only inside the disposable rehearsal.
PROBE = """
import json, subprocess, sys, time
local, peers, seconds = sys.argv[1], json.loads(sys.argv[2]), float(sys.argv[3])
end = time.monotonic() + seconds
out = []
while time.monotonic() < end:
    before = time.time_ns()
    rows = subprocess.check_output(['ss', '-4tineHoO', '( sport = :30333 and dport = :30333 )'], text=True)
    after = time.time_ns()
    chosen = []
    for row in rows.splitlines():
        fields = row.split()
        if (len(fields) >= 5 and fields[0] == 'ESTAB' and fields[3] == local+':30333'
                and fields[4].rsplit(':',1)[0] in peers):
            chosen.append(row)
    out.append([before,after,chosen])
    time.sleep(0.35)
print(json.dumps({'peers':peers,'local':local,'samples':out}))
"""

HEADER = re.compile(r"^ESTAB\s+(\d+)\s+(\d+)\s+([.\d]+):30333\s+([.\d]+):30333(?:\s|$)")
COUNTER = re.compile(r"\b(bytes_received|bytes_acked|rto|backoff|unacked|notsent|bytes_retrans|sk):(\w+)")

def parse_row(raw):
    m = HEADER.match(raw.strip())
    if m is None: return None
    raw = raw.strip()[m.end():]
    # Legacy ss -i output could append another socket's indented TCP_INFO line.
    # rto begins each stats section, before any of the counters used here.
    sections = list(re.finditer(r"\brto:",raw))
    if not sections: return None
    if len(sections) > 1: raw = raw[:sections[1].start()]
    fields = {}
    for key,v in COUNTER.findall(raw):
        fields.setdefault(key,v if key=="sk" else int(v))
    timer = re.search(r"\btimer:\(([^,]+),([^,]+),(\d+)\)",raw)
    fields.update(recvQ=int(m[1]),sendQ=int(m[2]),timer=timer[1] if timer else None,
                  retryCountdown=timer[2] if timer else None)
    return m[3],m[4],fields


class SocketSampler:
    def __init__(self,links,window_seconds):
        from sdk_docker import docker
        self.pool = ThreadPoolExecutor(max_workers=4)
        def collect(node):
            peers = {n.transit:n.index for n in links.validators if n.side!=node.side}
            raw = docker("run","--pull=never","--rm","--network","container:"+node.name,
                         "--cap-drop","ALL","--security-opt","no-new-privileges",
                         links.image,"python3","-c",PROBE,node.transit,json.dumps(peers),str(window_seconds),
                         timeout=window_seconds+35)
            return json.loads(raw)
        self.jobs = {n.index:self.pool.submit(collect,n) for n in links.validators}

    def close(self):
        self.pool.shutdown(wait=True)

    def finish(self,receipt):
        try:
            samples = {n:f.result() for n,f in self.jobs.items()}
            return summarize(receipt,samples)
        except (RuntimeError, ValueError, subprocess.SubprocessError) as error:
            # An optional probe failure must remain distinguishable from the ledger audit.
            return dict(available=False, errorType=type(error).__name__)


def relative(receipt,node):
    heal=receipt["heal"]
    origin=heal["linksChangedMonotonicNs"]
    clock=receipt.get("recoveryTimeline",{}).get("clockSamples",{})
    calibration=clock.get(str(node),clock.get(node))
    if calibration:
        samples=[calibration["before"],calibration["after"]]
        return lambda ns:align(ns,samples,origin)
    utc_ns=round(datetime.fromisoformat(heal["linksChangedUtc"]).timestamp()*1e9)
    return lambda ns:(round((ns-utc_ns)/1e6,1),None)


def summarize(receipt, raw_by_node):
    # Old traces include an observer. Only the four established validator pairs qualify.
    ips = {ip:i for raw in raw_by_node.values() for ip,i in raw["peers"].items() if i in range(4)}
    heal=receipt["heal"]
    attach_started=round((heal["startedMonotonicNs"]-heal["linksChangedMonotonicNs"])/1e6,1)
    directions=[]
    archive=False
    for node,raw in sorted(raw_by_node.items()):
        convert=relative(receipt,node)
        snapshots=[]
        for i,entry in enumerate(raw["samples"]):
            if len(entry)==2:
                archive=True
                start,lines=entry
                # The historical collector calls sleep(0.35) AFTER ss exits and its
                # output is parsed. Subtract that mandatory sleep from the next
                # sample's start to bound this ss snapshot without fabricating an end.
                # As with cross-host alignment, this assumes a stable guest wall clock.
                if i+1==len(raw["samples"]): break
                end=raw["samples"][i+1][0]-350_000_000
                if end<start: raise ValueError("guest clock did not cover the archived sampler interval")
            else:
                start,end,lines=entry
            lower,err=convert(start)
            upper,_=convert(end)
            sockets={}
            for line in lines:
                result=parse_row(line)
                if result is None: continue
                src,dst,values=result
                peer=raw["peers"].get(dst)
                if ips.get(src)!=node or peer not in range(4) or peer//2==node//2: continue
                if peer in sockets: raise ValueError("ambiguous long-lived validator socket")
                sockets[peer]=values
            snapshots.append((lower,upper,err,sockets))
        for peer in sorted(i for i in range(4) if node//2!=i//2):
            row=dict(node=node,peer=peer,baseline=None,firstRx=None,firstAck=None,
                     initialAfterReattach=None,coverage="missing pre-reattach socket")
            directions.append(row)
            # With calibration use the upper timing bound to prove the baseline predates even the reattach call.
            before=[i for i,s in enumerate(snapshots) if s[1]+(s[2] or 0)<=attach_started and peer in s[3]]
            if not before: continue
            idx=before[-1]
            previous=snapshots[idx]
            baseline=previous[3][peer]
            row.update(baseline=describe(previous,baseline),coverage="continuous")
            for current in snapshots[idx+1:]:
                v=current[3].get(peer)
                prev=previous[3][peer]
                if v is None or (baseline.get("sk") is not None and v.get("sk")!=baseline["sk"]):
                    row["coverage"]="socket missing or replaced"
                    break
                fields=("bytes_received","bytes_acked")
                if any(k not in v or k not in prev for k in fields):
                    row["coverage"]="missing payload counters"
                    break
                if any(v[k]<prev[k] for k in fields):
                    row["coverage"]="socket counters reset"
                    break
                if current[0]-(current[2] or 0)>=0 and row["initialAfterReattach"] is None:
                    row["initialAfterReattach"]=describe(current,v)
                for event_name,key in zip(("firstRx","firstAck"),fields):
                    if v[key]==prev[key] or row[event_name] is not None: continue
                    lo=round(previous[0]-(previous[2] or 0),1)
                    hi=round(current[1]+(current[2] or 0),1)
                    if hi < 0: continue
                    row[event_name]=dict(intervalMs=[lo,hi],deltaBytes=v[key]-prev[key],
                                         sinceBaselineBytes=v[key]-baseline[key])
                previous=current
    def first(key):
        matches=[r for r in directions if r[key] is not None]
        if not matches: return None
        winner=min(matches,key=lambda r:r[key]["intervalMs"][1])
        return dict(intervalMs=[min(r[key]["intervalMs"][0] for r in matches),winner[key]["intervalMs"][1]],
                    earliestObservedAtNode=winner["node"],peer=winner["peer"],observedDeltaBytes=winner[key]["deltaBytes"])
    return dict(available=True, reference=f"Milliseconds since {restore_reference(receipt)}.",probeIntervalMs=350,
                expectedEndpointDirections=8,baselineEndpointDirections=sum(r["baseline"] is not None for r in directions),
                endpointDirectionsWithRx=sum(r["firstRx"] is not None for r in directions),
                endpointDirectionsWithAck=sum(r["firstAck"] is not None for r in directions),
                firstObservedPayloadReceived=first("firstRx"),firstObservedAcknowledgment=first("firstAck"),
                continuityCheck=("Both endpoints use their established validator ports on the same IP pair. "
                                 "Missing samples, decreased counters and any observed socket-cookie change end the series. "
                                 "Legacy captures carry no socket cookies."),
                importedLegacySamples=archive,calibrated=bool(receipt.get("recoveryTimeline",{}).get("clockSamples")),
                meaning="An increase in bytes_received means TCP accepted payload into an existing validator connection. "
                        "Payload can be gossip or consensus. bytes_acked describes the reverse acknowledgment path. "
                        "Sampling brackets the event. An interval straddling zero leaves its relation to reattachment uncertain. "
                        "Historical sample brackets exclude unmeasured host/guest clock error.",
                producerSlotTargetMs=3000,
                observerFirstFinalizedAfterReattachMs=receipt.get("firstFinalityAfterLinksReturnedMs"),
                directions=directions)


def describe(sample, fields):
    # No addresses, socket IDs, or absolute counters are needed in a public report.
    return dict(sampleMs=[sample[0],sample[1]],clockAlignmentEstimateMs=sample[2],sendQueueBytes=fields["sendQ"],
                receiveQueueBytes=fields["recvQ"],rtoMs=fields.get("rto"),backoffExponent=fields.get("backoff",0),
                timer=fields["timer"],retryCountdown=fields["retryCountdown"],
                unacknowledgedSegments=fields.get("unacked",0),unsentBytes=fields.get("notsent",0))


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--receipt",type=Path,required=True)
    parser.add_argument("--samples",type=Path,help="import four archived tcp-N.json files collected alongside this receipt")
    args=parser.parse_args()
    receipt=json.loads(args.receipt.read_text())
    result=summarize(receipt,{n:json.loads((args.samples/f"tcp-{n}.json").read_text()) for n in range(4)}) if args.samples else receipt["socketRecovery"]
    print(json.dumps(result,indent=2))
