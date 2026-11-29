#!/usr/bin/env python3
"""Prepare one timed-mining pilot spec and collect read-only local observations."""
import argparse
import datetime as dt
import hashlib
import http.client
import json
import math
import statistics
import subprocess
import time
from pathlib import Path


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def save(path, data):
    with path.open('x') as target:
        json.dump(data, target, indent=2, allow_nan=False)
        target.write('\n')


def create(a):
    # All other fields come from the distributed rehearsal spec.
    spec = json.loads(a.base.read_bytes())
    start = dt.datetime.fromisoformat(a.start.replace('Z', '+00:00'))
    if start.tzinfo is None:
        raise ValueError('specify a timezone in --start')
    if not 1 <= a.difficulty < 2**32 or not 1 <= a.end <= 10_000:
        raise ValueError('expected positive 32-bit difficulty and 1–10000 measurement blocks')
    spec.update(mining_start_ms=int(start.timestamp() * 1000), difficulty=a.difficulty,
                bootstrap_height=a.end + 16, snapshot_height=a.end + 24, pow_blocks=a.end + 32)
    if spec['mining_start_ms'] <= 0 or not spec['economy'] or not spec['anchored_launch']:
        raise ValueError('expected a modern economic chain with an anchored launch')
    save(a.out, spec)
    return {'specSha256': digest(a.out), 'startUtc': start.isoformat(), 'observationEnd': a.end}


def get(port, path):
    link = http.client.HTTPConnection('127.0.0.1', port, timeout=3)
    try:
        link.request('GET', path)
        response = link.getresponse()
        if response.status != 200:
            raise ValueError(f'{path} returned HTTP {response.status}')
        return json.loads(response.read())
    finally:
        link.close()


def stats(values):
    if not values:
        return {'n': 0}
    values = sorted(values)
    return {'n': len(values), 'mean': statistics.mean(values), 'p50': statistics.median(values),
            'p95': values[math.ceil(.95 * len(values))-1], 'max': values[-1]}


def summarize(rows, observations):
    gaps = []
    work = 0
    for previous, current in zip(rows, rows[1:]):
        a, b = observations.get(previous['hash']), observations.get(current['hash'])
        if a and b and b['elapsedMs'] > a['elapsedMs']:
            gaps.append((b['elapsedMs'] - a['elapsedMs']) / 1000)
            work += current['work'] - previous['work']
    return {'from': rows[0]['height'], 'through': rows[-1]['height'],
            'observerIntervalsSeconds': stats(gaps),
            'observedChainWorkPerSecond': work/sum(gaps) if gaps else None,
            'headerIntervalsSeconds': stats([(b['timestampMs']-a['timestampMs'])/1000 for a,b in zip(rows,rows[1:])]),
            'minDifficulty': min(r['difficulty'] for r in rows), 'maxDifficulty': max(r['difficulty'] for r in rows)}


