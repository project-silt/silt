"""Install v30 on a four-validator v29 chain and replay both checkpoint rules from genesis."""
import argparse
import hashlib
import json
from pathlib import Path
import tempfile
import time

import sdk_live_upgrade as release
from sdk_docker import REWARD, STOP, common_hash, parallel, require, wait
from sdk_funded_localnet import launch_funded_localnet
from sdk_signer_rewards_observer import commit_signers
from sdk_wallet import MAX_BLOCK_ITEM_BYTES, extrinsic_bytes
from silt_cli_status import certified_phases, consensus


def equal_votes(call, block):
    version = call("state_getRuntimeVersion", block)["specVersion"]
    if version == 29:
        return False
    require(version == 30, "unexpected runtime version")
    flag = call("state_call", "SiltFinalityApi_equal_votes", "0x", block)
    require(flag in ("0x00", "0x01"), "invalid finality rule flag")
    return flag == "0x01"


def verify_votes(keys, committee, equal, minimum_count, minimum_grains):
    require(len(keys) == len(set(keys)) and set(keys) <= set(committee), "invalid signer set")
    signed = sum(committee[key] for key in keys)
    require(len(keys) >= minimum_count and signed >= minimum_grains, "insufficient signers or funded SILT")
    relative = 3 * len(keys) > 2 * len(committee) if equal else 3 * signed > 2 * sum(committee.values())
    require(relative, "checkpoint failed its applicable voting threshold")


