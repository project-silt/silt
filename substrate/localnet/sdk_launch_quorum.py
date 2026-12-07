"""Rehearse four-to-start, three-to-continue on five isolated Docker nodes."""
import argparse
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import secrets
import sys
import tempfile
import time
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


def exact_third_recovery(operators, observer, offline, terminal):
    nodes = [*operators, observer]
    online = [n for n in nodes if n is not offline]
    require(docker("inspect", "--format", "{{.State.Running}}", offline.name) == "false",
            "the one-third validator must be stopped")

    def shared_tip():
        tips = parallel(online, lambda n: n.tips())
        return tips[0] if all((t["best"], t["final"], t["canonical_at_final"]) ==
                              (tips[0]["best"], tips[0]["final"], tips[0]["final"]) for t in tips) else None

    # Allow a certificate signed before shutdown to propagate. Measure from the
    # first common tip, then require both best and finalized to remain unchanged.
    time.sleep(3)
    tip = wait("surviving peers agree after shutdown", shared_tip)
    height = tip["final_height"]
    block = tip["final"]
    state = consensus(SimpleNamespace(call=observer.rpc), block)
    committee = state["committee"]
    total = sum(committee.values())
    remaining = total - committee[offline.account]
    require(set(committee) == {n.account for n in operators} and state["pos"] and
            committee[offline.account] * 3 == total and remaining * 3 == total * 2 and
            len(committee) - 1 >= state["minSigners"] and remaining >= state["minSigningStakeGrains"],
            "outage must isolate the strict two-thirds condition")
    start = time.monotonic()
    samples = []
    for seconds in (0, 6, 12, 18, 24):
        time.sleep(max(0, start + seconds - time.monotonic()))
        sample = shared_tip()
        require(sample and sample["best"] == tip["best"] and sample["final"] == block,
                "best or finalized head changed during the one-third outage")
        require(min(parallel(online, lambda n: n.rpc("system_health")["peers"])) >= len(online) - 1,
                "a surviving node lost its other online peers")
        samples.append(dict(elapsedSeconds=round(time.monotonic() - start, 2),
                            finalizedHeight=height, finalizedHash=block, bestHeight=sample["best_height"],
                            bestHash=sample["best"], **check_supply(observer, block, terminal, height - terminal)))
    require(docker("inspect", "--format", "{{.State.Running}}", offline.name) == "false",
            "offline validator came back early")
    print(f"Exactly two-thirds online held finalized block {height} for {samples[-1]['elapsedSeconds']} seconds.", flush=True)

    # Docker retains the original volumes and both network attachments on start.
    # Node.start also checks that the persisted node identity matches.
    docker("start", offline.name)
    offline.start()
    final_height = height + 6
    wait("all five nodes finalized six new blocks after restart",
         lambda: min(parallel(nodes, lambda n: n.final())) >= final_height, 240)
    require(common_hash(nodes, height) == block, "the finalized outage checkpoint changed after restart")
    previous = common_hash(nodes, terminal)
    require(previous, "terminal mining checkpoint differs")
    def balances(at):
        def spendable(node):
            query = {"Account": {"account": list(bytes.fromhex(node.account))}}
            return observer.query(query, at)["free"]
        return parallel(operators, spendable)

    before = balances(previous)
    rows = []
    for h in range(terminal + 1, final_height + 1):
        current = common_hash(nodes, h)
        require(current, "nodes disagree on finalized history after restart")
        body = observer.rpc("chain_getBlock", current)["block"]
        require(body["header"]["parentHash"] == previous, "the canonical ancestry is discontinuous")
        _, signers = commit_signers(body["extrinsics"][0])
        require(offline.account in signers, "a staking block certified its parent with at most two thirds")
        def reward(node):
            value = observer.rpc("state_call", "SiltApi_staking_reward", "0x" + node.account, current)
            require(len(value) == 18, "unexpected staking credit encoding")
            return int.from_bytes(bytes.fromhex(value[2:]), "little")
        credits = parallel(operators, reward)
        require(sum(credits) == REWARD, "validator credits differ from one block subsidy")
        # The first staking block also unlocks the terminal miner's existing subsidy.
        # Read that liability from its parent's maturity queue before reconciling wallets.
        maturity = observer.query({"Maturity": {"height": h}}, previous)
        matured = [0] * len(operators)
        if h == terminal + 1:
            require(maturity and bytes(maturity[0]).hex() == operators[0].account
                    and maturity[1] == REWARD, "unexpected terminal mining maturity")
            matured[0] = maturity[1]
        else:
            require(maturity is None, "unexpected mining maturity after the handoff")
        after = balances(current)
        changes = [new - old - unlocked for new, old, unlocked in zip(after, before, matured)]
        require(changes == credits and sum(changes) == REWARD,
                f"spendable balance changes at {h} do not reconcile to one staking payment")
        ledger = {node.account: dict(beforeGrains=old, afterGrains=new, miningUnlockedGrains=unlocked)
                  for node, old, new, unlocked in zip(operators, before, after, matured)}
        rows.append(dict(height=h, block=current, parent=previous, signers=signers,
                         stakingCreditsGrains=dict(zip((n.account for n in operators), credits)),
                         spendableBalances=ledger,
                         **check_supply(observer, current, terminal, h - terminal)))
        before = after
        previous = current
    require(len({row["block"] for row in rows}) == len(rows), "repeated finalized block")
    print(f"All five nodes finalized through {final_height}. Every staking height paid exactly once.", flush=True)
    return dict(offlineAccount=offline.account, offlineGrains=committee[offline.account],
                onlineGrains=remaining, totalGrains=total, minimumSigners=state["minSigners"],
                minimumSigningGrains=state["minSigningStakeGrains"], onlineSigningValidators=len(committee)-1,
                samples=samples, samePeerIdentityAfterRestart=True, agreeingNodesAfterRestart=len(nodes),
                recoveredBlocks=final_height-height, finalizedStakingBlocks=rows)


