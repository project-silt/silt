"""Run a 2–2 mining partition, one-validator outage, and cold recovery on a private Docker network."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import ipaddress
import json
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
import time

from checkpoint_partition import balances, brief
from handoff import SUBSIDY, native_holdings, require, wait_for

HOME = "/silt/state"
KIT = "/opt/silt"
BOND = 150_000_000
GENESIS = "abb17a260c444270593766cce063abd84e5dcf7f7f61311f5a5b97101ac681fd"
RELEASE = "797d4a6a458013a88967d3d9e4491bb58a455352ada39a67be48eff474e28b15"
OP = ["python3", KIT + "/silt_operator.py", "--home", HOME]
LOOPBACK = """import json, sys, urllib.request
urls = sys.argv[1:]
print(json.dumps([json.load(urllib.request.urlopen('http://127.0.0.1:9944'+url,timeout=10)) for url in urls]))"""
PROBE = """import json, socket, sys
results = []
for address in sys.argv[1:]:
    try:
        with socket.create_connection((address,30333),timeout=.5):
            results.append(True)
    except OSError:
        results.append(False)
print(json.dumps(results))"""


def docker(*args, input_text=None, timeout=50):
    run = subprocess.run(
        ["docker", *map(str, args)], input=input_text, capture_output=True, text=True, timeout=timeout
    )
    if run.returncode:
        raise RuntimeError(f"docker {args[0]}: {run.stderr.strip() or run.stdout.strip()}")
    return run.stdout.strip()


def parallel(items, function):
    with ThreadPoolExecutor(max_workers=len(items)) as pool:
        return list(pool.map(function, items))


def network(stack, name, subnet, label):
    docker("network", "create", "--internal", "--subnet", subnet, "--label", label, name)
    stack.callback(docker, "network", "rm", name)


class Participant:
    def __init__(self, index, prefix, side, transit, sideload, shared_net, image):
        self.index = index
        self.name = f"{prefix}-{index}"
        self.volume = self.name + "-home"
        self.side = side
        self.transit = transit
        self.side_ip = str(sideload[10 + index])
        self.ip = str(shared_net[10 + index])
        self.image = image
        self.account = None
        self.binary_hash = None

    def setup(self, stack, label, validators, manifest=None):
        docker("volume", "create", "--label", label, self.volume)
        stack.callback(docker, "volume", "rm", self.volume)
        mount = f"type=volume,source={self.volume},target=/silt"
        init = [*OP, "init", "--node", "/usr/local/bin/silt-node", "--peer-listen", "0.0.0.0:30333"]
        for other in validators:
            if other is not self:
                address = other.side_ip if self.side == other.side else other.ip
                init.extend(["--peer", address + ":30333"])
        if manifest:
            init.append("--observer")
        config = json.loads(
            docker(
                "run", "--rm", "--network", "none", "--mount", mount, "--cap-drop", "ALL", self.image, *init
            )
        )
        self.account = None if manifest else config["identity"]["account"]
        self.binary_hash = config["binary_sha256"]
        require(config["genesis"] == GENESIS, "unexpected packaged genesis")
        run = [*OP, "run", "--interval-ms", "750"]
        if manifest:
            docker(
                "run",
                "--rm",
                "--interactive",
                "--network",
                "none",
                "--mount",
                mount,
                "--cap-drop",
                "ALL",
                self.image,
                "python3",
                "-c",
                "import sys;from pathlib import Path;Path(sys.argv[1]).write_text(sys.stdin.read())",
                HOME + "/launch.json",
                input_text=json.dumps(manifest),
            )
            run.extend(["--manifest", HOME + "/launch.json"])
        docker(
            "create",
            "--name",
            self.name,
            "--label",
            label,
            "--network",
            self.side,
            "--ip",
            self.side_ip,
            "--mount",
            mount,
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            self.image,
            "sh",
            "-c",
            'if test -f /silt/state/next.key; then exec "$@" --signer-key /silt/state/next.key; fi; exec "$@"',
            "start-silt",
            *run,
        )
        stack.callback(docker, "rm", "-f", self.name)
        if self.side != self.transit:
            self.connect()
        docker("start", self.name)
        self.until_ready()

    def until_ready(self):
        def ready():
            if docker("inspect", "--format", "{{.State.Running}}", self.name) != "true":
                raise RuntimeError(f"{self.name} exited: {docker('logs', '--tail', '12', self.name)}")
            try:
                return self.rpc("/sync/tip")["genesis"] == GENESIS
            except RuntimeError:
                return False

        wait_for(f"starting {self.name}", ready, timeout=40)

    def connect(self):
        docker("network", "connect", "--ip", self.ip, self.transit, self.name)

    def disconnect(self):
        docker("network", "disconnect", self.transit, self.name)

    def cli(self, *args):
        return json.loads(docker("exec", self.name, *OP, *args))

    def read_many(self, paths):
        return json.loads(docker("exec", self.name, "python3", "-c", LOOPBACK, *paths))

    def rpc(self, path):
        return self.read_many([path])[0]

    def probes(self, others):
        addresses = [n.side_ip if self.side == n.side else n.ip for n in others]
        return json.loads(docker("exec", self.name, "python3", "-c", PROBE, *addresses))

    def public(self):
        return dict(name=self.name, home=HOME, rpc=9944, peer=30333, ip=self.ip, account=self.account)


def mine(miner, group, height):
    result = miner.cli("mine-once")
    require(result["height"] == height and result["phase"] == "pow", f"incorrect mining height {height}")
    wait_for(
        f"peers verifying mined block {height}",
        lambda: all(h == result["hash"] for h in parallel(group, lambda n: n.rpc("/sync/tip")["hash"])),
        timeout=60,
    )
    return result["hash"]


def wait_final(nodes, height, timeout=120):
    wait_for(
        f"finality at {height}",
        lambda: all(h >= height for h in parallel(nodes, lambda n: n.rpc("/sync/tip")["finalized"])),
        timeout,
    )


def compare_history(nodes, until):
    paths = [f"/block/{h}" for h in range(until + 1)]
    histories = parallel(nodes, lambda n: n.read_many(paths))
    history = histories[0]
    for height, block in enumerate(history):
        for other in histories[1:]:
            # A header can have different valid threshold certificates.
            require(
                all(other[height][k] == block[k] for k in ("hash", "stateRoot", "ledger", "committee")),
                f"peer state disagreement at height {height}",
            )
        require(
            block["height"] == height and (not height or block["parent"] == history[height - 1]["hash"]),
            f"broken history at {height}",
        )
        phase = "genesis" if height == 0 else "pow" if height <= 32 else "pos"
        require(
            block["kind"] == phase
            and block["powIssued"] == min(height, 32) * SUBSIDY
            and block["posIssued"] == max(0, height - 32) * SUBSIDY
            and block["existing"] == native_holdings(block["ledger"]) == height * SUBSIDY,
            f"issuance or custody disagreement at {height}",
        )
    return history


def verify_first_reward(nodes, history, offline):
    terminal, first = history[32:34]
    expected = balances(terminal["ledger"])
    for maturity, who, amount in terminal["ledger"]["immature"]:
        if maturity == 33:
            expected[bytes(who).hex()] += amount
    for node in nodes:
        expected[node.account] += SUBSIDY // len(nodes)
    require(expected == balances(first["ledger"]), "account credits at first staking height differ")
    require(
        set(first["signers"]) == {n.account for n in nodes if n is not offline},
        "first staking certificate does not match three available keys",
    )


def exercise_rotation(voters, observer, restored):
    rotating, sleeping = voters[:2]
    key, proof = HOME + "/next.key", HOME + "/rotation.json"
    node = "/usr/local/bin/silt-node"
    successor = docker("exec", rotating.name, node, "keygen", key)
    nonce = rotating.cli("status")["account_nonce"]
    public_proof = docker(
        "exec",
        rotating.name,
        node,
        "wallet",
        "rotation-proof",
        "--key",
        key,
        "--genesis",
        HOME + "/spec.json",
        "--stash",
        rotating.account,
        "--nonce",
        str(nonce),
    )
    docker(
        "exec",
        "--interactive",
        rotating.name,
        "python3",
        "-c",
        "import sys;from pathlib import Path;Path(sys.argv[1]).write_text(sys.stdin.read())",
        proof,
        input_text=public_proof,
    )
    transaction = rotating.cli("rotate", "--new-account", successor, "--proof", proof)
    wait_for(
        "rotated key reflected in elected committee",
        lambda: successor in {m["account"] for m in observer.rpc("/status")["committee"]},
        timeout=120,
    )
    # Replace the authoring key while keeping the funded stash and its original journal on disk.
    docker("restart", "--time", "3", rotating.name)
    rotating.until_ready()
    docker("stop", "--time", "3", sleeping.name)
    height = observer.rpc("/sync/tip")["finalized"] + 2
    wait_final([observer, rotating, restored], height)
    block = observer.rpc(f"/block/{height}")
    require(
        set(block["signers"]) == {successor, voters[2].account, restored.account}
        and rotating.cli("status")["self_bond"] == BOND,
        "incorrect restored or replacement signer and bond",
    )
    docker("start", sleeping.name)
    sleeping.until_ready()
    wait_final(voters + [observer], height)
    final = parallel(voters + [observer], lambda n: n.rpc(f"/block/{height}"))
    require(
        all((b["hash"], b["stateRoot"]) == (block["hash"], block["stateRoot"]) for b in final),
        "returning node disagreed on rotated block",
    )
    return dict(
        original_stash=rotating.account,
        authorized_successor=successor,
        nonce=nonce,
        submitted=transaction["submitted"],
        original_bond=BOND,
        offline_during_confirmation=sleeping.account,
        restored_signer=restored.account,
        certificate_signers=block["signers"],
        certified_block=brief(block),
    )


def shared_prefix(voters):
    for height in range(1, 24):
        if height == 14:
            parallel(voters, lambda n: n.cli("bond", "--grains", str(BOND)))
            wait_for(
                "all four bonds propagating before the election",
                lambda: all(c == 4 for c in parallel(voters, lambda n: n.rpc("/pool")["count"])),
            )
        block_hash = mine(voters[(height - 1) % 4], voters, height)
        if height == 20:
            proposals = parallel(voters, lambda n: n.cli("election", "--out", HOME + "/launch.json"))
            require(all(p == proposals[0] for p in proposals), "inconsistent mined election")
            election = proposals[0]
            manifest = election["manifest"]
            require(
                manifest == dict(genesis=GENESIS, election_height=height, election_hash=block_hash)
                and {p["account"]: p["stake"] for p in election["elected"]}
                == {v.account: BOND for v in voters},
                "wrong launch manifest or unequal validator backing",
            )
            parallel(voters, lambda n: n.cli("install", "--manifest", HOME + "/launch.json"))
    wait_final(voters, 22)
    return election, block_hash


def run(image, workload):
    info = json.loads(docker("image", "inspect", image))[0]
    require(
        info["Os"] == "linux" and info["Config"]["Labels"]["org.silt.archive.sha256"] == RELEASE,
        "use the Linux node built from the checksummed v8 operator release",
    )
    image_id = info["Id"]
    engine = json.loads(docker("version", "--format", "{{json .Server}}"))
    prefix = "silt-handoff-" + secrets.token_hex(5)
    label = "org.silt.localnet.run=" + prefix
    with ExitStack() as stack:
        # One transit network for normal traffic, one private network on each side.
        # Stable IPs let running peers resume without restarting or resolving DNS again.
        for attempt in range(16):
            site = secrets.randbelow(256)
            space = ipaddress.ip_network(f"10.{secrets.choice([132, 139, 186, 208, 229])}.{site}.0/24")
            shared, left, right = list(space.subnets(new_prefix=27))[:3]
            candidate = ExitStack()
            try:
                for name, subnet in [("all", shared), ("left", left), ("right", right)]:
                    network(candidate, prefix + "-" + name, str(subnet), label)
            except RuntimeError as error:
                candidate.close()
                if "overlap" in str(error).lower() and attempt < 15:
                    continue
                raise
            stack.enter_context(candidate)
            break
        transit = prefix + "-all"
        voters = [
            Participant(
                i,
                prefix,
                prefix + "-" + ("left" if i < 2 else "right"),
                transit,
                left if i < 2 else right,
                shared,
                image_id,
            )
            for i in range(4)
        ]
        for node in voters:
            node.setup(stack, label, voters)
        require(
            len({n.account for n in voters}) == 4 and len({n.binary_hash for n in voters}) == 1,
            "expected four unique signing keys on the same executable",
        )
        print("Four funded-election participants started on isolated volumes.", flush=True)
        election, block23 = shared_prefix(voters)
        islands = [voters[:2], voters[2:]]
        for node in islands[1]:
            node.disconnect()
        matrix = parallel(voters, lambda n: n.probes(voters))
        require(
            matrix == [[a.side == b.side for b in voters] for a in voters], "unexpected partition routes"
        )
        print("Both groups verified block 23. All cross-group connections are down.", flush=True)
        started = time.monotonic()

        def mine_side(group):
            samples = {}
            for height in range(24, 33):
                canonical = mine(group[(height - 24) % 2], group, height)
                if height in (24, 32):
                    samples[height] = canonical
            return samples

        forks = parallel(islands, mine_side)
        require(all(forks[0][h] != forks[1][h] for h in (24, 32)), "mining branches did not diverge")
        results = parallel(voters, lambda n: n.read_many(["/sync/tip", "/checkpoint", "/block/32"]))
        for node, (tip, checkpoint, terminal) in zip(voters, results):
            require(
                tip["finalized"] == 22
                and checkpoint["finalizedHeight"] == 22
                and terminal["kind"] == "pow"
                and terminal["posIssued"] == 0
                and terminal["hash"] == forks[node.index // 2][32],
                "minority finalized an isolated fork",
            )
        print("Both groups mined distinct blocks 24 and 32 with zero staking issuance.", flush=True)
        offline = voters[-1]
        journal = docker(
            "exec",
            offline.name,
            "python3",
            "-c",
            'from pathlib import Path;print(sum(p.is_file() for p in Path("/silt/state/data/votes").rglob("*")))',
        )
        require(int(journal) > 0, "offline signer has no vote journal")
        docker("stop", "--time", "8", offline.name)
        require(
            docker("inspect", "--format", "{{.State.Running}}", offline.name) == "false",
            "validator still running",
        )
        split_seconds = time.monotonic() - started
        healed = time.monotonic()
        voters[2].connect()
        wait_final(voters[:3], 35, timeout=160)
        require(
            all(x for row in parallel(voters[:3], lambda n: n.probes(voters[:3])) for x in row),
            "online quorum connectivity was not fully restored",
        )
        quorum_seconds = time.monotonic() - healed
        # The original container and named volume return with the same signed journal.
        offline.connect()
        restarted = time.monotonic()
        docker("start", offline.name)
        offline.until_ready()
        wait_final([offline], 35)
        recovery_seconds = time.monotonic() - restarted
        observer = Participant(4, prefix, transit, transit, shared, shared, image_id)
        cold = time.monotonic()
        observer.setup(stack, label, voters, manifest=election["manifest"])
        wait_final([observer], 35)
        observer_seconds = time.monotonic() - cold
        nodes = voters + [observer]
        wait_final(nodes, 49)
        history = compare_history(nodes, 49)
        require(
            history[23]["hash"] == block23
            and any(all(history[h]["hash"] == fork[h] for h in (24, 32)) for fork in forks),
            "finalized chain does not descend from a single observed branch",
        )
        verify_first_reward(voters, history, offline)
        require(
            docker(
                "exec",
                observer.name,
                "python3",
                "-c",
                'from pathlib import Path;print(Path("/silt/state/operator.key").exists())',
            )
            == "False",
            "cold observer has a private signing key",
        )
        receipt = dict(
            scope="One Docker engine, four validator containers and one cold observer, separate keys and persistent volumes.",
            source_archive_sha256=RELEASE,
            image=image,
            image_id=image_id,
            architecture=info["Architecture"],
            binary_sha256=voters[0].binary_hash,
            engine=engine["Version"],
            election=election,
            shared_block_23=block23,
            partition=dict(
                groups=[[n.account for n in g] for g in islands],
                port_reachability=matrix,
                branch_hashes=forks,
                observed_seconds=round(split_seconds, 3),
                finalized_height_on_each=[row[0]["finalized"] for row in results],
                staking_grains_on_each=[row[2]["posIssued"] for row in results],
            ),
            offline_validator=offline.account,
            persisted_vote_files=int(journal),
            reconnect_to_finalized_35_seconds=round(quorum_seconds, 3),
            restart_to_height_35_seconds=round(recovery_seconds, 3),
            cold_observer_to_height_35_seconds=round(observer_seconds, 3),
            canonical_blocks_checked=len(history),
            first_staking=brief(history[33]),
            parent=brief(history[32]),
            certificate_signers=history[33]["signers"],
            reward_per_elected_account=SUBSIDY // 4,
            shared_hash_at_49=history[49]["hash"],
            canonical_hashes=[h["hash"] for h in history],
        )
        print(
            "Five nodes agree through 49; block 33 paid exactly once. Checking the restored and rotated signing keys.",
            flush=True,
        )
        receipt["rotation"] = exercise_rotation(voters, observer, offline)
        checked_height = receipt["rotation"]["certified_block"]["height"]
        print(
            f"All five verified block {checked_height} with the restored and rotated signing keys.",
            flush=True,
        )
        if workload:
            topology = dict(
                image=image_id,
                spec=KIT + "/testnet-spec.json",
                validators=[n.public() for n in voters],
                observer=observer.public(),
                height=checked_height,
                genesis=GENESIS,
            )
            with tempfile.TemporaryDirectory(prefix="silt-docker-workload-") as tmp:
                folder = Path(tmp)
                inputs, outputs = folder / "topology.json", folder / "workload.json"
                inputs.write_text(json.dumps(topology))
                subprocess.run(
                    [sys.executable, str(workload), "--topology", str(inputs), "--report", str(outputs)],
                    check=True,
                )
                receipt["workload"] = json.loads(outputs.read_bytes())
        return receipt


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--image", default="silt-operator:v8-local")
    p.add_argument("--workload", type=Path, help="optional holder exercise on these live container peers")
    p.add_argument("--report", type=Path, required=True)
    args = p.parse_args()
    if args.report.exists():
        p.error("choose a fresh report path")
    result = run(args.image, args.workload.resolve(strict=True) if args.workload else None)
    with args.report.open("x") as out:
        json.dump(result, out, indent=2)
        out.write("\n")
