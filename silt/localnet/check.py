#!/usr/bin/env python3
"""Read the state of the silt-p3 network over RPC and Prometheus.

Usage:
  check.py status                 one line per node: best, finalized, peers, round
  check.py watch SECONDS [OUT]    sample every 3 s; record finalized hashes per height and
                                  fail on any conflict; write samples to OUT (jsonl)
  check.py committee              committee seats and which node holds them
  check.py seats                  seat statuses (via state queries of each node's localSeats)
  check.py metrics                Prometheus silt_finality_* counters per node
  check.py conflicts              compare finalized hashes at every height across nodes
  check.py lag FILE [T0 [T1]]     from a watch file: per block, time from first seen as best
                                  to first seen finalized (any up node), p50/p99/max seconds

Nodes are reached on 127.0.0.1:2994<i> (RPC) and 127.0.0.1:2961<i> (Prometheus).
"""
import json
import sys
import time
import urllib.request

NODES = [1, 2, 3, 4, 5, 6]
CHECKED = {}


def rpc(i, method, params=None, timeout=5):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params or []}).encode()
    req = urllib.request.Request(f"http://127.0.0.1:{29940 + i}", body, {"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        out = json.loads(r.read())
    if "error" in out:
        raise RuntimeError(out["error"])
    return out["result"]


def up(i):
    try:
        rpc(i, "system_health", timeout=2)
        return True
    except Exception:
        return False


def head(i):
    best = rpc(i, "chain_getHeader")
    fin_hash = rpc(i, "chain_getFinalizedHead")
    fin = rpc(i, "chain_getHeader", [fin_hash])
    return int(best["number"], 16), int(fin["number"], 16), fin_hash


def block_hash(i, n):
    return rpc(i, "chain_getBlockHash", [n])


def metrics(i):
    out = {}
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{29610 + i}/metrics", timeout=3) as r:
            for line in r.read().decode().splitlines():
                if line.startswith("silt_finality") or line.startswith("substrate_block_height"):
                    k, v = line.rsplit(" ", 1)
                    out[k] = float(v)
    except Exception:
        pass
    return out


def status():
    rows = []
    for i in NODES:
        if not up(i):
            rows.append({"node": i, "up": False})
            continue
        best, fin, _ = head(i)
        peers = rpc(i, "system_health")["peers"]
        rs = rpc(i, "siltConsensus_roundState")
        rows.append({"node": i, "up": True, "best": best, "finalized": fin, "peers": peers,
                     "set": rs and rs["setId"], "round": rs and rs["round"]})
    return rows


def conflicts(known=None):
    """Return (conflicts, known) where known maps height -> hash seen finalized."""
    known = known if known is not None else {}
    found = []
    for i in NODES:
        if not up(i):
            continue
        _, fin, _ = head(i)
        # Re-check the last 3 heights (cheap) plus anything new since the last sample.
        last = CHECKED.get(i, 0)
        start = max(1, fin - 50, last - 3)
        CHECKED[i] = fin
        for n in range(start, fin + 1):
            h = block_hash(i, n)
            if n in known and known[n] != h:
                found.append({"height": n, "node": i, "hash": h, "other": known[n]})
            known.setdefault(n, h)
    return found, known


def committee():
    for i in NODES:
        if up(i):
            members = rpc(i, "siltConsensus_committee", [None]) or []
            holders = {}
            for j in NODES:
                if up(j):
                    for s in rpc(j, "siltConsensus_localSeats"):
                        holders[s["seat"]] = j
            return [{"seat": m["seat"], "node": holders.get(m["seat"])} for m in members]
    return []


def seats():
    out = []
    for i in NODES:
        if up(i):
            for s in rpc(i, "siltConsensus_localSeats"):
                s["node"] = i
                out.append(s)
    return out


def watch(seconds, path=None):
    known = {}
    f = open(path, "a") if path else None
    end = time.time() + seconds
    bad = []
    while time.time() < end:
        t = time.time()
        try:
            rows = status()
            c, known = conflicts(known)
        except Exception as e:  # a node restarting mid-call
            rows, c = [{"error": str(e)}], []
        bad += c
        rec = {"t": t, "nodes": rows, "conflicts": c}
        if f:
            f.write(json.dumps(rec) + "\n")
            f.flush()
        time.sleep(1)
    return bad


def lag(path, t0=0.0, t1=1e18):
    seen, fin = {}, {}
    for line in open(path):
        rec = json.loads(line)
        t = rec["t"]
        if not (t0 <= t <= t1):
            continue
        for r in rec["nodes"]:
            if not r.get("up"):
                continue
            seen.setdefault(r["best"], t)
            for n in range(max(1, r["finalized"] - 30), r["finalized"] + 1):
                fin.setdefault(n, t)
    lags = sorted(fin[n] - seen[n] for n in fin if n in seen and fin[n] >= seen[n])
    if not lags:
        return {"blocks": 0}
    q = lambda p: round(lags[min(len(lags) - 1, int(len(lags) * p))], 1)
    return {"blocks": len(lags), "p50": q(0.5), "p99": q(0.99), "max": round(lags[-1], 1)}


def main():
    cmd = sys.argv[1] if len(sys.argv) > 1 else "status"
    if cmd == "status":
        for r in status():
            print(json.dumps(r))
    elif cmd == "committee":
        print(json.dumps(committee()))
    elif cmd == "seats":
        for s in seats():
            print(json.dumps(s))
    elif cmd == "metrics":
        for i in NODES:
            print(i, json.dumps(metrics(i)))
    elif cmd == "conflicts":
        c, _ = conflicts()
        print(json.dumps(c))
        sys.exit(1 if c else 0)
    elif cmd == "lag":
        a = [float(x) for x in sys.argv[3:5]]
        print(json.dumps(lag(sys.argv[2], *a)))
    elif cmd == "watch":
        bad = watch(float(sys.argv[2]), sys.argv[3] if len(sys.argv) > 3 else None)
        print(json.dumps({"conflicts": bad}))
        sys.exit(1 if bad else 0)
    else:
        print(__doc__)
        sys.exit(2)


if __name__ == "__main__":
    main()
