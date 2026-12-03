"""Time observed NPoS finality on a disposable Docker chain or across supplied RPC hosts."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import json
from math import ceil
from pathlib import Path
import secrets
import socket
import statistics
import subprocess
import sys
import tempfile
import time

from sdk_docker import Node, ROOT, boot_network, common_hash, docker, parallel, require, submit_bonds, wait

sys.path.insert(0, str(ROOT / "substrate" / "clients"))
from sdk_wallet import extrinsic_bytes, rpc
from silt_cli_status import Scale


def summary(values):
    ordered = sorted(values)
    return dict(mean=round(statistics.mean(values), 3), median=round(statistics.median(values), 3),
                p95=ordered[ceil(0.95 * len(ordered)) - 1], maximum=ordered[-1])


def head(endpoint):
    block = rpc(endpoint, "chain_getFinalizedHead", [])
    return int(rpc(endpoint, "chain_getHeader", [block])["number"], 16), block


def measure(endpoints, genesis, samples, poll):
    require(len(set(endpoints)) == len(endpoints), "duplicate observer URL")
    require(all(rpc(url, "chain_getBlockHash", [0]) == genesis for url in endpoints), "observer genesis mismatch")
    primary = endpoints[0]
    first, first_hash = head(primary)
    state = Scale(rpc(primary, "state_call", ["SiltApi_consensus_state", "0x", first_hash]))
    state.optional_height()
    state.optional_height()
    require(state.flag(), "start the measurement after the first NPoS block")
    seats = state.length(64)
    # Start the clock on an observed transition, never halfway through an interval.
    rows = []
    previous = first
    previous_time = None
    deadline = time.monotonic() + max(120, 15 * samples)
    while len(rows) < samples:
        previous_query = time.monotonic()
        height, block = head(primary)
        now = time.monotonic()
        require(now < deadline, "timed out collecting consecutive finalized block arrivals")
        if height != previous:
            require(height == previous + 1, "observer skipped a finalized height; rerun with a faster observer")
            if previous_time is not None:
                rows.append(dict(height=height, block=block, intervalSeconds=round(now-previous_time, 4),
                                 rpcReadSeconds=round(now-previous_query, 4)))
            previous, previous_time = height, now
        time.sleep(poll)
    # Fetch large proofs after timing to keep proof transfer out of the sampling interval.
    for row in rows:
        signed = rpc(primary, "chain_getBlock", [row["block"]])
        certs = [extrinsic_bytes(wire) for engine, wire in (signed.get("justifications") or [])
                 if extrinsic_bytes(engine) == b"SILT"]
        require(len(certs) == 1, "observer lacks the finalized SILT certificate")
        row["certificateBytes"] = len(certs[0])
    last = rows[-1]
    wait("all observers finalized measured heights", lambda: all(head(url)[0] >= last["height"] for url in endpoints))
    with ThreadPoolExecutor(max_workers=4) as pool:
        for url in endpoints:
            hashes = pool.map(lambda row: rpc(url, "chain_getBlockHash", [row["height"]]), rows)
            require(list(hashes) == [row["block"] for row in rows], "observer finalized a different history")
    return dict(genesis=genesis, seats=seats, observerCount=len(endpoints), pollSeconds=poll,
                intervals=len(rows), finalizedArrivalSeconds=summary([r["intervalSeconds"] for r in rows]),
                certificateBytes=summary([r["certificateBytes"] for r in rows]), blocks=rows)


def shape(node, image, delay):
    # This helper joins only this disposable node's network namespace. The validator itself
    # never receives NET_ADMIN. Target its Docker interfaces, leaving its loopback RPC alone.
    script = """
import json, subprocess, sys
links = [v['ifname'] for v in json.loads(subprocess.check_output(['ip','-j','link']))
         if v.get('link_type') == 'ether' and 'UP' in v['flags']]
assert len(links) == 2, links
for name in links:
    subprocess.run(['tc','qdisc','add','dev',name,'root','netem','delay',sys.argv[1]+'ms'],check=True)
    rows = json.loads(subprocess.check_output(['tc','-j','qdisc','show','dev',name]))
    assert any(v['kind'] == 'netem' and v.get('root') for v in rows), rows