def rehearse(image, exact_third=False):
    image = docker("image", "inspect", "--format", "{{.Id}}", image)
    parameters = json.loads((ROOT / "packages/silt-testnet/sdk-testnet-spec.json").read_text())
    parameters.update(min_launch_validators=4, difficulty=600_000)
    early, target = parameters["bootstrap_height"], parameters["pow_blocks"]
    require((early, target, parameters["min_signers"], parameters["seats"]) == (20, 32, 3, 4),
            "this rehearsal uses the short four-seat profile")
    bond = 200_000_000
    fourth_bond = 3 * bond // 2 if exact_third else bond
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
        require(version in (28, 33), "expected the launch-quorum or shared-slot runtime at genesis")
        require(not exact_third or version == 28, "a one-third stake outage pauses only a stake-weighted committee")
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

        submit_and_mine(operators[3:], fourth_bond, miner, observer, three_only_height + 2)
        wait("fourth bond mined", lambda: common_hash(nodes, three_only_height + 2))
        manifests = parallel(nodes, lambda n: n.rpc("silt_electionManifest"))
        manifest = manifests[0]
        require(manifest and all(m == manifest for m in manifests), "nodes disagree on the first election")
        first = manifest["height"]
        require(three_only_height < first <= three_only_height + 2 and
                {bytes(key).hex(): stake for key, stake in manifest["committee"]}
                == {n.account: (fourth_bond if n is operators[-1] else bond) for n in operators},
                "unexpected first funded election")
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
        require(not exact_third or offline is operators[-1], "one-third validator did not sign the handoff")
        offline.inside("python3", "-c", STOP)
        docker("stop", "--time", "1", offline.name)
        if exact_third:
            report["exactThirdRecovery"] = exact_third_recovery(operators, observer, offline, terminal)
            return report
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
    parser.add_argument("--image", default="silt:launch-operator")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--exact-third", action="store_true",
                        help="stop the signer that has exactly one third, then verify recovery and payments")
    args = parser.parse_args()
    if args.output.exists():
        parser.error("use a fresh output path")
    receipt = rehearse(args.image, args.exact_third)
    with args.output.open("x") as stream:
        stream.write(json.dumps(receipt, indent=2) + "\n")
