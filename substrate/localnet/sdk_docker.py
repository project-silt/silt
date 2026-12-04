"""Run the SDK testnet partition, recovery and economic acceptance on one Docker Engine."""

import argparse
import hashlib
import ipaddress
import json
import secrets
import subprocess
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path

from docker_handoff import PROBE, docker, parallel
from handoff import require
from sdk_checkpoints import verify_paths, verify_workload_checkpoint

ROOT = Path(__file__).resolve().parents[2]
RPC = "http://127.0.0.1:9944"
DATA = "/silt"
RAW = DATA + "/raw.json"
SEED = DATA + "/operator.key"
PID = DATA + "/node.pid"
CLIENTS = "/opt/silt/substrate/clients"
WORKLOAD = "/opt/silt/substrate/localnet/sdk_subnet_workload.py"
REWARD = 250_000_000
RPC_SCRIPT = """import json,sys
sys.path.insert(0,sys.argv[1])
from sdk_wallet import rpc
print(json.dumps(rpc(sys.argv[2],sys.argv[3],json.load(sys.stdin))))"""
QUERY = """import json,sys
sys.path.insert(0,sys.argv[1])
from sdk_wallet import Chain
c=Chain("silt-wallet",sys.argv[2],sys.argv[3])
print(json.dumps(c.query(json.load(sys.stdin),sys.argv[4])))"""
LAUNCH = """import os,sys
log=open('/silt/node.log','ab',buffering=0)
os.dup2(log.fileno(),1); os.dup2(log.fileno(),2)
with open('/silt/node.pid','w') as f: f.write(str(os.getpid()))
os.execvp(sys.argv[1],sys.argv[1:])"""
STOP = """import os,signal,sys,time
from pathlib import Path
p=Path('/silt/node.pid')
if p.is_file():
    pid=int(p.read_text()); command=Path('/proc')/str(pid)/'cmdline'
    if command.is_file() and command.read_bytes().split(b'\\0')[0].endswith(b'silt-sdk-node'):
        os.kill(pid,signal.SIGINT)
        for _ in range(450):
            if not command.is_file() or not command.read_bytes(): break
            time.sleep(.1)
        else: raise RuntimeError('node did not stop cleanly')
    p.unlink()
"""


def wait(label, check, timeout=150):
    end = time.monotonic() + timeout
    last = None
    while time.monotonic() < end:
        try:
            result = check()
            if result:
                return result
        except (RuntimeError, ValueError, KeyError) as err:
            last = str(err)
        time.sleep(0.35)
    raise TimeoutError(f"{label}: {last or 'condition did not become true'}")


def common_hash(nodes, height):
    hashes = parallel(nodes, lambda n: n.rpc("chain_getBlockHash", height))
    return hashes[0] if hashes[0] and all(h == hashes[0] for h in hashes) else None


def rehearse_market_depth(trader, observer):
    folder = "/silt/market-depth"
    files = [ROOT / "tools/market-ui" / name for name in ("sdk_market.py", "rehearse_depth.py")]
    for node in (trader, observer):
        node.inside("mkdir", "-p", folder)
        for source in files:
            docker("cp", source, f"{node.name}:{folder}/{source.name}")
    command = ("env", f"PYTHONPATH={CLIENTS}", "python3", f"{folder}/rehearse_depth.py",
               "--genesis", trader.genesis, "--rpc", RPC)
    depth = json.loads(trader.inside(*command, "--owner-key", SEED, "--keys-dir", DATA + "/holders",
                                     timeout=900))
    crossing = depth["evidence"]["buyThenFinalized"]
    wait("observer finalized the market crossing", lambda: observer.final() >= crossing["height"], 300)
    verified = json.loads(observer.inside(*command, "--verify-stdin", stdin=json.dumps(depth), timeout=180))
    require(verified["fundedHash"] == depth["finalizedHash"] and verified["crossingHash"] == crossing["block"],
            "depth observer returned different checkpoints")
    depth["evidence"]["observer"] = {"peerId": observer.id, **verified}
    depth["evidence"]["sourceSha256"] = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in files}
    return depth


