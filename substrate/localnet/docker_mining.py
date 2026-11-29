"""Run the shipped timed mining pilot on three containers sharing one Docker engine."""

import argparse
import contextlib
import datetime as dt
import gzip
import hashlib
import json
import math
import platform
import statistics
import subprocess
import tarfile
import tempfile
import time
import uuid
from pathlib import Path

LABELS = ("miner-a", "miner-b", "observer")
PILOT_HOME = "/tmp/pilot-home"
NODE = "/usr/local/bin/silt-node"
PILOT = "/opt/silt/mining_pilot.py"
OPERATOR = ("/usr/bin/env", "python3", "/opt/silt/silt_operator.py", "--home", PILOT_HOME)

# The observer controller waits on its own loopback RPC. No operator port or
# host Docker socket is exposed to peers or to the outside network.
WAIT_AT_HEIGHT = """
import http.client, json, sys, time
wanted, seconds = map(int, sys.argv[1:])
deadline = time.monotonic() + seconds
while time.monotonic() < deadline:
    try:
        conn = http.client.HTTPConnection('127.0.0.1', 9944, timeout=2)
        conn.request('GET', '/sync/tip')
        response = conn.getresponse()
        tip = json.loads(response.read())
        if response.status == 200 and tip['height'] >= wanted:
            print(json.dumps(tip))
            break
    except (OSError, http.client.HTTPException):
        pass
    finally:
        conn.close()
    time.sleep(.08)
else:
    raise SystemExit(f'timed out waiting for local height {wanted}')
"""

READ_RPC = """
import http.client, sys
conn = http.client.HTTPConnection('127.0.0.1', 9944, timeout=5)
conn.request('GET', sys.argv[1])
response = conn.getresponse()
if response.status != 200:
    raise SystemExit(f'RPC {response.status} for {sys.argv[1]}')
print(response.read().decode())
conn.close()
"""


def docker(*args, timeout=60):
    result = subprocess.run(["docker", *map(str, args)], capture_output=True, text=True, timeout=timeout)
    if result.returncode:
        raise RuntimeError(result.stderr.strip() or result.stdout.strip() or f"Docker exited {result.returncode}")
    return result.stdout.strip()


def inside(container, *args, timeout=60):
    return docker("exec", container, *args, timeout=timeout)


def wait_height(container, height, deadline):
    remaining = math.ceil(deadline - time.monotonic())
    if remaining < 1:
        raise TimeoutError(f"pilot deadline reached before height {height}")
    output = inside(container, "python3", "-c", WAIT_AT_HEIGHT, height, remaining, timeout=remaining + 8)
    return json.loads(output)


def quantiles(values):
    if not values:
        return {"n": 0}
    values = sorted(values)
    return {"n": len(values), "mean": statistics.mean(values), "p50": statistics.median(values),
            "p95": values[math.ceil(.95 * len(values))-1], "max": values[-1]}


def check(condition, message):
    if not condition:
        raise RuntimeError(message)


def read_at(container, height):
    return json.loads(inside(container, "python3", "-c", READ_RPC, f"/block/{height}"))


def agree_after_stop(containers):
    stop = time.monotonic() + 25
    while time.monotonic() < stop:
        replies = [json.loads(inside(c, "python3", "-c", READ_RPC, "/sync/tip")) for c in containers]
        if len({r["hash"] for r in replies}) == 1:
            return replies[0]
        time.sleep(.2)
    raise RuntimeError("stopped miners and observer did not converge on one tip")


