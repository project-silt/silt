"""Continue a Docker mining pilot from independently replayed public block envelopes."""

import argparse
import gzip
import hashlib
import json
from pathlib import Path
import tempfile
import time
import uuid
from contextlib import ExitStack

from checkpoint_partition import brief
from docker_handoff import docker, parallel
from handoff import SUBSIDY, compact, native_holdings, require

NODE = "/usr/local/bin/silt-node"
HOME = "/tmp/timed-home"
OP = ["python3", "/opt/silt/silt_operator.py", "--home", HOME]

# Read only the public spec and published block envelopes. Never copy a node's
# private home or trust a remote state snapshot in place of verifying the blocks.
CAPTURE = """
import json, sys, time, urllib.request
from pathlib import Path
h, timeout = map(int,sys.argv[1:])
def read(path):
    with urllib.request.urlopen('http://127.0.0.1:9944'+path,timeout=5) as r:
        return json.load(r)
end=time.monotonic()+timeout
while time.monotonic()<end:
    tip=read('/sync/tip')
    if tip['height']>=h:break
    time.sleep(.25)
else:raise RuntimeError('observer did not reach requested public prefix')
hashes=[read(f'/sync/hash/{i}') for i in range(h+1)]
blocks=[]
while len(blocks)<h:
    start=len(blocks)
    page=read(f'/sync/blocks/{start}/{hashes[start]}/{min(32,h-start)}')
    if not page:raise RuntimeError('short public block page')
    blocks.extend(page)
if read(f'/sync/hash/{h}')!=hashes[-1]:raise RuntimeError('mining history moved during export')
print(json.dumps({'format':1,'spec':Path('/tmp/pilot.json').read_text(),'genesis':tip['genesis'],
                  'height':h,'hashes':hashes,'envelopes':blocks,'observed_tip':tip},separators=(',',':')))
"""


def sha(data):
    return hashlib.sha256(data).hexdigest()


def capture(args):
    if args.prefix.exists() or not 1 <= args.height <= 10_000:
        raise ValueError("choose a new output and a pilot height from 1 through 10000")
    data = json.loads(
        docker(
            "exec",
            args.observer,
            "python3",
            "-c",
            CAPTURE,
            args.height,
            args.timeout,
            timeout=args.timeout + 30,
        )
    )
    require(
        len(data["envelopes"]) == data["height"]
        and data["hashes"][0] == data["genesis"],
        "bad prefix",
    )
    payload = json.dumps(data, separators=(",", ":")).encode()
    with args.prefix.open("xb") as out:
        out.write(gzip.compress(payload, mtime=0))
    print(
        "Saved public pilot headers and envelopes through",
        args.height,
        data["hashes"][-1],
        flush=True,
    )


RPC = """import json,sys,urllib.request
base='http://127.0.0.1:9944'
print(json.dumps([json.load(urllib.request.urlopen(base+p,timeout=12)) for p in sys.argv[1:]]))"""
MINE_ONE = """import json,urllib.request
from pathlib import Path
token=Path('/tmp/timed-home/control.token').read_text().strip()
request=urllib.request.Request('http://127.0.0.1:9944/mine-once',data=b'',headers={'Authorization':'Bearer '+token})
try:
    print(json.dumps(json.load(urllib.request.urlopen(request,timeout=120))))
except urllib.error.HTTPError as error:
    raise SystemExit('mining request declined: '+error.read().decode())"""
POS_CLOCK = """import json,sys,time,urllib.request
from pathlib import Path
first, last, timeout=map(int,sys.argv[1:]); end=time.monotonic()+timeout; arrivals=[]
while time.monotonic()<end:
    tip=json.load(urllib.request.urlopen('http://127.0.0.1:9944/sync/tip',timeout=5)); now=time.monotonic_ns()
    if tip['finalized']>=first+len(arrivals):
        if tip['finalized']!=first+len(arrivals):raise RuntimeError('missed an individual staking height')
        arrivals.append([tip['finalized'],now])
        if arrivals[-1][0]==last:break
    time.sleep(.05)
else:raise RuntimeError('staking progress deadline elapsed')
Path('/tmp/pos-observations.json').write_text(json.dumps(arrivals))"""


def rpc(container, *paths):
    return json.loads(docker("exec", container, "python3", "-c", RPC, *paths))


def operator(container, *args):
    return json.loads(docker("exec", container, *OP, *args))


def wait_for(description, test, timeout=60):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if test():
            return
        time.sleep(0.2)
    raise TimeoutError("timed out " + description)