def rehearse_market_capacity(all_nodes, cold, count):
    source = ROOT / "substrate/localnet/sdk_market_capacity.py"
    target = DATA + "/sdk_market_capacity.py"
    for peer in (all_nodes[0], cold):
        docker("cp", source, f"{peer.name}:{target}")
    command = ("env", f"PYTHONPATH={CLIENTS}", "python3", target, "--genesis", all_nodes[0].genesis, "--rpc", RPC)
    depth = json.loads(all_nodes[0].inside(*command, "--maker-key", SEED, "--count", str(count), timeout=1500))
    wait("observer finalized expanded book", lambda: cold.final() >= depth["height"], 300)
    depth["observer"] = json.loads(cold.inside(*command, "--verify", stdin=json.dumps(depth)))
    require(common_hash(all_nodes, depth["height"]) == depth["block"], "expanded market checkpoint differs")
    depth["wallet"] = json.loads(subprocess.check_output(
        ["node", ROOT / "substrate/localnet/sdk_wallet_book.mjs"], input=json.dumps(depth), text=True))
    del depth["observer"]["walletResponses"]
    return depth


def tcp_retry_settings(cap_ms):
    if cap_ms is None:
        return {}
    if cap_ms not in (1000, 4000):
        raise ValueError("Choose a tested TCP retry cap of 1000 or 4000 milliseconds.")
    return {"net.ipv4.tcp_rto_max_ms": str(cap_ms), "net.ipv4.tcp_retries2": "255"}


def tcp_retry_flags(cap_ms):
    flags = []
    for key, value in tcp_retry_settings(cap_ms).items():
        flags.extend(["--sysctl", f"{key}={value}"])
    return flags


