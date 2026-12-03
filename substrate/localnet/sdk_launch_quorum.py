"""Rehearse four-to-start, three-to-continue on five isolated Docker nodes."""
import argparse
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import secrets
import sys
import tempfile
from types import SimpleNamespace

from docker_handoff import docker, parallel
from handoff import require
from sdk_docker import Node, REWARD, RPC, STOP, boot_network, common_hash, wait

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "substrate/clients"))
from sdk_signer_rewards_observer import commit_signers
from silt_cli_status import consensus


def check_supply(observer, block, mining_blocks, staking_blocks):
    supply = observer.query("Supply", block)
    require(supply["pow"] == mining_blocks * REWARD and supply["pos"] == staking_blocks * REWARD,
            "mining/staking issuance differs from one subsidy per canonical height")
    return {"powGrains": supply["pow"], "posGrains": supply["pos"]}


def bonds_at(observer, operators, block):
    return [observer.query({"Account": {"account": list(bytes.fromhex(n.account))}}, block)
            ["stake"]["bonded"] for n in operators]


def submit_and_mine(signers, amount, miner, observer, ceiling):
    signed = parallel(signers, lambda n: n.sign({"Bond": {"amount": amount}}, 0))
    for tx in signed:
        require(observer.rpc("author_submitExtrinsic", tx["extrinsic"]) == tx["extrinsic_hash"],
                "observer returned a different transaction hash")
    miner.restart(ceiling)
    for tx in signed:
        try:
            require(miner.rpc("author_submitExtrinsic", tx["extrinsic"]) == tx["extrinsic_hash"],
                    "miner returned a different transaction hash")
        except RuntimeError as err:
            if not any(s in str(err).lower() for s in ("already", "stale", "outdated", "duplicate")):
                raise


