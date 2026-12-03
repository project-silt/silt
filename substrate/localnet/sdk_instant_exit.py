"""Check one-transaction SILT exits with siltcli and a fresh four-validator v29 chain."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from sdk_funded_localnet import launch_funded_localnet
from sdk_cli_nominator import observed_receipt
from sdk_docker import ROOT, SEED, common_hash, docker, parallel, require, wait
from silt_cli_status import consensus
from silt_nominations import instant_exits


def node_cli(node, *args):
    # Link a disposable wallet profile to the validator's existing in-container
    # key. Its private material stays in the original Docker volume.
    node.inside("python3", "-c", """from pathlib import Path
import json,sys
d=Path('/silt/exit-cli/accounts/operator')
d.mkdir(parents=True,exist_ok=True)
if not (d/'wallet.key').is_file(): (d/'wallet.key').symlink_to(sys.argv[1])
(d/'account.json').write_text(json.dumps(dict(name='operator', scheme='ML-DSA-65', account=sys.argv[2], address=sys.argv[3])))
""", SEED, node.account, node.address)
    return json.loads(node.inside("siltcli", "--home", "/silt/exit-cli", "--rpc", node.endpoint,
                                  "--genesis", node.genesis, "--json", *args, timeout=210))


def mined_cli(nodes, signer, height, *args):
    """Sign on a paused mining head, then advance it and observe the CLI receipt."""
    def submitted(future):
        if future.done():
            raise AssertionError(f"CLI returned before a block could include the transaction: {future.exception()}")
        pending = signer.rpc("author_pendingExtrinsics")
        return pending[0] if len(pending) == 1 else None

    with ThreadPoolExecutor(max_workers=1) as worker:
        receipt = worker.submit(node_cli, signer, *args)
        wire = wait("wallet submitted its transaction", lambda: submitted(receipt))
        miner = nodes[0]
        miner.restart(height)
        # Restarting drops the miner's local pool. Its peers retain the signed
        # call; submit the exact same bytes to the restarted process as well.
        try:
            miner.rpc("author_submitExtrinsic", wire)
        except RuntimeError as err:
            require(any(word in str(err).lower() for word in ("already", "stale", "outdated", "duplicate")), str(err))
        wait("all five nodes see the mined cutoff", lambda: common_hash(nodes, height))
        return receipt.result(timeout=95)


def account_at(chain, account, block):
    return chain.query({"Account": {"account": list(bytes.fromhex(account))}}, block)


def exercise(home, image, wallet):
    mining = {}

    def before_election(chain, nodes):
        signer = nodes[1]
        bond = account_at(chain, signer.account, common_hash(nodes, 22))["stake"]["bonded"]
        require(bond == 150_000_000, "pre-election test participant has the wrong self-bond")
        for height, op in [(30, ("nominate", "0.05", nodes[0].address)), (38, ("unstake", "0.05"))]:
            result = mined_cli(nodes, signer, height, *op)
            block = result["block"]
            require(result["state"] == "mined" and result["finalized"] is False
                    and result["receipt"]["error"] is None and result["height"] <= height
                    and common_hash(nodes, result["height"]) == block, "expected a provisional mining receipt")
            parent = chain.call("chain_getHeader", block)["parentHash"]
            state = consensus(chain, block)
            before, after = account_at(chain, signer.account, parent), account_at(chain, signer.account, block)
            returned = 50_000_000 if op[0] == "unstake" else -50_000_000
            nominated_before = (before["stake"]["nomination"] or [0])[0]
            nominated_after = (after["stake"]["nomination"] or [0])[0]
            require(not state["pos"] and not state["committee"] and state["firstElectionHeight"] is None
                    and before["stake"]["bonded"] == after["stake"]["bonded"] == bond
                    and nominated_before - nominated_after == returned and not after["stake"]["unlocking"]
                    and after["free"] - before["free"] == returned - result["fee_grains"],
                    "PoW transaction did not move its exact principal independently of the self-bond")
            if op[0] == "unstake":
                require(result["immediate"], "CLI did not confirm an immediate PoW exit")
            display = json.loads(subprocess.check_output([
                sys.executable, str(ROOT / "siltcli"), "--rpc", chain.endpoint, "--genesis", chain.genesis,
                "--wallet-bin", str(wallet), "--json", "stake", "--address", signer.address,
            ], text=True, timeout=60))
            require(display["finalized"] is False and display["height"] == height
                    and display["nominatedGrains"] == nominated_after,
                    "CLI stake did not show the provisional pre-election position")
            mining[op[0]] = dict(height=result["height"], block=block, parent=parent, state=result["state"],
                                  txId=result["tx_id"], account=signer.account, beforeFreeGrains=before["free"],
                                  afterFreeGrains=after["free"], principalGrains=abs(returned), feeGrains=result["fee_grains"],
                                  observedStakeAt=display["block"], nominatedGrains=display["nominatedGrains"])
        print(f"Pre-election nomination at {mining['nominate']['height']} returned to spendable SILT "
              f"at mined block {mining['unstake']['height']}.", flush=True)

    def after_election(chain, nodes):
        signer = nodes[2]
        try:
            mined_cli(nodes, signer, 50, "unstake", "0.15", "--self-bond")
        except RuntimeError as error:
            reason = re.search(r"charged dispatch failure at (0x[0-9a-f]{64}): (.+)", str(error))
            require(reason and "committed to the PoW handoff" in reason[2], f"unexpected founding self-bond result: {error}")
        else:
            raise AssertionError("founding validator removed its self-bond during the handoff")
        block = reason[1]
        header = chain.call("chain_getHeader", block)
        before = account_at(chain, signer.account, header["parentHash"])
        after = account_at(chain, signer.account, block)
        require(before["stake"]["bonded"] == after["stake"]["bonded"] == 150_000_000
                and after["nonce"] == before["nonce"] + 1 and not after["stake"]["unlocking"],
                "founding self-bond or queue changed on refusal")
        mining["foundingValidatorGuard"] = dict(height=int(header["number"],16), block=block, reason=reason[2],
                                               account=signer.account, bondedGrains=after["stake"]["bonded"])

    with launch_funded_localnet(home, image, wallet, expected_version=29,
                                before_election=before_election, after_election=after_election) as (chain, holder, meta):
        validators, observer = meta["validators"], meta["observer"]
        nodes = [*validators, observer]
        snapshot = meta["launch"]["firstStakingHash"]
        require(instant_exits(chain, snapshot, 29), "fresh chain did not activate instant exits at handoff")
        require(all(common_hash(nodes, row["height"]) == row["block"] for row in mining.values()),
                "the later finalized chain does not contain the provisional PoW receipts")
        executable = ROOT / "substrate/clients/siltcli"
        cli = [sys.executable, str(executable), "--wallet-bin", str(wallet), "--rpc", chain.endpoint,
               "--genesis", chain.genesis, "--home", str(home / "wallets"), "--json"]

        def run(*args, **kwargs):
            return json.loads(subprocess.check_output([*cli, *args], text=True, timeout=210, **kwargs))

        def ledger(account, block):
            return account_at(chain, account, block)

        def reward_grains(account, block):
            wire = chain.call("state_call", "SiltApi_staking_reward", "0x" + account, block)
            require(len(wire) == 18, "unexpected staking credit encoding")
            return int.from_bytes(bytes.fromhex(wire[2:]), "little")

        def check_exit(result, account, field, principal):
            receipt = observed_receipt(observer, result, account)
            require(result["immediate"] and result["amount_grains"] == principal and
                    result["self_bond"] == (field == "bonded"), "wrong CLI settlement or stake source")
            block = receipt["block"]
            parent = chain.call("chain_getHeader", block)["parentHash"]
            before, after = ledger(account, parent), ledger(account, block)
            stake, remaining = before["stake"][field], after["stake"][field]
            if field == "nomination":
                stake = stake[0]
                remaining = remaining[0] if remaining else 0
            credit = reward_grains(account, block)
            require(stake - remaining == principal and after["stake"]["unlocking"] == before["stake"]["unlocking"] == []
                    and after["free"] - before["free"] == principal + credit - receipt["feeGrains"]
                    and after["nonce"] == before["nonce"] + 1, "instant exit failed principal/fee/reward reconciliation")
            return {**receipt, "parent": parent, "account": account, "source": field, "principalGrains": principal,
                    "stakeBeforeGrains": stake, "stakeAfterGrains": remaining, "unlocking": after["stake"]["unlocking"],
                    "beforeFreeGrains": before["free"], "afterFreeGrains": after["free"], "signingCreditGrains": credit}

        receiver = run("--account", "receiver", "wallet", "create", "--unencrypted")
        principal = 1_500_000_000
        nomination = observed_receipt(observer, run("nominate", "1.5", validators[0].address), holder["account"])
        position = wait("the holder has elected backing",
                        lambda: active_position(run("stake"), principal), 240)
        unstake = check_exit(run("unstake", "1.5"), holder["account"], "nomination", principal)
        transfer = observed_receipt(observer, run("transfer", "1.5", "--to", receiver["address"]), holder["account"])
        parent = chain.call("chain_getHeader", transfer["block"])["parentHash"]
        before = ledger(receiver["account"], parent)["free"]
        after = ledger(receiver["account"], transfer["block"])["free"]
        require(transfer["nonce"] == unstake["nonce"] + 1 and after - before == principal,
                "closed principal was not transferable in the next signed action")
        transfer.update(receiver=receiver["account"], beforeFreeGrains=before, afterFreeGrains=after)
        print(f"Nominator unstaked at block {unstake['height']} and transferred the principal at {transfer['height']}.",
              flush=True)

        exiting = validators[-1]
        protected = validators[-2]
        self_exit = check_exit(node_cli(exiting, "unstake", "0.15", "--self-bond"), exiting.account, "bonded", 150_000_000)
        try:
            node_cli(protected, "unstake", "0.15", "--self-bond")
        except RuntimeError as error:
            reason = re.search(r"charged dispatch failure at (0x[0-9a-f]{64}): (.+)", str(error))
            require(reason and ("signing quorum" in reason[2] or "funded successor" in reason[2]),
                    f"unexpected reason for protected exit refusal: {error}")
            block, message = reason[1], reason[2]
        else:
            raise AssertionError("a second full self-bond exit left only two funded validators")
        header = wait("observer received protected exit", lambda: chain.call("chain_getHeader", block))
        height = int(header["number"], 16)
        wait("observer finalized protected exit", lambda: chain.head()[0] >= height)
        require(chain.call("chain_getBlockHash", height) == block, "observer disagreed on protected exit")
        before, after = ledger(protected.account, header["parentHash"]), ledger(protected.account, block)
        fee = chain.query("Supply", header["parentHash"])["fee"]
        require(after["stake"]["bonded"] == before["stake"]["bonded"] == 150_000_000
                and after["stake"]["unlocking"] == before["stake"]["unlocking"] == []
                and after["nonce"] == before["nonce"] + 1
                and after["free"] - before["free"] == reward_grains(protected.account, block) - fee,
                "protected exit changed principal or added to the queue")
        rejected = dict(account=protected.account, block=block, height=height, reason=message,
                        beforeBondedGrains=before["stake"]["bonded"], afterBondedGrains=after["stake"]["bonded"],
                        chargedFeeGrains=fee, beforeFreeGrains=before["free"], afterFreeGrains=after["free"],
                        beforeUnlocking=before["stake"]["unlocking"], afterUnlocking=after["stake"]["unlocking"])
        expected = {v.account for v in validators if v is not exiting}

        def successor():
            h, b = chain.head()
            return (h, b) if set(consensus(chain, b)["committee"]) == expected else None

        installed, _ = wait("three remaining validators form the new committee", successor, 240)
        end = installed + 2
        wait("all peers finalize under three remaining validators", lambda: min(parallel(nodes, lambda n: n.final())) >= end)
        block = common_hash(nodes, end)
        require(block and set(consensus(chain, block)["committee"]) == expected, "finalized successor mismatch")
        wasm = "/usr/local/share/silt/runtime.wasm"
        digest = docker("run", "--rm", "--pull=never", "--network", "none", meta["image"], "sha256sum", wasm).split()[0]
        return dict(scope="Disposable local Docker chain, four initial validators and one archive observer.",
                    runtimeVersion=29, image=meta["image"], runtimeWasmSha256=digest,
                    cliSha256=hashlib.sha256(executable.read_bytes()).hexdigest(), launch=meta["launch"],
                    mining=mining, nomination=nomination, activeNominationAt=position["block"], holderExit=unstake, transfer=transfer,
                    validatorExit=self_exit, protectedExit=rejected,
                    successor=dict(validators=sorted(expected), observedAt=installed, finalizedThrough=end,
                                   block=block, agreeingNodes=len(nodes)))


def active_position(position, principal):
    return position if position["instantExitActive"] and position["activeBackingGrains"] == principal else None


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="silt-sdk:instant-exit-v29")
    parser.add_argument("--wallet", type=Path, required=True, help="host silt-wallet binary")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as temp:
        result = exercise(Path(temp) / "chain", args.image, args.wallet.resolve())
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print("Finalized both immediate exits, observed the funded-quorum refusal, and verified successor finality.")