def public_inputs(args, directory):
    import tarfile

    saved = json.loads(gzip.decompress(args.prefix.read_bytes()))
    report = json.loads(args.mining_report.read_bytes())
    spec = json.loads(saved["spec"])
    start = saved["height"]
    sampled = report["canonicalThrough"]
    require(
        saved["format"] == 1
        and spec == report["profile"]
        and spec["mining_start_ms"] > 0
        and spec["sessions"],
        "wrong timed session profile",
    )
    require(
        saved["genesis"] == report["genesis"]
        and sha(saved["spec"].encode()) == report["specSha256"],
        "wrong pilot or spec bytes",
    )
    require(
        len(saved["hashes"]) == start + 1
        and len(saved["envelopes"]) == start
        and saved["hashes"][0] == report["genesis"],
        "incomplete public prefix",
    )
    require(
        sampled + 6 <= start < spec["bootstrap_height"]
        and saved["hashes"][sampled] == report["canonicalHash"],
        "prefix must include measured PoW interval and six successors before first election",
    )
    stopped = report["convergedStoppedTip"]
    require(
        stopped["height"] >= start
        and (stopped["height"] != start or saved["hashes"][-1] == stopped["hash"]),
        "stopped pilot tip disagrees with prefix",
    )
    filename = report["publicObservations"]["file"]
    archive = args.mining_report.parent / filename
    require(
        sha(archive.read_bytes()) == report["publicObservations"]["sha256"],
        "public pilot observations digest mismatch",
    )
    labels = ("miner-a", "miner-b", "observer")
    with tarfile.open(archive, "r:gz") as raw:
        for label in labels:
            receipt = json.load(raw.extractfile(label + ".json"))
            require(
                [row["hash"] for row in receipt["blocks"]]
                == saved["hashes"][1 : sampled + 1],
                "measured block hashes differ: " + label,
            )
    # This is the original Silt SCALE journal format (genesis, Vec<Envelope>).
    # The node verifies each envelope through its normal genesis replay entry point.
    seed = directory / "chain.scale"
    specfile = directory / "spec.json"
    seed.write_bytes(
        bytes.fromhex(saved["genesis"])
        + compact(start)
        + b"".join(bytes.fromhex(b) for b in saved["envelopes"])
    )
    specfile.write_text(saved["spec"])
    return saved, report, specfile, seed