print(json.dumps(links))
"""
    return json.loads(docker("run", "--pull=never", "--rm", "--network", "container:"+node.name,
                             "--cap-drop", "ALL", "--cap-add", "NET_ADMIN", "--security-opt", "no-new-privileges",
                             image, "python3", "-c", script, str(delay)))


def local(home, args):
    seats = args.seats
    run = "silt-cadence-" + secrets.token_hex(6)
    label = "org.silt.localnet.run=" + run
    image = docker("image", "inspect", "--format", "{{.Id}}", args.image)
    parameters = json.loads((ROOT/"packages/silt-testnet/sdk-testnet-spec.json").read_text())
    first = max(20, 3 * seats + 6)
    parameters.update(seats=seats, min_launch_validators=seats, min_signers=seats*2//3 + 1,
                      difficulty=600000, bootstrap_height=first, snapshot_height=first+4, pow_blocks=first+12)
    raw = home / "raw.json"
    raw.write_text(docker("run", "--rm", "--pull=never", "--network", "none", "-i", image, "silt-sdk-node", "build-spec",
                          "--parameters", "/dev/stdin", "--runtime-wasm", "/usr/local/share/silt/runtime.wasm",
                          input_text=json.dumps(parameters)))
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    with ExitStack() as stack:
        nets, ranges = boot_network(stack, run, label, publish_observer=True)
        nodes = [Node(i, run, image, stack, nets, ranges, raw, label, validator=i < seats,
                      observer_port=port if i == seats else None) for i in range(seats+1)]
        validators, observer = nodes[:-1], nodes[-1]
        parallel(nodes, lambda n: n.start())
        genesis = common_hash(nodes, 0)
        require(genesis, "different genesis")
        for n in nodes:
            n.genesis, n.peers = genesis, [p for p in nodes if p is not n]
        parallel(nodes, lambda n: n.restart())
        wait("connected validators", lambda: all(n.rpc("system_health")["peers"] >= seats for n in nodes))
        for i, n in enumerate(validators, 1):
            n.restart(i*3)
            wait("mined the self-bond", lambda: common_hash(nodes, i*3))
        election = submit_bonds(validators, parameters["min_self_bond"], election_height=first)
        for n in nodes:
            n.anchor = f"{first}:{election['hash']}"
        parallel(nodes, lambda n: n.restart(parameters["pow_blocks"] if n is validators[0] else None))
        wait("NPoS finality", lambda: min(parallel(nodes, lambda n:n.final())) > parameters["pow_blocks"], 300)
        url = observer.endpoint
        require(rpc(url, "state_call", ["SiltFinalityApi_equal_votes", "0x", head(url)[1]]) == "0x01",
                "expected equal-seat NPoS")
        if args.rpc_transport_output:
            subprocess.run(["node", Path(__file__).with_name("sdk_rpc_transport.mjs"), "--rpc", url,
                            "--genesis", genesis, "--output", args.rpc_transport_output], check=True)
        phases = []
        for delay in ([0, args.delay_ms] if args.delay_ms else [0]):
            if delay:
                links = parallel(validators, lambda n: shape(n, args.shaper_image, delay))
            result = measure([url], genesis, args.samples, args.poll)
            require(result["seats"] == seats, "unexpected committee size")
            tip = result["blocks"][-1]
            wait("every node finalized sample", lambda: min(parallel(nodes, lambda n:n.final())) >= tip["height"])
            require(common_hash(nodes, tip["height"]) == tip["block"], "finality disagreement")
            result.update(validatorEgressDelayMs=delay, shapedInterfaceCount=sum(map(len, links)) if delay else 0,
                          agreeingNodes=len(nodes))
            phases.append(result)
            print(seats, "validators,", delay, "ms added,", result["finalizedArrivalSeconds"], flush=True)
        return dict(scope="Separate containers on one local Docker Engine", nodeImage=image,
                    trialParameters=parameters, phases=phases)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--samples", type=int, default=24)
    parser.add_argument("--poll", type=float, default=0.1)
    parser.add_argument("--output", type=Path, required=True)
    modes = parser.add_subparsers(dest="mode", required=True)
    localnet = modes.add_parser("local")
    localnet.add_argument("--image", default="silt-sdk:equal-votes-v30")
    localnet.add_argument("--seats", type=int, choices=(4, 7), default=4)
    localnet.add_argument("--delay-ms", type=int, default=0)
    localnet.add_argument("--shaper-image", default="silt-test:transport")
    localnet.add_argument("--rpc-transport-output", type=Path)
    remote = modes.add_parser("observe")
    remote.add_argument("--rpc", action="append", required=True)
    remote.add_argument("--genesis", required=True)
    args = parser.parse_args()
    require(2 <= args.samples <= 10000 and 0.02 <= args.poll <= 1, "invalid sample count or polling interval")
    if args.mode == "observe":
        result = measure(args.rpc, args.genesis, args.samples, args.poll)
    else:
        require(0 <= args.delay_ms <= 200, "select up to 200 ms of added egress delay")
        with tempfile.TemporaryDirectory() as tmp:
            result = local(Path(tmp), args)
    args.output.write_text(json.dumps(result, indent=2)+"\n")

if __name__ == "__main__":
    main()