class Node:
    log_filter = None
    blocks_pruning = "archive"
    state_pruning = "archive"

    def __init__(self, index, run, image, stack, networks, subnets, raw, label, *, observer_port=None, validator=None, tcp_retry_cap_ms=None):
        self.validator = index < 4 if validator is None else validator
        require(observer_port is None or not self.validator, "only an observer may publish RPC")
        self.observer_port = observer_port
        self.endpoint = f"http://127.0.0.1:{observer_port or 9944}"
        self.index = index
        self.side = 0 if index < 2 else 1
        self.name = f"{run}-{index}"
        self.networks = networks
        self.local = str(subnets[self.side].network_address + (10 + index))
        self.transit = str(subnets[2].network_address + (10 + index))
        self.genesis = self.anchor = self.address = self.id = None
        volume = self.name + "-data"
        docker("volume", "create", "--label", label, volume)
        stack.callback(docker, "volume", "rm", volume)
        docker(
            "run",
            "-d",
            "--name",
            self.name,
            "--label",
            label,
            "--network",
            networks[self.side],
            *tcp_retry_flags(tcp_retry_cap_ms),
            "--ip",
            self.local,
            *(["-p", f"127.0.0.1:{observer_port}:{observer_port}"] if observer_port else []),
            "--mount",
            f"type=volume,source={volume},target={DATA}",
            image,
            "sleep",
            "infinity",
        )
        stack.callback(docker, "rm", "-f", self.name)
        self.connect()
        docker("cp", raw, self.name + ":" + RAW)
        if self.validator:
            ident = self.create_wallet()
            self.account = ident["account"]
            self.address = ident["address"]
        self.peers = []

    def create_wallet(self):
        return json.loads(self.inside("silt-wallet", "keygen", SEED))

    def disposable_wallet_args(self, binary="siltcli"):
        # Older immutable image fixtures predate encrypted wallet creation.
        help_text = self.inside(binary, "wallet", "create", "--help")
        return ["--unencrypted"] if "--unencrypted" in help_text else []

    def inside(self, *args, stdin=None, timeout=60):
        return docker(
            "exec",
            *(["-i"] if stdin is not None else []),
            self.name,
            *args,
            input_text=stdin,
            timeout=timeout,
        )

    def connect(self):
        docker("network", "connect", "--ip", self.transit, self.networks[2], self.name)

    def disconnect(self):
        docker("network", "disconnect", self.networks[2], self.name)

    def rpc(self, method, *params):
        return json.loads(
            self.inside(
                "python3",
                "-c",
                RPC_SCRIPT,
                CLIENTS,
                self.endpoint,
                method,
                stdin=json.dumps(params),
            )
        )

    def query(self, what, block):
        return json.loads(
            self.inside(
                "python3",
                "-c",
                QUERY,
                CLIENTS,
                self.endpoint,
                self.genesis,
                block,
                stdin=json.dumps(what),
            )
        )

    def addr(self, peer):
        return peer.local if self.side == peer.side else peer.transit

    def network_options(self):
        args = [
            "--database",
            "paritydb",
            "--state-pruning",
            self.state_pruning,
            "--blocks-pruning",
            self.blocks_pruning,
            "--name",
            self.name,
            "--listen-addr",
            "/ip4/0.0.0.0/tcp/30333",
            "--rpc-port",
            str(self.observer_port or 9944),
            *(["--rpc-external", "--rpc-methods", "safe", "--rpc-cors", self.endpoint]
              if self.observer_port else []),
            "--no-telemetry",
            "--no-mdns",
            "--allow-private-ip",
            "--sync",
            "full",
        ]
        if self.log_filter:
            args.extend(["--log", self.log_filter])
        for p in self.peers:
            args.extend(
                ["--reserved-nodes", f"/ip4/{self.addr(p)}/tcp/30333/p2p/{p.id}"]
            )
        return args

    def command(self, mining_until):
        args = ["silt-sdk-node", "--chain", RAW, "--base-path", DATA + "/chain", *self.network_options()]
        if self.anchor:
            args += ["--election-anchor", self.anchor]
        if self.validator:
            args += ["--validator-key", SEED]
        if mining_until is not None:
            args += ["--mine-to", self.address, "--mine-until", str(mining_until)]
        return args

    def start(self, mining_until=None):
        docker("exec", "-d", self.name, "python3", "-c", LAUNCH, *self.command(mining_until))
        try:
            found = wait(
                f"SDK RPC on {self.name}", lambda: self.rpc("system_localPeerId"), 140
            )
        except TimeoutError as err:
            raise RuntimeError(
                self.inside("tail", "-n", "18", DATA + "/node.log")
            ) from err
        require(self.id is None or self.id == found, "node identity changed at restart")
        self.id = found
        return self

    def restart(self, mining_until=None):
        self.inside("python3", "-c", STOP)
        return self.start(mining_until)

    def best(self):
        return int(self.rpc("chain_getHeader")["number"], 16)

    def final(self):
        h = self.rpc("chain_getFinalizedHead")
        return int(self.rpc("chain_getHeader", h)["number"], 16)

    def tips(self):
        # Fix the finalized reference first: finality may advance while RPC calls run.
        final = self.rpc("chain_getFinalizedHead")
        best = self.rpc("chain_getBlockHash")
        height = int(self.rpc("chain_getHeader", final)["number"], 16)
        return {
            "node": self.index,
            "best": best,
            "best_height": int(self.rpc("chain_getHeader", best)["number"], 16),
            "final": final,
            "final_height": height,
            "canonical_at_final": self.rpc("chain_getBlockHash", height),
        }

    def checkpoint_view(self):
        script = Path(__file__).with_name("sdk_checkpoints.py").read_text()
        try:
            view = json.loads(
                self.inside("python3", "-c", script, CLIENTS, self.endpoint, timeout=90)
            )
            return {"node": self.index, **view}
        except (RuntimeError, ValueError) as err:
            return {"node": self.index, "error": str(err)[:500]}

    def sign(self, action, nonce):
        request = {"genesis": self.genesis, "action": action, "nonce": nonce}
        return json.loads(
            self.inside("silt-wallet", "sign", SEED, stdin=json.dumps(request))
        )

    def matrix(self, participants):
        return json.loads(
            self.inside("python3", "-c", PROBE, *[self.addr(p) for p in participants])
        )

    def custody(self, h):
        return json.loads(
            self.inside(
                "python3",
                CLIENTS + "/sdk_custody.py",
                "--rpc",
                self.endpoint,
                "--height",
                str(h),
                "--decoder",
                "silt-custody",
                timeout=180,
            )
        )