def observe(a):
    spec = json.loads(a.spec.read_bytes())
    if not spec.get('mining_start_ms') or not 1 <= a.end <= spec['bootstrap_height'] - 7:
        raise ValueError('measurement must fit the v9 PoW window with room for six confirmations')
    if not 1 <= a.poll_ms <= 60_000 or not 0 < a.seconds <= 604800 or a.phase < 1:
        raise ValueError('invalid polling duration, timeout or phase size')
    if a.clock_error_ms is not None and not 0 <= a.clock_error_ms <= 60_000:
        raise ValueError('invalid clock uncertainty')
    expected = json.loads(subprocess.check_output([a.node, 'wallet', 'genesis', '--genesis', a.spec], text=True))
    build = digest(a.node)
    start = time.monotonic()
    observations = {}
    errors = 0
    last = None
    genesis = None
    while time.monotonic() - start < a.seconds:
        try:
            tip = get(a.port, '/sync/tip')
        except (OSError, http.client.HTTPException):
            errors += 1
            time.sleep(a.poll_ms / 1000)
            continue
        genesis = genesis or tip['genesis']
        if tip['genesis'] != genesis or genesis != expected:
            raise ValueError('local node does not match the supplied pilot spec')
        if 1 <= tip['height'] <= a.end:
            observations.setdefault(tip['hash'], {'height': tip['height'], 'unixMs': time.time_ns()//1_000_000,
                'elapsedMs': round((time.monotonic()-start)*1000,3)})
        last = tip
        if last['height'] >= a.end + 6:
            break
        time.sleep(a.poll_ms / 1000)

    result = {'format':1, 'label': a.label, 'specSha256':digest(a.spec), 'binarySha256':build,
              'genesis':genesis, 'requestedEnd':a.end, 'clockErrorMs':a.clock_error_ms,'pollMs':a.poll_ms,
              'failedPolls':errors, 'complete':bool(last and last['height'] >= a.end+6),
              'observations':observations}
    if not result['complete']:
        result['lastSeenHeight'] = last['height'] if last else None
        save(a.out,result)
        return {'complete':False,'lastSeenHeight':result['lastSeenHeight']}

    # If the best branch moves while exporting evidence, fail rather than mix histories.
    rows = []
    difficulty = spec['difficulty']
    cumulative = 0
    last_time = spec['mining_start_ms']
    for height in range(1,a.end+1):
        block = get(a.port, '/block/'+str(height))
        if block['genesis'] != genesis or block['height'] != height or block['kind'] != 'pow' or block['parent'] != (rows[-1]['hash'] if rows else genesis):
            raise ValueError('inconsistent canonical PoW export; rerun observation')
        parent = height-1
        if parent >= 18 and (parent-2) % 16 == 0:
            span = rows[parent-2]['timestampMs']-rows[parent-18]['timestampMs']
            difficulty = max(1,min(2**32-1,difficulty*48_000//max(12_000,min(span,192_000))))
        cumulative += difficulty
        if (block['miningDifficulty'],block['cumulativeWork']) != (difficulty,cumulative) or block['miningTimestampMs'] <= last_time:
            raise ValueError('mining timestamps, work totals or retargets disagree')
        last_time = block['miningTimestampMs']
        rows.append({'height':height,'hash':block['hash'],'timestampMs':block['miningTimestampMs'],
                     'difficulty':block['miningDifficulty'],'work':block['cumulativeWork']})
    if get(a.port,'/sync/hash/'+str(a.end)) != rows[-1]['hash']:
        raise ValueError('canonical PoW tip changed during export')
    by_height = {r['height']:r['hash'] for r in rows}
    result.update(blocks=rows, finalizedAtSampling=last['finalized'],
                  observedDisplacedTips=sum(x!=by_height[v['height']] for x,v in observations.items()),
                  phases=[summarize(rows[i:i+a.phase],observations) for i in range(0,len(rows),a.phase)])
    save(a.out,result)
    return {k:result[k] for k in ('complete','observedDisplacedTips','phases')}


def compare(a):
    reports = [json.loads(path.read_bytes()) for path in a.receipts]
    if len(reports)<2 or not all(r.get('complete') and r.get('format')==1 for r in reports):
        raise ValueError('need at least two completed operator receipts')
    first=reports[0]
    if len({r['label'] for r in reports})!=len(reports) or any(
            (r['genesis'], r['specSha256'],r['requestedEnd']) !=
            (first['genesis'],first['specSha256'],first['requestedEnd']) for r in reports):
        raise ValueError('compare distinct operator labels on the same genesis, spec and window')
    disagreements=[]
    spreads=[]
    for i,row in enumerate(first['blocks']):
        if any(r['blocks'][i]!=row for r in reports):
            disagreements.append(i+1)
            continue
        hits=[r['observations'].get(row['hash']) for r in reports]
        if all(hits):
            times=[h['unixMs'] for h in hits]
            spreads.append(max(times)-min(times))
    displaced={key for r in reports for key,val in r['observations'].items()
               if key!=r['blocks'][val['height']-1]['hash']}
    result={'genesis':first['genesis'],'through':first['requestedEnd'],'operators':[r['label'] for r in reports],
            'receiptSha256':[digest(p) for p in a.receipts],'disagreeingHeights':disagreements,
            'uniqueLocallyDisplacedTips':len(displaced),'commonTimedObservations':len(spreads)}
    if all(r['clockErrorMs'] is not None for r in reports):
        result['crossHostFirstSeenSpreadMs']=stats(spreads)
        result['maxPairClockUncertaintyMs']=sum(sorted((r['clockErrorMs'] for r in reports),reverse=True)[:2])
    save(a.out,result)
    return result


def main():
    p=argparse.ArgumentParser(description=__doc__)
    cmd=p.add_subparsers(dest='command',required=True)
    make=cmd.add_parser('create');make.set_defaults(fn=create)
    make.add_argument('--base',type=Path,default=Path(__file__).with_name('testnet-spec.json'))
    make.add_argument('--start',required=True);make.add_argument('--difficulty',type=int,required=True)
    make.add_argument('--end',type=int,default=192)
    obs=cmd.add_parser('observe');obs.set_defaults(fn=observe)
    obs.add_argument('--spec',type=Path,required=True);obs.add_argument('--node',type=Path,required=True)
    obs.add_argument('--label',required=True);obs.add_argument('--port',type=int,default=9944)
    obs.add_argument('--end',type=int,default=192);obs.add_argument('--phase',type=int,default=48)
    obs.add_argument('--poll-ms',type=int,default=100);obs.add_argument('--seconds',type=int,default=3600)
    obs.add_argument('--clock-error-ms',type=float)
    cmp=cmd.add_parser('compare');cmp.set_defaults(fn=compare);cmp.add_argument('receipts',nargs='+',type=Path)
    for parser in (make,obs,cmp):
        parser.add_argument('--out',type=Path,required=True)
    args=p.parse_args()
    if args.out.exists():
        p.error('choose a fresh output file')
    print(json.dumps(args.fn(args), indent=2))


if __name__=='__main__':
    main()