def rehearse(image):
    image = docker("image", "inspect", "--format", "{{.Id}}", image)
    parameters = json.loads((ROOT / "packages/silt-testnet/sdk-testnet-spec.json").read_text())
    parameters.update(min_launch_validators=4, difficulty=600_000)
    early, target = parameters["bootstrap_height"], parameters["pow_blocks"]
    require((early, target, parameters["min_signers"], parameters["seats"]) == (20, 32, 3, 4),
            "this rehearsal uses the short four-seat profile")
    bond = 200_000_000
    require(bond >= parameters["min_self_bond"] and 3 * bond > parameters["min_signing_stake"],
            "three participants must independently meet the ordinary quorum's stake thresholds")
    wasm = "/usr/local/share/silt/runtime.wasm"
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
        raw = Path(tmp) / "raw.json"
        raw.write_text(docker("run", "--rm", "--network", "none", "-i", image, "silt-sdk-node",
                              "build-spec", "--parameters", "/dev/stdin", "--runtime-wasm", wasm,
                              input_text=json.dumps(parameters), timeout=150) + "\n")
        report = {"scope": "Four validator nodes and an archive observer on one local Docker host.",
                  "image": image,
                  "runtimeWasmSha256": docker("run", "--rm", "--network", "none", image, "sha256sum", wasm).split()[0],
                  "rawSpecSha256": hashlib.sha256(raw.read_bytes()).hexdigest(),
                  "parameters": parameters}
        run = "silt-launch-quorum-" + secrets.token_hex(4)
        label = "org.silt.localnet.run=" + run
        networks, subnets = boot_network(stack, run, label)
        nodes = [Node(i, run, image, stack, networks, subnets, raw, label) for i in range(5)]
        operators, observer, miner = nodes[:4], nodes[4], nodes[0]
        parallel(nodes, lambda n: n.start())
        genesis = common_hash(nodes, 0)
        require(genesis, "nodes disagree at genesis")
        version = observer.rpc("state_getRuntimeVersion", genesis)["specVersion"]
        require(version == 28, "expected the launch-quorum runtime at genesis")
        report.update(genesis=genesis, runtimeVersion=version)
        for node in nodes:
            node.genesis = genesis
            node.peers = [other for other in nodes if other is not node]
        parallel(nodes, lambda n: n.restart())
        wait("five connected nodes", lambda: all(n.rpc("system_health")["peers"] >= 4 for n in nodes))
        for i, node in enumerate(operators, 1):
            node.restart(i * 3)
            wait("all wallets mined initial funds", lambda: common_hash(nodes, i * 3))
        three_only_height = target + 2
        submit_and_mine(operators[:3], bond, miner, observer, three_only_height)
        before_launch = []
        chain = SimpleNamespace(call=observer.rpc)
        for height in (early, target, three_only_height):
            block = wait(f"mined block {height} with only three bonds", lambda: common_hash(nodes, height), 240)
            state = consensus(chain, block)
            require(bonds_at(observer, operators, block) == [bond, bond, bond, 0],
                    "wrong number of funded candidates")
            require(not state["pos"] and state["firstElectionHeight"] is None
                    and state["terminalMiningHeight"] is None and not state["committee"],
                    "three candidates armed the handoff")
            before_launch.append(dict(height=height, block=block, firstElection=state["firstElectionHeight"],
                                cutoff=state["terminalMiningHeight"], bonds=[bond, bond, bond, 0],
                                **check_supply(observer, block, height, 0)))
        require(all(m is None for m in parallel(nodes, lambda n: n.rpc("silt_electionManifest"))),
                "an operator observed an election with only three funded candidates")
        report["threeFunded"] = before_launch
        status = json.loads(observer.inside("siltcli", "--json", "--rpc", RPC, "--genesis", genesis, "status"))
        require(status["minimumLaunchValidators"] == 4 and status["minSigners"] == 3
                and status["phase"] == "PoW" and status["terminalMiningHeight"] is None,
                "operator CLI reported the wrong founding or signing rule")
        report["cliAtThree"] = {field: status[field] for field in
                                ("minimumLaunchValidators", "minSigners", "phase", "terminalMiningHeight")}
        print(f"Three funded candidates mined past the earliest cutoff to block {three_only_height}.", flush=True)

        submit_and_mine(operators[3:], bond, miner, observer, three_only_height + 2)
        wait("fourth bond mined", lambda: common_hash(nodes, three_only_height + 2))
        manifests = parallel(nodes, lambda n: n.rpc("silt_electionManifest"))
        manifest = manifests[0]
        require(manifest and all(m == manifest for m in manifests), "nodes disagree on the first election")
        first = manifest["height"]
        require(three_only_height < first <= three_only_height + 2 and
                {bytes(key).hex(): stake for key, stake in manifest["committee"]}
                == {n.account: bond for n in operators}, "unexpected first funded election")
        terminal = first + target - early
        block = common_hash(nodes, first)
        state = consensus(chain, block)
        require(state["firstElectionHeight"] == first and state["terminalMiningHeight"] == terminal
                and block == manifest["hash"], "election armed the wrong checkpoint or cutoff")
        report["election"] = dict(height=first, hash=block, cutoff=terminal, committee=state["committee"])
        for n in nodes:
            n.anchor = f"{first}:{block}"
        parallel(nodes, lambda n: n.restart(terminal if n is miner else None))
        wait("all five nodes finalized the first staking block", lambda: min(parallel(nodes, lambda n: n.final())) >= terminal + 1, 280)
        mined, staked = common_hash(nodes, terminal), common_hash(nodes, terminal + 1)
        require(mined and staked and observer.rpc("chain_getHeader", staked)["parentHash"] == mined,
                "nodes disagree across the PoW to NPoS transition")
        require(consensus(chain, staked)["pos"], "staking did not activate")
        _, terminal_signers = commit_signers(observer.rpc("chain_getBlock", staked)["block"]["extrinsics"][0])
        require(3 <= len(terminal_signers) <= 4 and set(terminal_signers) <= set(state["committee"]),
                "unexpected signers on the terminal checkpoint")
        report["handoff"] = dict(lastMined=dict(height=terminal, block=mined, **check_supply(observer, mined, terminal, 0)),
                                 firstStaked=dict(height=terminal + 1, block=staked, signers=terminal_signers, **check_supply(observer, staked, terminal, 1)))
        print(f"Four elected candidates handed off at {terminal} → {terminal + 1}.", flush=True)

        # Take down a validator that verifiably signed the final mining checkpoint.
        offline = next(n for n in reversed(operators) if n.account in terminal_signers)
        offline.inside("python3", "-c", STOP)
        docker("stop", "--time", "1", offline.name)
        online = [n for n in nodes if n is not offline]
        stopped_at = max(parallel(online, lambda n: n.best()))
        # Stay offline across a full 16-block staking session.
        final_height = stopped_at + 18
        wait("three validators and observer finalized fresh blocks", lambda: min(parallel(online, lambda n: n.final())) >= final_height, 220)
        rows = []
        # A child's commits are for its parent. Skip the first child after the stop,
        # which might contain a vote the stopped node sent just before it went offline.
        for height in (stopped_at + 2, stopped_at + 3, final_height - 1, final_height):
            block = common_hash(online, height)
            require(block, "remaining nodes disagree on the finalized block")
            inherent = observer.rpc("chain_getBlock", block)["block"]["extrinsics"][0]
            _, signers = commit_signers(inherent)
            require(set(signers) == {n.account for n in operators if n is not offline}, "outage proof includes unexpected signers")
            rows.append(dict(height=height, block=block, signers=signers, **check_supply(observer, block, terminal, height - terminal)))
        require(docker("inspect", "--format", "{{.State.Running}}", offline.name) == "false",
                "offline validator restarted during measurement")
        report["outage"] = dict(offlineAccount=offline.account, stoppedByHeight=stopped_at, finalizedByNodes=len(online), blocks=rows)
        print(f"Three validators finalized through {final_height} with the fourth offline.", flush=True)
        return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="silt-sdk:launch-quorum-v28")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    receipt = rehearse(args.image)
    args.output.write_text(json.dumps(receipt, indent=2) + "\n")