def run(args, directory):
    saved, pilot, specfile, seed = public_inputs(args, directory)
    spec = pilot["profile"]
    image_info = json.loads(docker("image", "inspect", args.image))[0]
    image = image_info["Id"]
    archive_sha = image_info["Config"]["Labels"]["org.silt.archive.sha256"]
    require(
        archive_sha
        == "797d4a6a458013a88967d3d9e4491bb58a455352ada39a67be48eff474e28b15",
        "expected a build of the verified v8 source archive",
    )
    prefix = "silt-v9-handoff-" + uuid.uuid4().hex[:12]
    names = [prefix + "-" + str(i) for i in range(4)]
    require(
        spec["seats"] == 4 and spec["min_signers"] == 3,
        "rehearsal expects four seats and a three-signer minimum",
    )
    with ExitStack() as stack:
        docker(
            "network",
            "create",
            "--internal",
            "--label",
            "silt.test=timed-handoff",
            prefix,
        )
        stack.callback(docker, "network", "rm", prefix)
        for name in names:
            docker(
                "run",
                "--detach",
                "--name",
                name,
                "--network",
                prefix,
                "--cap-drop",
                "ALL",
                "--label",
                "silt.test=timed-handoff",
                image,
                "sleep",
                "infinity",
            )
            stack.callback(docker, "rm", "--force", name)

        def initialize(name):
            docker("cp", specfile, name + ":/tmp/spec.json")
            peers = [
                arg
                for peer in names
                if peer != name
                for arg in ("--peer", peer + ":30333")
            ]
            cfg = operator(
                name,
                "init",
                "--node",
                NODE,
                "--spec",
                "/tmp/spec.json",
                "--peer-listen",
                "0.0.0.0:30333",
                *peers,
            )
            require(cfg["genesis"] == saved["genesis"], "wrong genesis")
            docker("exec", name, "mkdir", "-p", HOME + "/data")
            docker("cp", seed, name + ":/tmp/public-chain.scale")
            # The store preserves the original journal with a hard link on the
            # first write. Create the operator-owned file in its private home.
            docker(
                "exec",
                name,
                "sh",
                "-c",
                "umask 077; cat /tmp/public-chain.scale > /tmp/timed-home/data/chain.scale",
            )
            docker(
                "exec",
                "-d",
                name,
                "sh",
                "-c",
                'exec "$@" >/tmp/node.log 2>&1',
                "sh",
                *OP,
                "run",
                "--interval-ms",
                "3000",
            )

            def ready():
                try:
                    return rpc(name, "/sync/tip")[0]["hash"] == saved["hashes"][-1]
                except RuntimeError:
                    return False

            wait_for("replaying public prefix on " + name, ready, 45)
            require(
                rpc(name, *["/sync/hash/" + str(h) for h in range(saved["height"] + 1)])
                == saved["hashes"],
                "replayed public history mismatch",
            )
            return cfg

        configs = parallel(names, initialize)
        accounts = [cfg["identity"]["account"] for cfg in configs]
        binary_sha = configs[0]["binary_sha256"]
        require(
            all(cfg["binary_sha256"] == binary_sha for cfg in configs),
            "runtime builds differ",
        )
        require(len(set(accounts)) == 4, "expected fresh independent keypairs")
        ledger = rpc(names[0], "/block/" + str(saved["height"]))[0]["ledger"]
        require(
            all(bytes(acct).hex() not in accounts for acct, _ in ledger["balances"])
            and not ledger["bonds"]
            and not ledger["nominations"],
            "new validators must begin unfunded",
        )
        first = saved["height"]
        mined = []
        bond = spec["min_self_bond"]

        def mine_next():
            h = first + len(mined) + 1
            owner = len(mined) % len(names)
            block = json.loads(
                docker("exec", names[owner], "python3", "-c", MINE_ONE, timeout=130)
            )
            require(
                block["height"] == h and block["kind"] == "pow",
                "expected one mining block",
            )

            def received(name):
                tip = rpc(name, "/sync/tip")[0]
                return (
                    tip["height"] >= h
                    and rpc(name, "/sync/hash/" + str(h))[0] == block["hash"]
                )

            wait_for(
                "distributing mining block " + str(h),
                lambda: all(parallel(names, received)),
                timeout=25,
            )
            mined.append(
                {"height": h, "hash": block["hash"], "account": accounts[owner]}
            )
            return block

        # Each of the four new accounts mines a payout. Successors unlock it.
        for _ in range(len(names) + spec["maturity"]):
            mine_next()
        funding = parallel(names, lambda n: operator(n, "status"))
        require(
            all(s["mature_free"] >= bond + 1_000_000 for s in funding),
            "fresh miners need mature funds for the bond and fee",
        )
        bonds = parallel(names, lambda n: operator(n, "bond", "--grains", str(bond)))
        wait_for(
            "relaying four genuine staking transactions",
            lambda: all(
                v[0]["count"] == 4 for v in parallel(names, lambda n: rpc(n, "/pool"))
            ),
            timeout=20,
        )
        bond_block = mine_next()
        balances = {
            bytes(acct).hex(): amount for acct, amount in bond_block["ledger"]["bonds"]
        }
        require(
            balances == dict.fromkeys(accounts, bond),
            "bond state differs from the four included signed bonds",
        )
        while first + len(mined) < spec["bootstrap_height"]:
            mine_next()
        candidates = parallel(
            names, lambda n: operator(n, "election", "--out", "/tmp/election.json")
        )
        manifest = candidates[0]["manifest"]
        elected = int(manifest["election_height"])
        require(
            all(c == candidates[0] for c in candidates)
            and set(row["account"] for row in candidates[0]["elected"])
            == set(accounts),
            "mined election or independent manifest mismatch",
        )
        terminal = elected + spec["pow_blocks"] - spec["bootstrap_height"]
        pos = terminal + 1
        last = pos + 16
        print(
            f"Funded election {elected}, terminal mining {terminal}, first staking {pos}",
            flush=True,
        )
        docker(
            "exec",
            "-d",
            names[0],
            "python3",
            "-c",
            POS_CLOCK,
            str(pos),
            str(last),
            "480",
        )
        parallel(
            names, lambda n: operator(n, "install", "--manifest", "/tmp/election.json")
        )
        while mined[-1]["height"] < terminal:
            mine_next()
        wait_for(
            "completing a staking session",
            lambda: all(
                v[0]["finalized"] >= last
                for v in parallel(names, lambda n: rpc(n, "/sync/tip"))
            ),
            timeout=240,
        )
        paths = ["/block/" + str(h) for h in range(terminal, last + 1)]
        views = parallel(names, lambda n: rpc(n, *paths))
        history = views[0]
        require(
            all(
                [brief(b) for b in view] == [brief(b) for b in history]
                for view in views
            ),
            "different finalized canonical histories",
        )
        for i, b in enumerate(history):
            require(
                b["height"] == terminal + i
                and b["kind"] == ("pow" if i == 0 else "pos")
                and b["powIssued"] == terminal * SUBSIDY
                and b["posIssued"] == i * SUBSIDY
                and b["existing"] == (terminal + i) * SUBSIDY,
                "unexpected canonical phase, issuance, or supply",
            )
            require(
                native_holdings(b["ledger"]) == b["existing"],
                "balance/issuance mismatch",
            )
            if i:
                require(
                    b["parent"] == history[i - 1]["hash"]
                    and len(set(b["signers"])) >= 3,
                    "broken PoS chain or missing signing quorum",
                )
        wait_for(
            "recording local PoS observations",
            lambda: (
                docker(
                    "exec",
                    names[0],
                    "sh",
                    "-c",
                    "test -f /tmp/pos-observations.json && echo ready || true",
                )
                == "ready"
            ),
            timeout=3,
        )
        arrivals = json.loads(
            docker("exec", names[0], "cat", "/tmp/pos-observations.json")
        )
        seconds = [(b[1] - a[1]) / 1e9 for a, b in zip(arrivals, arrivals[1:])]
        import statistics

        return {
            "scope": "Continuation of a public timed PoW prefix with four newly keyed local Linux containers. One operator and one physical Docker host.",
            "image_id": image,
            "source_archive_sha256": archive_sha,
            "node_sha256": binary_sha,
            "mining_pilot_image_id": pilot["imageId"],
            "mining_pilot_node_sha256": pilot["nodeSha256"],
            "genesis": saved["genesis"],
            "spec_sha256": pilot["specSha256"],
            "mining_report_sha256": sha(args.mining_report.read_bytes()),
            "prefix_file": args.prefix.name,
            "prefix_sha256": sha(args.prefix.read_bytes()),
            "legacy_journal_sha256": sha(seed.read_bytes()),
            "measured_history_agreeing_through": pilot["canonicalThrough"],
            "replayed_prefix_height": first,
            "replayed_prefix_tip": saved["hashes"][-1],
            "pilot_stopped_tip": pilot["convergedStoppedTip"],
            "nodes_replaying_every_prior_hash": 4,
            "post_prefix_mining": "One manual mine-once request at a time, rotating among the four newly generated accounts. These intervals are excluded from the timed mining pilot.",
            "funded_by_mining": mined,
            "new_validators": accounts,
            "self_bonds": bonds,
            "bond_block": bond_block["height"],
            "election": manifest,
            "scheduled_heights": {
                "first_eligible_election": spec["bootstrap_height"],
                "bootstrap_checkpoint": spec["bootstrap_height"] + 2,
                "successor_election": spec["snapshot_height"],
                "terminal_pow": spec["pow_blocks"],
                "first_pos": spec["pow_blocks"] + 1,
            },
            "actual_heights": {
                "election": elected,
                "bootstrap_checkpoint": elected + 2,
                "successor_election": elected
                + spec["snapshot_height"]
                - spec["bootstrap_height"],
                "terminal_pow": terminal,
                "first_pos": pos,
            },
            "elected": candidates[0]["elected"],
            "last_pow": brief(history[0]),
            "first_pos": brief(history[1]),
            "session_boundary": brief(history[-2]),
            "next_session": brief(history[-1]),
            "certified_staking_blocks": [
                {"height": b["height"], "hash": b["hash"], "signers": b["signers"]}
                for b in history[1:]
            ],
            "first_pos_subsidy_grains": history[1]["posIssued"]
            - history[0]["posIssued"],
            "agreeing_nodes": 4,
            "node_proposal_interval_ms": 3000,
            "observer_poll_ms": 50,
            "observed_pos_intervals_seconds": seconds,
            "mean_seconds": statistics.mean(seconds),
            "median_seconds": statistics.median(seconds),
            "max_seconds": max(seconds),
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    export = commands.add_parser("capture")
    export.add_argument("--observer", required=True)
    export.add_argument("--prefix", required=True, type=Path)
    export.add_argument("--height", type=int, default=198)
    export.add_argument("--timeout", type=int, default=1200)
    resume = commands.add_parser("run")
    resume.add_argument("--prefix", type=Path, required=True)
    resume.add_argument("--mining-report", type=Path, required=True)
    resume.add_argument("--report", type=Path, required=True)
    resume.add_argument("--image", default="silt-operator:v8-local")
    args = parser.parse_args()
    if args.command == "capture":
        capture(args)
        return
    if args.report.exists():
        parser.error("choose a new report path")
    with tempfile.TemporaryDirectory(prefix="silt-v9-handoff-") as tmp:
        result = run(args, Path(tmp))
    with args.report.open("x") as out:
        json.dump(result, out, indent=2)
        out.write("\n")
    print(
        "Verified v9 single staking payout and session through",
        result["next_session"]["height"],
    )


if __name__ == "__main__":
    main()