def run(args, work):
    image = json.loads(docker("image", "inspect", args.image))[0]
    engine = docker("info", "--format", "{{.OSType}}/{{.Architecture}} {{.NCPU}} {{.ServerVersion}}")
    engine_arch = engine.split()[0].split("/")[1]
    aliases = {"aarch64": "arm64", "x86_64": "amd64"}
    check(image["Os"] == "linux" and aliases.get(engine_arch, engine_arch) == image["Architecture"],
          "mining calibration requires an image native to this Docker engine")
    tag = "silt-pilot-" + uuid.uuid4().hex[:12]
    containers = [tag + "-" + label for label in LABELS]
    phase = args.phase_blocks
    end = phase * 4
    processes = []
    with contextlib.ExitStack() as cleanup:
        network_id = docker("network", "create", "--internal", "--label", "silt.run="+tag, tag)
        cleanup.callback(docker, "network", "rm", network_id)
        for container, label in zip(containers, LABELS):
            cid = docker("run", "-d", "--name", container, "--network", network_id, "--network-alias", label,
                         "--label", "silt.run="+tag, image["Id"], "sleep", "infinity")
            # Only use IDs returned by this run for teardown.
            cleanup.callback(docker, "rm", "-f", cid)
        miner, second, observer = containers
        check(inside(miner, "which", "silt-node") == NODE, "unexpected release binary location")
        benchmark = json.loads(inside(miner, "miner_benchmark", "1", "512", "32768", timeout=180))
        bench_digest = inside(miner, "sha256sum", "/usr/local/bin/miner_benchmark").split()[0]
        initial = max(1, min(2**32-1, round(benchmark["hashes_per_second"] * 3)))
        start = dt.datetime.now(dt.timezone.utc).isoformat()
        info = json.loads(inside(miner, "python3", PILOT, "create", "--start", start, "--end", end,
                                 "--difficulty", initial, "--out", "/tmp/pilot.json"))
        spec_file = work / "pilot.json"
        docker("cp", f"{miner}:/tmp/pilot.json", spec_file)
        spec = json.loads(spec_file.read_bytes())
        idents = []
        for label, c in zip(LABELS, containers):
            if c != miner:
                docker("cp", spec_file, c+":/tmp/pilot.json")
            init = [*OPERATOR, "init", "--node", NODE, "--spec", "/tmp/pilot.json",
                    "--peer-listen", "0.0.0.0:30333"]
            for other in LABELS:
                if other != label:
                    init.extend(["--peer", other+":30333"])
            if c == observer:
                init.append("--observer")
            idents.append(json.loads(inside(c, *init)))
        check(len({i["genesis"] for i in idents}) == 1, "distinct container genesis hashes")
        check(idents[0]["identity"]["account"] != idents[1]["identity"]["account"], "duplicate miner keys")
        for c in containers:
            docker("exec", "-d", c, *OPERATOR, "run", "--interval-ms", "50")
        for c in containers:
            wait_height(c, 0, time.monotonic()+45)
        # A single container runs one collector next to its node. All three
        # collectors are started before the first miner receives its command.
        for label, c in zip(LABELS, containers):
            command = ["docker", "exec", c, "python3", PILOT, "observe", "--node", NODE,
                       "--spec", "/tmp/pilot.json", "--end", str(end), "--phase", str(phase),
                       "--label", label, "--seconds", str(args.seconds), "--poll-ms", str(args.poll_ms),
                       "--out", "/tmp/receipt.json"]
            process = subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
            processes.append(process)
            cleanup.callback(finish_process, process)

        deadline = time.monotonic() + args.seconds
        events = []
        for height, c, label, command in ((0, miner, "miner-a", "mine-on"),
                                          (phase, second, "miner-b", "mine-on"),
                                          (2*phase, second, "miner-b", "mine-off"),
                                          (3*phase, second, "miner-b", "mine-on")):
            trigger = wait_height(observer, height, deadline)
            inside(c, *OPERATOR, command)
            current = json.loads(inside(c, "python3", "-c", READ_RPC, "/sync/tip"))
            events.append({"observedHeight": trigger["height"], "observedHash": trigger["hash"],
                           "miner": label, "action": command, "minerHeightAfterCommand": current["height"]})
            print(f"{label} {command} at observer height {trigger['height']}", flush=True)

        wait_height(observer, end + 6, deadline)
        for proc in processes:
            _, err = proc.communicate(timeout=max(5, deadline-time.monotonic()+5))
            check(proc.returncode == 0, f"container mining collector failed: {err}")
        for c in (miner, second):
            inside(c, *OPERATOR, "mine-off")
        stopped = agree_after_stop(containers)
        reports = []
        for c, label in zip(containers, LABELS):
            path = work / (label + ".json")
            docker("cp", c+":/tmp/receipt.json", path)
            reports.append(json.loads(path.read_bytes()))
            if c != observer:
                docker("cp", path, f"{observer}:/tmp/{label}.json")
        compare = json.loads(inside(observer, "python3", PILOT, "compare",
                                    "/tmp/miner-a.json", "/tmp/miner-b.json", "/tmp/receipt.json",
                                    "--out", "/tmp/compared.json"))
        check(not compare["disagreeingHeights"] and compare["commonTimedObservations"] > 0,
              "incomplete or inconsistent mining receipts")
        check({(r["genesis"], r["specSha256"], r["binarySha256"]) for r in reports} ==
              {(idents[0]["genesis"], info["specSha256"], idents[0]["binary_sha256"])},
              "collectors did not use the configured spec and binary")

        end_blocks = [read_at(c, end) for c in containers]
        block = end_blocks[0]
        check(all(b == block for b in end_blocks), "inconsistent end-of-pilot ledger")
        issued = end * 250_000_000
        check((block["powIssued"], block["posIssued"], block["existing"]) == (issued, 0, issued),
              "issuance or existing supply differs from the timed pilot subsidy schedule")
        balances = {bytes(acct).hex(): n for acct, n in block["ledger"]["balances"]}
        for _, acct, amount in block["ledger"]["immature"]:
            who = bytes(acct).hex()
            balances[who] = balances.get(who, 0) + amount
        rewards = {label: balances.get(identity["identity"]["account"], 0)
                   for label, identity in zip(LABELS[:2], idents[:2])}
        check(all(rewards.values()) and sum(rewards.values()) == issued,
              "canonical mining rewards do not reconcile to the two live miners")
        observer_report = reports[-1]
        rows = observer_report["blocks"]
        adjustments = [dict(height=row["height"], difficulty=row["difficulty"])
                       for row in rows if row["height"] >= 19 and (row["height"]-19)%16 == 0]
        for i in range(4):
            check(any(i*phase < a["height"] <= (i+1)*phase for a in adjustments), "stage lacks retarget")
        check(len({a["difficulty"] for a in adjustments}) > 1, "difficulty never changed")
        spreads = []
        for row in rows:
            hits = [r["observations"].get(row["hash"]) for r in reports]
            if all(hits):
                times = [h["unixMs"] for h in hits]
                spreads.append(max(times)-min(times))
        return {"scope": "One Docker engine; two independently keyed mining containers and one observer; one physical host.",
                "profile": spec, "genesis": compare["genesis"], "specSha256": info["specSha256"],
                "targetSeconds": 3, "authoringIntervalMs": 50, "collectorPollingMs": args.poll_ms,
                "engine": engine, "dockerContext": docker("context", "show"),
                "hostMachine": platform.machine(), "imageId": image["Id"], "imagePlatform": image["Os"]+"/"+image["Architecture"],
                "nodeSha256": idents[0]["binary_sha256"], "singleThreadCalibration": benchmark,
                "benchmarkSha256": bench_digest, "defaultInitialDifficulty": initial,
                "stageChanges": events, "retargets": adjustments,
                "observerStages": observer_report["phases"], "comparison": compare,
                "sharedClockFirstObservationSpreadMs": quantiles(spreads),
                "observerReadout": [{"label": r["label"], "missedPolls": r["failedPolls"],
                                     "observedTips": len(r["observations"]), "observedDisplacedTips": r["observedDisplacedTips"],
                                     "canonicalObserved": sum(b["hash"] in r["observations"] for b in rows)}
                                    for r in reports],
                "canonicalThrough": end, "canonicalHash": block["hash"], "canonicalStateRoot": block["stateRoot"],
                "powIssued": issued, "stakingIssued": block["posIssued"], "existing": block["existing"],
                "minerRewardsIncludingImmatureGrains": rewards, "convergedStoppedTip": stopped,
                "interpretation": "First-seen gaps include polling and local peering. Search timestamps precede successful seals. Displaced tips count only observed departures. No wide-area or second-CPU measurement."}