def boot_network(stack, run, label, *, publish_observer=False):
    names = []
    nets = []
    for suffix in ("left", "right", "shared"):
        name = run + "-" + suffix
        internal = [] if publish_observer and suffix == "right" else ["--internal"]
        docker("network", "create", *internal, "--label", label, name)
        stack.callback(docker, "network", "rm", name)
        cfg = json.loads(docker("network", "inspect", name))[0]["IPAM"]["Config"]
        net = next(
            ipaddress.ip_network(c["Subnet"]) for c in cfg if "." in c.get("Subnet", "")
        )
        require(net.num_addresses >= 32, "Docker test bridge needs 32 IPv4 addresses")
        names.append(name)
        nets.append(net)
    return names, nets


def submit_bonds(nodes, amount, before_election=None, *, election_height=20):
    signed = parallel(nodes, lambda n: n.sign({"Bond": {"amount": amount}}, 0))
    for ack in signed:
        actual = nodes[1].rpc("author_submitExtrinsic", ack["extrinsic"])
        require(actual == ack["extrinsic_hash"], "SDK returned wrong extrinsic hash")
    # The miner is restarted to raise its local ceiling. Its peers retain each
    # signed bond; reaching a common election requires all four in canonical blocks.
    nodes[0].restart(22 if before_election else election_height)
    for ack in signed:
        try:
            nodes[0].rpc("author_submitExtrinsic", ack["extrinsic"])
        except RuntimeError as err:
            if not any(
                word in str(err).lower()
                for word in ("already", "stale", "outdated", "duplicate")
            ):
                raise
    if before_election:
        wait("shared pre-election mining block 22", lambda: common_hash(nodes, 22), 240)
        before_election()
        nodes[0].restart(election_height)
    wait("all nodes mined the first election height", lambda: common_hash(nodes, election_height), 240)
    manifests = parallel(nodes, lambda n: n.rpc("silt_electionManifest"))
    m = manifests[0]
    require(
        m
        and all(x == m for x in manifests)
        and m["height"] == election_height
        and m["genesis"] == nodes[0].genesis,
        "operators obtained different or delayed first elections",
    )
    require(
        {bytes(k).hex(): v for k, v in m["committee"]}
        == {n.account: amount for n in nodes},
        "election lost a bonded operator",
    )
    return m


