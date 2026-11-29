"""Observe timed PoW retargets while a second independent mining node joins and leaves."""
import argparse
import concurrent.futures
import hashlib
import http.client
import json
import math
import statistics
import tempfile
import time
from pathlib import Path

from economy_network import stage_binary
from handoff import Node, require, reserve_ports, wait_for


def solve(node):
    conn = http.client.HTTPConnection('127.0.0.1', node.port, timeout=120)
    try:
        conn.request('POST', '/mine-once', headers={'Authorization':'Bearer ' + node.token})
        resp = conn.getresponse()
        body = json.loads(resp.read())
        if resp.status != 200:
            require('parent changed' in body['error'] or 'stopped' in body['error'],
                    f'unexpected mining error {resp.status}: {body}')
            return None
        return body['hash']
    finally:
        conn.close()


def stats(values):
    if not values:
        return {}
    values = sorted(values)
    return {'n':len(values), 'mean':statistics.mean(values), 'median':statistics.median(values),
            'p95':values[math.ceil(.95 * len(values))-1], 'max':values[-1]}


def run(binary, work, initial):
    binary = stage_binary(binary, work)
    spec = dict(pow_blocks=90, snapshot_height=78, bootstrap_height=70, anchored_launch=True,
                economy=True, difficulty=initial, seats=2, min_signers=2, min_self_bond=1,
                min_signing_stake=2, maturity=1, mining_start_ms=int(1000*time.time())-1000)
    (work/'spec.json').write_text(json.dumps(spec))
    ports=reserve_ports(3)
    nodes=[Node(name,p,ports,work,binary,key=i<2) for i,(name,p) in enumerate(zip(('a','b','observer'),ports))]
    first_seen=[{} for _ in nodes]
    completed=[]
    cancelled=0
    start=time.monotonic()
    try:
        for n in nodes:
            n.start()
        with concurrent.futures.ThreadPoolExecutor(max_workers=2) as threads:
            pending={}
            def sample():
                for i,n in enumerate(nodes):
                    tip=n.rpc('/sync/tip')
                    first_seen[i].setdefault(tip['hash'], time.monotonic()-start)
                return nodes[2].rpc('/sync/tip')['height']
            h=sample()
            while h<55 or pending:
                done=[i for i,f in pending.items() if f.done()]
                for i in done:
                    found=pending.pop(i).result()
                    if found:
                        completed.append(found)
                    else:
                        cancelled+=1
                for i in (0,1):
                    active=h<55 and (i==0 or 18<=h<36)
                    if active and i not in pending:
                        pending[i]=threads.submit(solve,nodes[i])
                time.sleep(.05)
                h=sample()
        wait_for('all peers selecting the same work',lambda:len({n.rpc('/sync/tip')['hash'] for n in nodes})==1)
        h=nodes[2].rpc('/sync/tip')['height']
        rows=[nodes[2].rpc('/block/'+str(i)) for i in range(1,h+1)]
        canonical={r['hash'] for r in rows}
        require(len(set(completed))==len(completed) and canonical.issubset(set(completed)),
                'missing successful mining calls')
        expected=initial
        accumulated=0
        for i,row in enumerate(rows,1):
            parent=i-1
            if parent>=18 and (parent-2)%16==0:
                span=rows[parent-2]['miningTimestampMs']-rows[parent-18]['miningTimestampMs']
                expected=max(1,min(2**32-1,expected*48000//max(12000,min(span,192000))))
            accumulated+=expected
            require((row['miningDifficulty'],row['cumulativeWork'])==(expected,accumulated),
                    'node disagrees with independent retarget calculation')
        def observation(row):
            seen=[m[row['hash']] for m in first_seen if row['hash'] in m]
            return max(seen)-min(seen) if len(seen)==len(nodes) else None
        observations=[observation(r) for r in rows]
        stages=[]
        for label,low,high in [('one miner',1,18),('two miners',19,36),('one miner again',37,h)]:
            segment=rows[low-1:high]
            arrivals=[first_seen[2].get(r['hash']) for r in segment]
            gaps=[b-a for a,b in zip(arrivals,arrivals[1:]) if a is not None and b is not None]
            stages.append({'stage':label,'firstHeight':low,'lastHeight':high,
                           'observerArrivalIntervalsSeconds':stats(gaps),
                           'difficulties':sorted(set(r['miningDifficulty'] for r in segment))})
        require(len(set(r['miningDifficulty'] for r in rows))>1,'no real adjustment observed')
        return {'binarySha256':hashlib.sha256(binary.read_bytes()).hexdigest(),'profile':spec,'scope':'three processes on one host',
                'genesis':rows[0]['genesis'],'tip':rows[-1]['hash'],'height':h,
                'submittedSolutions':len(completed),'canonicalSolutions':len(rows),
                'staleSolutions':len(set(completed)-canonical),'cancelledBeforeSubmission':cancelled,
                'targetSeconds':3,'pollSeconds':.05,
                'firstObservationSpreadSeconds':stats([v for v in observations if v is not None]),
                'stages':stages,'blocks':[{'height':r['height'],'hash':r['hash'],'millis':r['miningTimestampMs'],
                'difficulty':r['miningDifficulty'],'work':r['cumulativeWork']} for r in rows]}
    finally:
        for n in nodes:
            n.stop()


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--node',type=Path,required=True)
    p.add_argument('--initial-difficulty',type=int,default=300_000)
    p.add_argument('--report',type=Path,required=True)
    args=p.parse_args()
    if args.report.exists():
        p.error('choose a fresh report')
    with tempfile.TemporaryDirectory(prefix='silt-timed-mining-') as d:
        result=run(args.node.resolve(strict=True),Path(d),args.initial_difficulty)
    with args.report.open('x') as f:
        json.dump(result,f,indent=2)
        f.write('\n')
    print(result['height'], 'blocks verified;', result['staleSolutions'], 'stale solutions')