def exercise(home, source, target, wallet):
    target = release.docker("image", "inspect", "--format", "{{.Id}}", target)
    run = ("run", "--rm", "--pull=never", "--network", "none", target)
    wasm = release.docker(*run, "cat", release.RELEASE, binary=True)
    code_sha = hashlib.sha256(wasm).hexdigest()
    code_hash = "0x" + hashlib.blake2b(wasm, digest_size=32).hexdigest()
    wire = release.docker(*run, "silt-sdk-node", "encode-upgrade", "--runtime-wasm", release.RELEASE)
    encoded = extrinsic_bytes(wire, limit=MAX_BLOCK_ITEM_BYTES)
    require(encoded.endswith(wasm), "upgrade extrinsic does not contain the expected Wasm")
    tx = "0x" + hashlib.blake2b(encoded, digest_size=32).hexdigest()
    floor = 48
    schedule = dict(code_hash=code_hash, spec_version=30, earliest_height=floor)
    with launch_funded_localnet(home, target, wallet, expected_version=29, genesis_image=source,
                                scheduled_upgrade=schedule) as (chain, holder, meta):
        validators, observer = meta["validators"], meta["observer"]
        nodes, largest = [*validators, observer], validators[0]
        live = [peer for peer in nodes if peer is not largest]
        genesis_sha = release.code_sha(chain.endpoint, chain.genesis)
        require(genesis_sha == "210751a627edd6858ad8cd223edbbd3cd5a0bbb3698c46c153e0420173ae4e0b"
                and genesis_sha != code_sha, "expected the published v29 genesis and different v30 code")
        plan = dict(codeHash=code_hash, version=30, earliestHeight=floor)
        require(release.status(chain.endpoint, chain.genesis) == dict(version=29, plan=plan, applied=None),
                "missing authorized v30 upgrade")
        amount = 1_200_000_000
        key = home / "wallets/accounts/operator/wallet.key"
        nomination = chain.send(key, {"Nominate": {"amount": amount, "targets": [list(bytes.fromhex(largest.account))]}})

        def elected():
            height, block = chain.head()
            state = consensus(chain, block)
            return (height, block, state) if state["committee"].get(largest.account, 0) > amount else None

        concentrated_at, _, state = wait("v29 election with concentrated real backing", elected, 240)
        committee, minimum_count, minimum_grains = state["committee"], state["minSigners"], state["minSigningStakeGrains"]
        available = set(committee) - {largest.account}
        require(len(committee) == 4 and committee[largest.account] * 3 > 2 * sum(committee.values())
                and len(available) == minimum_count and sum(committee[key] for key in available) == minimum_grains,
                "unexpected economic concentration or minimum backing")
        print("Concentrated v29 election finalized. Stopping the most-backed validator.", flush=True)
        largest.inside("python3", "-c", STOP)
        time.sleep(4)
        stalled, stalled_hash = chain.head()
        time.sleep(12)
        require(chain.head() == (stalled, stalled_hash) and common_hash(live, stalled) == stalled_hash
                and all(peer.final() == stalled for peer in live), "weighted v29 finality unexpectedly advanced")
        largest.start()
        wait("v29 quorum recovered", lambda: chain.head()[0] >= max(floor, stalled + 2), 180)
        require(chain.call("author_submitExtrinsic", wire) == tx, "unexpected upgrade transaction hash")
        applied = wait("authorized v30 upgrade finalized", lambda: release.status(chain.endpoint, chain.head()[1])["applied"], 240)
        h = applied["height"]
        require(applied == dict(height=h, oldVersion=29, newVersion=30, codeHash=code_hash), "incorrect upgrade receipt")
        wait("first equal-vote checkpoint finalized", lambda: chain.head()[0] >= h + 2, 180)
        print(f"Installed v30 at {h}, checking the new three-vote quorum without the largest validator.", flush=True)
        largest.inside("python3", "-c", STOP)
        stopped_at = chain.head()[0]
        offline_end = stopped_at + 5
        wait("three validators finalized under equal voting", lambda: chain.head()[0] >= offline_end, 240)
        wait("every online node caught up", lambda: min(parallel(live, lambda node: node.final())) >= offline_end)
        offline_hash = common_hash(live, offline_end)
        require(offline_hash, "survivors disagree at the end of the outage")
        largest.start()
        end = offline_end + 3
        wait("the returning validator caught up", lambda: min(parallel(nodes, lambda n: n.final())) >= end, 240)
        require(common_hash(nodes, offline_end) == offline_hash, "rejoining changed finalized history")
        final_hash = common_hash(nodes, end)
        require(final_hash, "the five peers disagree after recovery")

        proofs = []
        terminal = meta["launch"]["finalMiningHeight"]
        for height in range(concentrated_at + 2, end + 1):
            block = chain.call("chain_getBlockHash", height)
            parent_block = chain.call("chain_getBlock", block)
            parent = parent_block["block"]["header"]["parentHash"]
            raw = parent_block["block"]["extrinsics"]
            require(chain.call("chain_getBlockHash", height - 1) == parent and raw.count(wire) == int(height == h),
                    "noncanonical history or duplicate upgrade")
            state = consensus(chain, parent)
            require(state["committee"] == committee and state["minSigners"] == minimum_count and
                    state["minSigningStakeGrains"] == minimum_grains, "upgrade altered economic exposure")
            equal = equal_votes(chain.call, parent)
            require(equal == (height >= h + 2), "wrong rule at the electorate that signed this block")
            cert, = [proof for engine, proof in parent_block["justifications"] if extrinsic_bytes(engine) == b"SILT"]
            prepare, commit = [], []
            for signer in committee:
                phases = certified_phases(cert, chain.genesis, parent, height, block, signer)
                if "prepare" in phases:
                    prepare.append(signer)
                if "commit" in phases:
                    commit.append(signer)
            for signers in (prepare, commit):
                verify_votes(signers, committee, equal, minimum_count, minimum_grains)
            _, paid = commit_signers(raw[0])
            verify_votes(paid, committee, height >= h + 3, minimum_count, minimum_grains)
            if stopped_at + 2 <= height <= offline_end:
                require(set(prepare) == set(commit) == set(paid) == available,
                        "offline signer was counted or received a reward")
            supply = chain.query("Supply", block)
            require(supply["pow"] == terminal * REWARD and supply["pos"] == (height - terminal) * REWARD,
                    f"issuance did not match exactly one subsidy per canonical block at {height}")
            accounts = [*committee, holder["account"]]
            credits = [int.from_bytes(extrinsic_bytes(chain.call("state_call", "SiltApi_staking_reward",
                                                                  "0x" + account, block)), "little")
                       for account in accounts]
            require(sum(credits) == REWARD and bool(credits[-1]) == (largest.account in paid),
                    "staking rewards did not reconcile to the block subsidy and paid signers")
            proofs.append(dict(height=height, block=block, equalAuthorityVotes=equal, prepare=prepare, commit=commit,
                               paidParentSigners=paid, nominatorRewardGrains=credits[-1], posIssuedGrains=supply["pos"]))

        print("Launching an additional archive observer with an empty database.", flush=True)
        cold = meta["startArchiveObserver"]()
        wait("new observer re-executed both versions", lambda: cold.final() >= end, 300)
        # Verify the Wasm, rule, economic fields and state root at both boundaries
        # and at a block containing only the three minority-backing votes.
        replay = []
        for height in (h - 1, h, h + 1, h + 2, offline_end, end):
            block = cold.rpc("chain_getBlockHash", height)
            require(block == chain.call("chain_getBlockHash", height), "late observer disagrees on finalized hash")
            version = cold.rpc("state_getRuntimeVersion", block)["specVersion"]
            rule = equal_votes(cold.rpc, block)
            require(version == (30 if height >= h else 29) and rule == (height >= h + 1)
                    and cold.rpc("chain_getHeader", block)["stateRoot"] == chain.call("chain_getHeader", block)["stateRoot"]
                    and release.code_sha(chain.endpoint, block) == (code_sha if height >= h else genesis_sha),
                    "historical state, version or rule changed during replay")
            replay.append(dict(height=height, block=block, specVersion=version, equalVotesForNextBlock=rule))

        staker = chain.query({"Account": {"account": list(bytes.fromhex(holder["account"]))}}, final_hash)["stake"]
        require(staker["nomination"][0] == amount and staker["active_exposure"] == amount,
                "upgrade or downtime changed the nomination principal")
        return dict(scope="One local Docker host, four validators and two observers; the second replayed from genesis.",
                    sourceImage=meta["genesisImage"], hostImage=target, sourceWasmSha256=genesis_sha,
                    targetWasmSha256=code_sha, launch=meta["launch"], genesisAuthorization=plan,
                    upgradeTransaction=tx, applied=applied, nominator=holder["account"],
                    nominationBlock=nomination["block"], nominationGrains=amount, largest=largest.account,
                    economicBackingGrains=committee, minSigningGrains=minimum_grains, minimumSigners=minimum_count,
                    weightedOutage=dict(pausedHeight=stalled, block=stalled_hash, observedSeconds=12),
                    equalVoteOutage=dict(stoppedAt=stopped_at, finalizedThrough=offline_end, block=offline_hash),
                    checkpoints=proofs, archiveReplay=replay, agreeingNodes=6, finalizedThrough=end, finalHash=final_hash)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-image", required=True)
    parser.add_argument("--target-image", required=True)
    parser.add_argument("--wallet", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        record = exercise(Path(tmp) / "chain", args.source_image, args.target_image, args.wallet.resolve())
    args.output.write_text(json.dumps(record, indent=2) + "\n")
    print(f"v29→v30 passed. The returning validator and the new observer both finalized {record['finalizedThrough']}.")