def finish_process(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def archive_observations(folder, report, target):
    """Preserve precisely the public files whose digests the pilot compared."""
    expected = dict(zip((name + ".json" for name in LABELS), report["comparison"]["receiptSha256"]))
    expected["pilot.json"] = report["specSha256"]
    for name, digest in expected.items():
        check(hashlib.sha256((folder / name).read_bytes()).hexdigest() == digest,
              "public observation changed since comparison: " + name)
    with target.open("xb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as zipped:
            with tarfile.open(fileobj=zipped, mode="w", format=tarfile.USTAR_FORMAT) as tar:
                for name in sorted(expected):
                    path = folder / name
                    member = tarfile.TarInfo(name)
                    member.size = path.stat().st_size
                    member.mode = 0o644
                    with path.open("rb") as source:
                        tar.addfile(member, source)
    return {"file": target.name, "sha256": hashlib.sha256(target.read_bytes()).hexdigest(),
            "filesSha256": expected}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--image", default="silt-operator:v8-local")
    p.add_argument("--phase-blocks", type=int, default=48)
    p.add_argument("--seconds", type=int, default=2400)
    p.add_argument("--poll-ms", type=int, default=80)
    p.add_argument("--report", type=Path, required=True)
    p.add_argument("--raw-dir", type=Path, help="fresh directory to retain the three public collector receipts and spec")
    args = p.parse_args()
    archive = args.report.with_suffix(".tar.gz")
    if args.report.exists() or archive.exists() or not (20 <= args.phase_blocks <= 240 and 10 <= args.poll_ms <= 1000 and args.seconds > 0):
        p.error("choose a new report and 20–240 blocks per stage, 10–1000 ms polls and a positive timeout")
    if args.raw_dir:
        args.raw_dir.mkdir()
        result = run(args, args.raw_dir)
        result["publicObservations"] = archive_observations(args.raw_dir, result, archive)
    else:
        with tempfile.TemporaryDirectory(prefix="silt-docker-mining-") as tmp:
            result = run(args, Path(tmp))
            result["publicObservations"] = archive_observations(Path(tmp), result, archive)
    with args.report.open("x") as f:
        json.dump(result, f, indent=2)
        f.write("\n")
    print(f"Matched all {result['canonicalThrough']} heights across three containers", flush=True)


if __name__ == "__main__":
    main()
