"""Upgrade a running four-validator v28 chain with live nominations and legacy queued principal."""
import argparse
import hashlib
import json
from pathlib import Path
import tempfile

import sdk_live_upgrade as release
from sdk_docker import REWARD, common_hash, parallel, require, wait
from sdk_funded_localnet import launch_funded_localnet
from silt_cli_status import consensus
from silt_nominations import instant_exits


def paid_stake(call):
    return {"Paid": {"fee": "Native", "call": {"Stake": call}}}


def transaction(record):
    return {field: record[field] for field in ("height", "block", "tx_id")}


def exercise(home, source, target, wallet):
    target = release.docker("image", "inspect", "--format", "{{.Id}}", target)
    run = ("run", "--rm", "--pull=never", "--network", "none", target)
    wasm = release.docker(*run, "cat", release.RELEASE, binary=True)
    target_sha = hashlib.sha256(wasm).hexdigest()
    code_hash = "0x" + hashlib.blake2b(wasm, digest_size=32).hexdigest()
    wire = release.docker(*run, "silt-sdk-node", "encode-upgrade", "--runtime-wasm", release.RELEASE)
    encoded = bytes.fromhex(wire.removeprefix("0x"))
    tx = "0x" + hashlib.blake2b(encoded, digest_size=32).hexdigest()
    require(encoded.endswith(wasm), "upgrade extrinsic contains different Wasm")
    schedule = dict(code_hash=code_hash, spec_version=29, earliest_height=48)
    with launch_funded_localnet(home, source, wallet, expected_version=28, scheduled_upgrade=schedule) as ctx:
        chain, holder, meta = ctx
        nodes = meta["validators"] + [meta["observer"]]
        a, b, c, d = meta["validators"]
        owner = holder["account"]
        key = home / "wallets/accounts/operator/wallet.key"
        plan = dict(codeHash=code_hash, version=29, earliestHeight=48)
        source_sha = release.code_sha(chain.endpoint, chain.genesis)
        require(source_sha != target_sha and release.status(chain.endpoint, chain.genesis) ==
                dict(version=28, plan=plan, applied=None), "unexpected genesis upgrade authorization")

        def ledger(account, block):
            return chain.query({"Account": {"account": list(bytes.fromhex(account))}}, block)

        def reward(account, block):
            wire = chain.call("state_call", "SiltApi_staking_reward", "0x" + account, block)
            require(len(wire) == 18, "invalid per-block staking reward")
            return int.from_bytes(bytes.fromhex(wire[2:]), "little")

        def node_send(node, action):
            n, block = chain.head()
            nonce = ledger(node.account, block)["nonce"]
            signed = node.sign(action, nonce)
            chain.submit(signed)
            result = chain.wait(signed, n, parent=block)
            require(result["receipt"] and result["receipt"]["error"] is None, "validator call failed")
            return transaction(result)

        def finalized(height):
            wait("finalized block " + str(height), lambda: chain.head()[0] >= height, 240)
            return chain.call("chain_getBlockHash", height)

        def state(height):
            block = finalized(height)
            stake = ledger(owner, block)["stake"]
            positions = [ledger(n.account, block)["stake"] for n in nodes[:4]]
            return dict(height=height, block=block, committee=consensus(chain, block)["committee"],
                        selfBonds=[p["bonded"] for p in positions], validatorQueues=[p["unlocking"] for p in positions],
                        nominationGrains=stake["nomination"][0] if stake["nomination"] else 0,
                        nominatorQueue=stake["unlocking"], exposureGrains=stake["active_exposure"])

        def release_principal(call, principal):
            out = chain.send(key, paid_stake(call))
            block = out["block"]
            parent = chain.call("chain_getHeader", block)["parentHash"]
            before, after = ledger(owner, parent), ledger(owner, block)
            fee = chain.query("Supply", parent)["fee"]
            credit = reward(owner, block)
            require(after["free"] - before["free"] == principal + credit - fee and
                    after["nonce"] == before["nonce"] + 1 and not after["stake"]["unlocking"],
                    "released principal did not reconcile with fee and staking reward")
            return dict(**transaction(out), principalGrains=principal, feeGrains=fee, rewardGrains=credit,
                        freeBefore=before["free"], freeAfter=after["free"], queueBefore=before["stake"]["unlocking"],
                        queueAfter=after["stake"]["unlocking"])

        nomination = transaction(chain.send(key, {"Nominate": {"targets": [list(bytes.fromhex(a.account))],
                                                               "amount": 600_000_000}}))
        wait("v28 election includes independent nomination",
             lambda: ledger(owner, chain.head()[1])["stake"]["active_exposure"] == 600_000_000, 240)
        old_committee = consensus(chain, chain.head()[1])["committee"]
        old_exits = [node_send(n, paid_stake({"UnbondSelf": {"amount": 150_000_000}})) for n in (c, d)]
        finalized(53)
        queued = transaction(chain.send(key, paid_stake({"UnbondNomination": {"amount": 400_000_000}})))
        before = state(queued["height"])
        require(before["selfBonds"] == [150_000_000, 150_000_000, 0, 0] and before["committee"] == old_committee
                and before["nominatorQueue"] == [[queued["height"] + 32, 400_000_000]]
                and before["nominationGrains"] == 200_000_000 and before["exposureGrains"] == 600_000_000
                and before["validatorQueues"] == [[], []] + [[[t["height"] + 32, 150_000_000]] for t in old_exits],
                "source did not contain both legacy queues and the old voting exposure")
        print(f"v28 legacy queues finalized at {queued['height']}; submitting the authorized Wasm.", flush=True)
        require(chain.call("author_submitExtrinsic", wire) == tx, "upgrade transaction hash differs")
        applied = wait("v29 code finalized", lambda: release.status(chain.endpoint, chain.head()[1])["applied"], 240)
        h = applied["height"]
        require(applied == dict(height=h, oldVersion=28, newVersion=29, codeHash=code_hash),
                "incorrect authorized upgrade receipt")
        checkpoints = []
        for height in range(h - 1, h + 2):
            snapshot = state(height)
            block = snapshot["block"]
            version = 28 if height < h else 29
            body = chain.call("chain_getBlock", block)["block"]
            observed = release.status(chain.endpoint, block)
            require(snapshot.keys() == before.keys() and all(snapshot[k] == before[k] for k in before
                    if k not in ("height", "block")) and body["extrinsics"].count(wire) == int(height == h)
                    and observed == dict(version=version, plan=plan if height < h else None,
                                         applied=applied if height >= h else None)
                    and chain.call("state_getRuntimeVersion", block)["specVersion"] == version
                    and release.code_sha(chain.endpoint, block) == (source_sha if height < h else target_sha)
                    and (height < h or release.active_receipt(chain.endpoint, block) == (applied if height > h else None)),
                    "upgrade changed principal, committee, authorization or code at the wrong boundary")
            accounts = [n.account for n in nodes[:4]] + [owner]
            balances = [ledger(who, block)["free"] for who in accounts]
            credits = [reward(who, block) for who in accounts]
            if checkpoints:
                require([free - old for free, old in zip(balances, checkpoints[-1]["freeGrains"])] == credits,
                        "the runtime upgrade changed spendable balances beyond the ordinary staking credits")
            checkpoints.append(dict(**snapshot, runtimeVersion=version, upgradeInclusions=body["extrinsics"].count(wire),
                                    freeGrains=balances, stakingCreditGrains=credits))
        first = meta["launch"]["firstStakingHeight"]
        next_rotation = h + 1 + ((first - 1 - (h + 1)) % 16)
        held = state(next_rotation)
        require(not instant_exits(chain, held["block"], 29) and held["committee"] == old_committee and
                held["nominatorQueue"] == before["nominatorQueue"] and held["selfBonds"] == before["selfBonds"],
                "underfunded upgrade released the old voting exposure")
        print(f"All four old validators retained at {next_rotation}. Rebonding the third validator.", flush=True)
        rebond = node_send(c, {"Bond": {"amount": 150_000_000}})
        next_rotation = rebond["height"] + ((first - 1 - rebond["height"]) % 16)
        activated = state(next_rotation)
        require(instant_exits(chain, activated["block"], 29) and set(activated["committee"]) == {n.account for n in (a, b, c)}
                and activated["selfBonds"] == [150_000_000] * 3 + [0] and activated["nominatorQueue"] == before["nominatorQueue"]
                and activated["validatorQueues"] == before["validatorQueues"] and activated["exposureGrains"] == 200_000_000,
                "self-funded successor failed to activate exits or changed legacy principal")
        claim = release_principal("Withdraw", 400_000_000)
        require(claim["queueBefore"] == before["nominatorQueue"], "claimed different legacy principal")
        exit_now = release_principal({"UnbondNomination": {"amount": 200_000_000}}, 200_000_000)
        require(not exit_now["queueBefore"] and ledger(owner, exit_now["block"])["stake"]["nomination"] is None,
                "new unstake left a nomination or claimed the old balance again")
        terminal = meta["launch"]["finalMiningHeight"]
        end = exit_now["height"] + 2
        wait("all four validators and observer finalized after both releases",
             lambda: min(parallel(nodes, lambda n: n.final())) >= end, 240)
        final_block = common_hash(nodes, end)
        require(final_block, "five peers disagree on final chain")
        for height in range(queued["height"], end + 1):
            supply = chain.query("Supply", finalized(height))
            require(supply["pow"] == terminal * REWARD and supply["pos"] == (height-terminal)*REWARD,
                    f"unexpected cumulative chain subsidy at {height}")
        return dict(scope="Disposable local Docker rehearsal with four founding validators and one observer.",
                    sourceImage=meta["image"], targetImage=target, sourceWasmSha256=source_sha, targetWasmSha256=target_sha,
                    launch=meta["launch"], holder=owner, balanceAccounts=accounts, genesisAuthorization=plan,
                    upgradeTransaction=tx, applied=applied,
                    oldNomination=nomination, oldValidatorExits=old_exits, oldNominationExit=queued, checkpoints=checkpoints,
                    deferred=held, rebond=rebond, activated=activated, legacyClaim=claim,
                    claimedBeforeOldMaturity=claim["height"] < before["nominatorQueue"][0][0], immediateExit=exit_now,
                    finalizedThrough=end, finalHash=final_block, agreeingNodes=len(nodes),
                    issuanceCheckedFrom=queued["height"], powIssuedGrains=supply["pow"], posIssuedGrains=supply["pos"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-image", required=True)
    parser.add_argument("--target-image", required=True)
    parser.add_argument("--wallet", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        result = exercise(Path(tmp) / "chain", args.source_image, args.target_image, args.wallet.resolve())
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print(f"v29 Wasm installed at block {result['applied']['height']}. "
          f"Instant exits opened at block {result['activated']['height']}. "
          f"Five peers finalized through block {result['finalizedThrough']}.")