def run(args, tmp, report):
    info = json.loads(docker("image", "inspect", args.image))[0]
    require(info["Os"] == "linux", "the candidate must be a Linux image")
    image = info["Id"]
    report.update(
        scope="Local Docker Engine; independent processes with locally operated test keys",
        image=image,
    )
    run_id = "silt-sdk-" + secrets.token_hex(5)
    label = "org.silt.localnet.run=" + run_id
    raw = tmp / "raw.json"
    parameter_file = args.parameters
    genesis_wasm = "/usr/local/share/silt/runtime.wasm"
    if getattr(args, "quorum_upgrade_only", False):
        import sdk_quorum_upgrade as quorum_upgrade
        parameter_file, upgrade_hashes = quorum_upgrade.prepare(image, parameter_file, tmp)
        genesis_wasm = quorum_upgrade.SOURCE
    parameters = json.loads(parameter_file.read_bytes())
    require(
        all(
            parameters.get(k) == v
            for k, v in {
                "pow_blocks": 32,
                "snapshot_height": 24,
                "bootstrap_height": 20,
                "seats": 4,
                "min_signers": 3,
                "min_self_bond": 150_000_000,
                "min_signing_stake": 450_000_000,
                "maturity": 1,
            }.items()
        ),
        "this partition schedule requires the candidate's short testnet parameters",
    )
    spec = docker(
        "run",
        "--rm",
        "--network",
        "none",
        "--mount",
        f"type=bind,source={parameter_file.resolve()},target=/parameters.json,readonly",
        image,
        "silt-sdk-node",
        "build-spec",
        "--parameters",
        "/parameters.json",
        "--runtime-wasm",
        genesis_wasm,
        timeout=150,
    )
    raw.write_text(spec + "\n")
    report["parameters_sha256"] = hashlib.sha256(
        parameter_file.read_bytes()
    ).hexdigest()
    report["raw_spec_sha256"] = hashlib.sha256(raw.read_bytes()).hexdigest()
    report["image_binaries"] = docker(
        "run",
        "--rm",
        "--network",
        "none",
        image,
        "sha256sum",
        "/usr/local/bin/silt-sdk-node",
        "/usr/local/bin/silt-wallet",
        "/usr/local/bin/silt-custody",
        "/usr/local/share/silt/runtime.wasm",
    ).splitlines()
    with ExitStack() as stack:
        names, nets = boot_network(stack, run_id, label)
        nodes = [
            Node(i, run_id, image, stack, names, nets, raw, label) for i in range(4)
        ]

        def preserve_logs(peers):
            # Keep per-node heads even if the run fails partway through a fork.
            tips = []
            for node in peers:
                try:
                    tips.append(node.tips())
                except RuntimeError as err:
                    tips.append({"node": node.index, "unavailable": str(err)[:250]})
            report.setdefault("exit_heads", []).extend(tips)
            if "handoff" not in report:
                report.setdefault("exit_checkpoint_views", []).extend(
                    parallel(peers, lambda n: n.checkpoint_view())
                )
            if args.logs:
                for n in peers:
                    try:
                        docker(
                            "cp",
                            n.name + ":" + DATA + "/node.log",
                            args.logs / (n.name + ".log"),
                        )
                    except RuntimeError:
                        pass  # The process may have failed before creating its log.

        stack.callback(preserve_logs, nodes)
        parallel(nodes, lambda n: n.start())
        h0 = common_hash(nodes, 0)
        require(h0, "genesis differs")
        report.update(
            genesis=h0,
            accounts=[n.account for n in nodes],
            public_peer_ids=[n.id for n in nodes],
        )
        for n in nodes:
            n.genesis = h0
            n.peers = [p for p in nodes if p is not n]
        parallel(nodes, lambda n: n.restart())
        wait(
            "four connected peer sets",
            lambda: all(n.rpc("system_health")["peers"] >= 3 for n in nodes),
        )
        for i, node in enumerate(nodes):
            cap = 3 * (i + 1)
            node.restart(cap)
            wait(
                f"all peers imported the mining reward through {cap}",
                lambda: common_hash(nodes, cap),
                240,
            )
        print("Each operator mined three canonical blocks.", flush=True)
        m = submit_bonds(nodes, parameters["min_self_bond"])
        report["election"] = m
        for n in nodes:
            n.anchor = f"{m['height']}:{m['hash']}"
        parallel(nodes, lambda n: n.restart(23 if n.index == 0 else None))
        wait(
            "shared block 23 and overlapping finality at 22",
            lambda: common_hash(nodes, 23) and all(n.final() == 22 for n in nodes),
            240,
        )
        report["shared_23"] = common_hash(nodes, 23)
        report["custody_at_22"] = nodes[0].custody(22)
        for n in nodes[2:]:
            n.disconnect()
        routes = parallel(nodes, lambda n: n.matrix(nodes))
        require(
            routes == [[p.side == n.side for p in nodes] for n in nodes],
            "isolation route probe failed",
        )
        # Both pairs mine from the same block 23. Both first-vote journals remain on disk.
        parallel([nodes[0], nodes[2]], lambda n: n.restart(32))
        branches = []
        for pair in (nodes[:2], nodes[2:]):
            wait(
                "isolated pair reached its terminal mining block",
                lambda: common_hash(pair, 32),
                350,
            )
            branch = {str(h): common_hash(pair, h) for h in (24, 32)}
            branch["supply"] = pair[0].query("Supply", branch["32"])
            require(
                branch["supply"]["pow"] == 32 * REWARD
                and branch["supply"]["pos"] == 0
                and all(n.final() == 22 for n in pair),
                "isolated pair finalized or minted staking rewards",
            )
            branches.append(branch)
        require(
            all(branches[0][str(h)] != branches[1][str(h)] for h in (24, 32)),
            "split did not yield two distinct histories",
        )
        report["partition"] = {
            "port_reachability": routes,
            "groups": branches,
            "finalized_height_while_isolated": 22,
        }
        report["partition"]["mining_during_reconnect"] = args.live_reconnect_mining
        if not args.live_reconnect_mining:
            # A local height ceiling resumes mining after a reorg to a shorter branch.
            # Restart only the two miners without --mine-to, retaining their signer journals.
            parallel([nodes[0], nodes[2]], lambda n: n.restart())
            for pair, branch in zip((nodes[:2], nodes[2:]), branches):
                require(
                    common_hash(pair, 32) == branch["32"]
                    and all(n.final() == 22 for n in pair),
                    "isolated terminal changed before quiesced reconnect",
                )
        offline = nodes[-1]
        offline.inside("python3", "-c", STOP)
        docker("stop", offline.name)
        require(
            docker("inspect", "--format", "{{.State.Running}}", offline.name)
            == "false",
            "fourth validator is still online",
        )
        nodes[2].connect()
        wait(
            "three validators restored first staking finality",
            lambda: all(n.final() >= 33 for n in nodes[:3]),
            400,
        )
        docker("start", offline.name)
        offline.connect()
        offline.start()
        wait(
            "fourth validator rejoined and verified first session",
            lambda: all(n.final() >= 49 for n in nodes),
            300,
        )
        cold = Node(4, run_id, image, stack, names, nets, raw, label)
        stack.callback(preserve_logs, [cold])
        cold.genesis = h0
        cold.anchor = nodes[0].anchor
        cold.peers = nodes[:]
        cold.start()
        all_nodes = nodes + [cold]
        wait(
            "cold observer and validators finalized the same session",
            lambda: cold.final() >= 49 and common_hash(all_nodes, 49),
            400,
        )
        views = parallel(all_nodes, lambda n: n.checkpoint_view())
        report["checkpoint_views"] = views
        selection = verify_paths(
            views, report["shared_23"], branches, args.live_reconnect_mining, h0
        )
        h32, h33 = selection["terminal"], selection["first_pos"]
        supply32 = cold.query("Supply", h32)
        supply33 = cold.query("Supply", h33)
        require(
            supply32["pow"] == supply33["pow"] == 32 * REWARD
            and supply32["pos"] == 0
            and supply33["pos"] == REWARD,
            "handoff did not pay exactly one staking subsidy",
        )
        report["handoff"] = {
            **selection,
            "supply32": supply32,
            "supply33": supply33,
            "fourth_validator": offline.account,
            "cold_observer": cold.id,
            "hash49": common_hash(all_nodes, 49),
        }
        report["custody_at_33"] = cold.custody(33)
        body = cold.rpc("chain_getBlock", h33)["block"]["extrinsics"]
        opaque_hex = bool(body) and all(
            isinstance(x, str)
            and x.startswith("0x")
            and len(x) > 2
            and bytes.fromhex(x[2:]).hex() == x[2:].lower()
            for x in body
        )
        report["block_rpc"] = {
            "height": 33,
            "extrinsics": len(body),
            "opaque_hex": opaque_hex,
        }
        if not args.workload_from_checkout:
            require(
                opaque_hex, "packaged SDK block RPC did not return standard SCALE hex"
            )
        print(
            "Partition recovered, fourth validator restarted and cold observer independently verified block 33.",
            flush=True,
        )
        if getattr(args, "quorum_upgrade_only", False):
            case = quorum_upgrade.run_case(nodes, cold, upgrade_hashes, docker, STOP, wait)
            report["quorum_upgrade"] = case
            report["final"] = case["postTransferFinalized"]
            return report
        if getattr(args, "paged_market_only", False):
            for peer in (nodes[0], cold):
                for script in ("sdk_paged_market.py", "sdk_market_capacity.py", "wallet_paged_capture.py"):
                    docker("cp", ROOT / "substrate/localnet" / script, f"{peer.name}:{DATA}/{script}")
            command = ("env", f"PYTHONPATH={CLIENTS}", "python3", DATA + "/sdk_paged_market.py",
                       "--genesis", nodes[0].genesis, "--rpc", RPC)
            case = json.loads(nodes[0].inside(*command, "--maker-key", SEED, timeout=1800))
            last = case["cancel"]
            wait("paged market checkpoint", lambda: all(n.final() >= last["height"] for n in all_nodes), 300)
            require(common_hash(all_nodes, last["height"]) == last["block"], "paged market forks differ")
            observation = json.loads(cold.inside(*command, stdin=json.dumps(case)))
            case["observer"] = observation["verified"]
            case["wallet"] = json.loads(subprocess.check_output(
                ["node", ROOT / "substrate/localnet/sdk_wallet_paged_book.mjs"],
                input=json.dumps(observation["wallet"]), text=True))
            require(case["observer"] == case["verified"], "independent market views disagree")
            case["custody"] = cold.custody(last["height"])
            report["paged_market"] = case
            report["final"] = {"height": last["height"], "hash": last["block"], "nodes": len(all_nodes),
                               "stateRoot": cold.rpc("chain_getHeader", last["block"])["stateRoot"]}
            return report
        if getattr(args, "market_saturation_only", False):
            report["market_capacity"] = rehearse_market_capacity(all_nodes, cold, 1024)
            end = report["market_capacity"]["reusedSlot"]
            wait("all peers finalized replacement", lambda: all(n.final() >= end["height"] for n in all_nodes), 300)
            require(common_hash(all_nodes, end["height"]) == end["block"], "replacement hashes differ")
            report["final"] = {"height": end["height"], "hash": end["block"], "nodes": len(all_nodes),
                               "stateRoot": cold.rpc("chain_getHeader", end["block"])["stateRoot"]}
            return report
        if args.workload_from_checkout:
            files = [
                ROOT / "substrate/clients" / name
                for name in (
                    "sdk_wallet.py",
                    "sdk_round.py",
                    "sdk_arithmetic_worker.py",
                )
            ]
            files.append(ROOT / "substrate/localnet/sdk_subnet_workload.py")
            report["diagnostic_workload_sources"] = {}
            for file in files:
                rel = file.relative_to(ROOT).as_posix()
                report["diagnostic_workload_sources"][rel] = hashlib.sha256(
                    file.read_bytes()
                ).hexdigest()
                docker("cp", file, nodes[0].name + ":/opt/silt/" + rel)
        try:
            workload = nodes[0].inside(
                "python3",
                WORKLOAD,
                "--genesis",
                h0,
                "--rpc",
                RPC,
                "--owner-key",
                SEED,
                "--keys-dir",
                DATA + "/holders",
                "--output",
                DATA + "/workload.json",
                timeout=2400,
            )
        except RuntimeError:
            partial = nodes[0].inside(
                "python3",
                "-c",
                "from pathlib import Path; p=Path('/silt/workload.incomplete.json'); print(p.read_text() if p.is_file() else 'null')",
            )
            report["incomplete_workload"] = json.loads(partial)
            raise
        report["workload"] = json.loads(nodes[0].inside("cat", DATA + "/workload.json"))
        print(workload, flush=True)
        final_height = report["workload"]["finalized"][0]
        wait(
            "all peers confirmed final workload height",
            lambda: all(n.final() >= final_height for n in all_nodes),
            300,
        )
        final_hash = common_hash(all_nodes, final_height)
        require(final_hash, "finalized paths differ after workload")
        headers = parallel(all_nodes, lambda n: n.rpc("chain_getHeader", final_hash))
        require(all(h == headers[0] for h in headers), "finalized state roots differ")
        report["custody_after_workload"] = cold.custody(final_height)
        tips = parallel(all_nodes, lambda n: n.tips())
        require(
            all(
                t["best_height"] >= t["final_height"]
                and t["final"] == t["canonical_at_final"]
                for t in tips
            ),
            "a node advertises a best chain outside its own finalized history",
        )
        report["agreement_heads"] = tips
        report["final"] = {
            "height": final_height,
            "hash": final_hash,
            "stateRoot": headers[0]["stateRoot"],
            "nodes": len(all_nodes),
        }
        verify_workload_checkpoint(report)
        if getattr(args, "market_depth_output", None):
            report["market_depth"] = rehearse_market_depth(nodes[0], cold)
        if getattr(args, "market_capacity", False):
            report["market_capacity"] = rehearse_market_capacity(all_nodes, cold, 257)
        return report


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--image", required=True)
    p.add_argument(
        "--live-reconnect-mining",
        action="store_true",
        help="leave both height-capped miners active on reconnect and verify any additional mined terminal",
    )
    p.add_argument(
        "--workload-from-checkout",
        action="store_true",
        help="diagnostic only: use and hash the current holder Python sources, preserving packaged node and Wasm",
    )
    p.add_argument(
        "--parameters",
        type=Path,
        default=ROOT / "packages/silt-testnet/sdk-testnet-spec.json",
    )
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--market-depth-output", type=Path,
                   help="after the standard workload, fund two order books and save a peer-verified GUI snapshot")
    p.add_argument("--quorum-upgrade-only", action="store_true",
                   help="upgrade v23 to v24 with one elected validator offline, then verify its recovery")
    p.add_argument("--paged-market-only", action="store_true",
                   help="after the handoff, verify priority and custody beyond 1,024 resting bids on v22")
    p.add_argument("--market-saturation-only", action="store_true",
                   help="after the handoff test a full 1,024-bid pair, its refusal and slot reuse")
    p.add_argument("--market-capacity", action="store_true",
                   help="register a fresh pair, finalize 257 signed resting bids, then verify the book on the observer")
    p.add_argument(
        "--logs", type=Path, help="new directory for per-node public console logs"
    )
    args = p.parse_args()
    require(not args.output.exists(), "choose a fresh evidence file")
    if args.market_depth_output:
        depth = args.market_depth_output
        require(depth.parent.is_dir() and not depth.exists() and not depth.is_symlink() and
                depth.resolve() not in (args.output.resolve(), args.output.with_suffix(".incomplete.json").resolve()),
                "choose a fresh separate market-depth file in an existing directory")
    if args.logs:
        args.logs.mkdir()
    with tempfile.TemporaryDirectory(prefix="silt-sdk-acceptance-") as tmp:
        report = {}
        try:
            run(args, Path(tmp), report)
        except Exception:
            # A partial report keeps its explicit status and cannot be confused with passing evidence.
            with args.output.with_suffix(".incomplete.json").open("x") as f:
                json.dump(report | {"complete": False}, f, indent=2)
            raise
    with args.output.open("x") as f:
        json.dump(report | {"complete": True}, f, indent=2)
        f.write("\n")
    if args.market_depth_output:
        with args.market_depth_output.open("x") as f:
            json.dump(report["market_depth"], f, indent=2)
            f.write("\n")
    print(json.dumps(report["final"]))


if __name__ == "__main__":
    main()
