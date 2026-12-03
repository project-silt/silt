"""Rehearse Stocktensor on a fresh Silt chain and verify miner, validator, staker and owner alpha."""
import argparse
from decimal import Decimal
import hashlib
from importlib.metadata import version
import json
import math
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from numbers import Real

from sdk_graded_work import ROOT, practice_node
from sdk_subnet_compat import brief, demo_wallet
from personal_rehearsal import wait_for
from graded_epoch import settled_epoch
from sdk_wallet import local, require
from sdk_custody import audit
from silt_subtensor import SiltSubtensor, subnet_graph

TICKER = "STOCK"
ASSET = list(TICKER.encode())
PRINCIPAL = 20_000_000
TEMPO = 10


def grade_statement(genesis, netuid, validator, miner, uid, work, grade):
    return dict(domain="Silt Stocktensor grade v1", genesis=genesis, netuid=netuid,
                upstreamCommitment=work["commitment"], miner=miner, validator=validator, uid=uid,
                weights=work["weights"], block=grade["block"], transaction=grade["tx_id"])


def signed_bytes(statement):
    return json.dumps(statement, sort_keys=True, separators=(",", ":")).encode()


def exercise(chain, operator, home, meta, worker):
    transport = SiltSubtensor(chain.endpoint, chain.genesis, chain.wallet)
    owner_key = home / "wallets/accounts/operator/wallet.key"
    backer_key = home / "passive.key"
    backer = local(chain.wallet, "keygen", backer_key)
    backer_id = list(bytes.fromhex(backer["account"]))
    actors = {role: demo_wallet(role, home / "participants") for role in ("miner", "validator")}
    receipts = {}
    cold_accounts = {role: chain.account("bittensor:" + wallet.coldkeypub.ss58_address) for role, wallet in actors.items()}
    hot_accounts = {role: chain.account("bittensor:" + wallet.hotkey.ss58_address) for role, wallet in actors.items()}
    all_accounts = [bytes.fromhex(operator["account"]), backer_id, *cold_accounts.values(), *hot_accounts.values()]
    require(len({bytes(account) for account in all_accounts}) == 6,
            "every role and every work signer needs a distinct identity")

    def query(name, block, **fields):
        return chain.query({name: dict(asset=ASSET, **fields)}, block)

    def hold(account, block):
        return query("Holding", block, account=account)["balance"]

    def position(account, pool, block):
        return query("SubnetPosition", block, holder=account, validator=pool)

    def paid(signer, family, call, fields):
        return chain.send(signer, {"Paid": {"fee": "Native", "call": {family: {call: fields}}}})

    def retain(label, result):
        block = result["block"]
        known = chain.query({"Receipt": {"tx": list(bytes.fromhex(result["tx_id"]))}}, block)
        require(result["finalized"] and chain.call("chain_getBlockHash", result["height"]) == block
                and known == result["receipt"] and known["error"] is None, "failed finalized operation " + label)
        receipts[label] = brief(result)
        return result

    fee_accounts = {"backer": backer_id, **{k + "_cold": v for k, v in cold_accounts.items()},
                    **{k + "_hot": v for k, v in hot_accounts.items()}}
    for label, recipient in fee_accounts.items():
        transfer = {"Transfer": {"to": recipient, "amount": 60_000_000}}
        retain("fund_" + label, chain.send(owner_key, transfer))

    cli = [sys.executable, str(ROOT / "substrate/clients/siltcli"), "--home", str(home / "wallets"),
           "--rpc", chain.endpoint, "--genesis", chain.genesis, "--wallet-bin", chain.wallet, "--json"]
    command = [*cli, "subnet", "create", TICKER, "--mode", "Yuma", "--lot-grains", "1000",
               "--tempo", str(TEMPO), "--permits", "2", "--max-burn", "1"]
    reg = retain("register", json.loads(subprocess.check_output(command, text=True, timeout=120)))
    netuid = query("Netuid", reg["block"])
    require(netuid == 1 and query("Subnet", reg["block"])["subnet"]["registration_burn"] == 10**9,
            "incorrect pilot registration")
    for role, wallet in actors.items():
        retain(role + "_enroll", transport.register(wallet, netuid).receipt)

    def ready():
        height, block = chain.head()
        graph = subnet_graph(chain, netuid, height, block)
        rows = {row["hotkey"]: row for row in graph["neurons"]}
        if all(row["stake_grains"] and row["validator_permit"] for row in rows.values()) and len(rows) == 2:
            return {role: rows[w.hotkey.ss58_address] for role, w in actors.items()}

    roster = wait_for(ready, bool, "alpha-backed roster")
    pools = {role: chain.account(row["staking_address"]) for role, row in roster.items()}
    funds = dict(id=ASSET, to=backer_id, amount=PRINCIPAL)
    retain("fund_backer_alpha", paid(owner_key, "Subnet", "Transfer", funds))
    backing = dict(asset=ASSET, validator=pools["validator"], amount=PRINCIPAL)
    stake = retain("back_validator", paid(backer_key, "Delegation", "Stake", backing))
    require(position(backer_id, pools["validator"], stake["block"])["stake"] in (PRINCIPAL, PRINCIPAL - 1),
            "backing not credited to independent staker")
    require(not any(row["weights"] for row in query("SubnetEpoch", stake["block"])["members"] if row),
            "unexpected grade before upstream task")
    print(f"Subnet {netuid} ready, separate holder backed the validator before grading", flush=True)

    def submit_grade(signed_work):
        score = signed_work["score"]
        require("grade" not in receipts and isinstance(score, Real) and not isinstance(score, bool)
                and math.isfinite(score) and score > 0, "duplicate or invalid Stocktensor grade")
        require(signed_work["miner_uid"] == roster["miner"]["uid"] and
                signed_work["miner_hotkey"] == actors["miner"].hotkey.ss58_address and
                signed_work["validator_hotkey"] == actors["validator"].hotkey.ss58_address,
                "unexpected Stocktensor miner or validator")
        submitted = transport.set_weights(actors["validator"], netuid, [signed_work["miner_uid"]], [score])
        retain("grade", submitted.receipt)
        return receipts["grade"]

    work = worker(transport, netuid, actors["miner"], actors["validator"], submit_grade=submit_grade)
    grade = receipts.get("grade")
    require(grade is not None and work["grade"] == grade, "Stocktensor validator lacks its finalized grade receipt")
    require(stake["height"] < work["serve"]["height"] < grade["height"] and
            chain.call("chain_getBlockHash", work["serve"]["height"]) == work["serve"]["block"],
            "served endpoint was not on this chain before the grade")
    key = actors["validator"].hotkey
    statement = grade_statement(chain.genesis, netuid, key.ss58_address, work["miner_hotkey"],
                                work["miner_uid"], work, grade)
    binding = dict(statement=statement, signature=key.sign(signed_bytes(statement)).hex())
    graph = transport.metagraph(netuid, lite=False, block=grade["height"])
    require(graph.W[roster["validator"]["uid"], work["miner_uid"]] == 1, "final weight row differs from the grade")
    epoch = query("SubnetEpoch", grade["block"])
    deadline = epoch["through"] + TEMPO
    print(f"Real result graded at {grade['height']}, checking next settled epoch", flush=True)
    block, parent, header, last = settled_epoch(chain, query, deadline)
    height = int(header["number"], 16)
    holder = list(bytes.fromhex(operator["account"]))
    awards = {bytes(account): (mined, dividend) for account, mined, dividend in last["payouts"]}
    deltas, positions = {}, {}
    for name, account, pool in [
        ("miner", cold_accounts["miner"], pools["miner"]),
        ("validator", cold_accounts["validator"], pools["validator"]),
        ("staker", backer_id, pools["validator"]),
    ]:
        before, after = position(account, pool, parent), position(account, pool, block)
        positions[name] = {"before": before["stake"], "after": after["stake"]}
        deltas[name] = after["stake"] - before["stake"]
        require(hold(account, block) == hold(account, parent), "wallet transfer during measured payout")
        native = {"Account": {"account": account}}
        require(chain.query(native, parent)["free"] == chain.query(native, block)["free"],
                "unexpected native SILT payment to a subnet participant")
        if name == "staker":
            # Share purchases can round the initial redeemable balance down one grain.
            # The lifetime earnings counter floors at zero until the holder recovers it.
            for field in ("shares", "deposited", "withdrawn"):
                require(before[field] == after[field], "staker principal or shares changed during payout")
            for snapshot in (before, after):
                expected = max(0, int(snapshot["withdrawn"]) + snapshot["stake"] - int(snapshot["deposited"]))
                require(int(snapshot["earned"]) == expected, "staker earnings differ from redeemable balance")
            positions[name].update(principal=int(after["deposited"]), earnedBefore=int(before["earned"]),
                                   earnedAfter=int(after["earned"]))
    mined, miner_dividend = awards[bytes(pools["miner"])]
    validator_mined, gross = awards[bytes(pools["validator"])]
    owner = hold(holder, block) - hold(holder, parent)
    require(mined == deltas["miner"] > 0 and miner_dividend == validator_mined == 0,
            "miner did not earn alpha from graded work")
    require(deltas["validator"] > 0 and deltas["staker"] > 0
            and abs(deltas["validator"] + deltas["staker"] - gross) <= 2,
            "the validator and independent staker did not share its dividend")
    require(mined + gross + owner == last["issued"] == last["scheduled"] == TEMPO * 250_000_000
            and last["owner_reward"] == owner > 0, "subnet issuance and owner balance do not reconcile")
    book = query("Book", block)
    require(not book["asks"] and not book["bids"], "expected an empty STOCK book")
    custody = audit(chain.endpoint, str(Path(chain.wallet).with_name("silt-custody")), height)
    require(custody["block"] == block and custody["subnets"][TICKER]["issued"] ==
            query("Subnet", block)["subnet"]["issued"], "independent custody disagrees with issuance")
    withdraw = retain("redeem_backer", paid(backer_key, "Delegation", "Withdraw",
                        dict(asset=ASSET, validator=pools["validator"], amount=None)))
    prior = chain.call("chain_getHeader", withdraw["block"])["parentHash"]
    proceeds = hold(backer_id, withdraw["block"]) - hold(backer_id, prior)
    prior_stake = position(backer_id, pools["validator"], prior)["stake"]
    remaining = position(backer_id, pools["validator"], withdraw["block"])["stake"]
    def book_counts(at):
        orders = query("Book", at)
        return {side: len(orders[side]) for side in ("bids", "asks")}
    books = {"before": book_counts(prior), "after": book_counts(withdraw["block"])}
    require(all(count == 0 for snapshot in books.values() for count in snapshot.values()),
            "unstaking must return spendable STOCK with both sides of the book empty")
    redemption = dict(book=books, parent=prior, priorStake=prior_stake, remaining=remaining,
                      liquidBefore=hold(backer_id, prior), liquidAfter=hold(backer_id, withdraw["block"]))
    require(remaining == 0
            and proceeds == prior_stake and proceeds >= positions["staker"]["after"] and proceeds > PRINCIPAL,
            "backer did not redeem earnings and principal")
    if "launch" in meta:
        next_height = withdraw["height"] + 1
        wait_for(chain.head, lambda tip: tip[0] >= next_height, "free STOCK after unstaking")
        next_block = chain.call("chain_getBlockHash", next_height)
        retained = dict(height=next_height, block=next_block, liquid=hold(backer_id, next_block),
                        staked=position(backer_id, pools["validator"], next_block)["stake"])
        require(chain.call("chain_getHeader", next_block)["parentHash"] == withdraw["block"]
                and retained["liquid"] == redemption["liquidAfter"] and retained["staked"] == 0,
                "unstaked STOCK did not remain free at the next finalized block")
        redemption["nextBlock"] = retained
    return dict(genesis=chain.genesis, image=meta["image"], runtime=chain.call("state_getRuntimeVersion", block)["specVersion"],
                ticker=TICKER, netuid=netuid, upstream=work, gradeBinding=binding, hostWalletVersion=version("bittensor-wallet"),
                registrationBurnGrains=10**9, receipts=receipts, owner=operator["address"], staker=backer["address"],
                roles={role: {k: row[k] for k in ("uid", "hotkey", "coldkey", "staking_address")}
                       for role, row in roster.items()},
                payout=dict(height=height, hash=block, parent=parent, through=last["through"], issued=last["issued"],
                            minerAward=mined, grossValidatorDividend=gross, ownerAward=owner,
                            positionDeltas=deltas, positions=positions, backerDeposit=PRINCIPAL, backerWithdrawal=proceeds,
                            redemption=redemption,
                            alphaCustody=custody["subnets"][TICKER], bids=0, asks=0))


def verify_receipt(receipt):
    """Replay the off-chain work and arithmetic. Canonical block checks require the live node."""
    from bittensor_wallet import Keypair
    from stocktensor_v11 import replay, SOURCE

    work, binding = receipt["upstream"], receipt["gradeBinding"]
    miner, validator = (receipt["roles"][role] for role in ("miner", "validator"))
    grade = receipt["receipts"]["grade"]
    bundle = work["bundle"]
    digest = replay(bundle)
    require(work["source"] == SOURCE and work["sdk"] == "11.1.0" and
            digest == work["verification"] and work["commitment"] == f"stx1:{bundle['epoch']}:{digest}",
            "signed bundle, commitment, SDK or source mismatch")
    require(bundle["netuid"] == receipt["netuid"] and bundle["validator"] == validator["hotkey"] and
            set(bundle["weights"]) == {miner["hotkey"]} and
            Decimal(bundle["weights"][miner["hotkey"]]) == Decimal(str(work["score"])) > 0 and
            work["weights"] == [[miner["uid"], work["score"]]], "grade does not match the signed bundle")
    if "grade" in work or "directoryBlock" in work:
        require(work.get("grade") == grade and work.get("directoryBlock") == work["serve"]["block"],
                "worker acknowledgement does not match the recorded directory and finalized grade")
    statement = grade_statement(receipt["genesis"], receipt["netuid"], validator["hotkey"], miner["hotkey"],
                                miner["uid"], work, grade)
    require(binding["statement"] == statement and Keypair(ss58_address=validator["hotkey"]).verify(
            signed_bytes(statement), bytes.fromhex(binding["signature"])),
            "invalid validator signature binding grade to chain")
    if receipt.get("launch") or receipt["runtime"] == 28:
        launch = receipt["launch"]
        require(receipt["runtime"] == 28 and launch["genesis"] == receipt["genesis"] == receipt["artifacts"]["genesis"]
                and launch["minimumLaunchValidators"] == len(launch["electedStakeGrains"]) == 4
                and all(stake > 0 for stake in launch["electedStakeGrains"].values())
                and launch["minimumSigners"] == 3 and launch["agreeingNodes"] == 5
                and launch["electionHeight"] < launch["finalMiningHeight"]
                and launch["firstStakingHeight"] == launch["finalMiningHeight"] + 1 < receipt["receipts"]["register"]["height"],
                "expected a common four-validator v28 handoff before subnet registration")
    verify_payout(receipt)


def verify_payout(receipt):
    """Recompute epoch splits, custody and stake/redemption changes from public observations."""
    payout, txs = receipt["payout"], receipt["receipts"]
    work, grade = receipt["upstream"], txs["grade"]
    require(txs["fund_backer_alpha"]["height"] < txs["back_validator"]["height"] < work["serve"]["height"]
            < grade["height"] <= payout["height"] < txs["redeem_backer"]["height"],
            "backing, work, grade and payout must be in order")
    deltas = payout["positionDeltas"]
    for role in ("miner", "validator", "staker"):
        position = payout["positions"][role]
        require(position["after"] - position["before"] == deltas[role] > 0, "unearned role balance")
    issued = payout["issued"]
    require(issued == TEMPO * 250_000_000 and
            payout["minerAward"] == deltas["miner"] == issued * 41 // 100 and
            payout["grossValidatorDividend"] == issued * 41 // 100 and payout["ownerAward"] == issued * 18 // 100 and
            abs(deltas["validator"] + deltas["staker"] - payout["grossValidatorDividend"]) <= 2,
            "epoch payout differs from the STOCK allocation")
    pos = payout["positions"]["staker"]
    principal = payout["backerDeposit"]
    require(pos["principal"] == principal == PRINCIPAL and
            pos["earnedBefore"] == max(0, pos["before"] - principal) and
            pos["earnedAfter"] == max(0, pos["after"] - principal) and pos["earnedAfter"] > pos["earnedBefore"],
            "staker earnings do not reconcile with the original principal")
    amount = payout["backerWithdrawal"]
    redeem = payout.get("redemption")
    if receipt["runtime"] == 28:
        require(redeem and redeem.get("book") == {
                "before": {"bids": 0, "asks": 0}, "after": {"bids": 0, "asks": 0}},
                "expected an empty order book before and after unstaking")
        held = redeem.get("nextBlock")
        require(held and held["height"] == txs["redeem_backer"]["height"] + 1
                and held["liquid"] == redeem["liquidAfter"] and held["staked"] == 0,
                "unstaked alpha did not remain in the free balance")
    if redeem is not None:
        require(redeem["remaining"] == 0 and redeem["priorStake"] >= pos["after"] and
                amount == redeem["priorStake"] == redeem["liquidAfter"] - redeem["liquidBefore"],
                "withdrawal does not equal the redeemed position")
        if payout["height"] + 1 == txs["redeem_backer"]["height"]:
            require(redeem["parent"] == payout["hash"] and redeem["priorStake"] == pos["after"],
                    "redemption parent differs from its immediately preceding payout")
    else:
        # Earlier recordings omit the redemption snapshot. Adjacent finalized
        # blocks are the only case in which that amount is already recoverable.
        require(txs["redeem_backer"]["height"] == payout["height"] + 1 and amount == pos["after"],
                "unknown redemption amount after later activity")
    custody = payout["alphaCustody"]
    circulating = sum(custody[key] for key in ("liquid", "asks", "tasks", "services", "staked"))
    require(custody["circulating"] == circulating == custody["issued"] - custody["burned"]
            and custody["issued"] >= issued and payout["bids"] == payout["asks"] == 0,
            "custody, circulating alpha and issuance differ")


def build_evidence(chain, node_image, block):
    from stocktensor_v11 import IMAGE as worker_image

    def docker(*args):
        return subprocess.check_output(["docker", *args], text=True, timeout=60).strip()

    # Hash actual :code via RPC; separately compare the Wasm packaged with the selected image.
    code = chain.call("state_getStorage", "0x3a636f6465", block)
    require(isinstance(code, str) and code.startswith("0x"), "runtime Wasm absent from anchored state")
    digest = hashlib.sha256(bytes.fromhex(code[2:])).hexdigest()
    checksums = docker("run", "--rm", "--pull=never", "--network", "none", node_image, "sha256sum",
                       "/usr/local/bin/silt-sdk-node", "/usr/local/share/silt/runtime.wasm").splitlines()
    require(checksums[1].split()[0] == digest, "image Wasm differs from the running chain")
    return dict(genesis=chain.genesis, runtimeWasmSha256=digest, nodeSha256=checksums[0].split()[0],
                imageId=docker("image", "inspect", "--format", "{{.Id}}", node_image),
                workerImageId=docker("image", "inspect", "--format", "{{.Id}}", worker_image))


def run(image, wallet, out, worker, *, four_validator_v28=False):
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="silt-external-subnet-") as folder:
        home = Path(folder).resolve() / "chain"
        if four_validator_v28:
            from sdk_funded_localnet import launch_funded_localnet
            node = launch_funded_localnet(home, image, Path(wallet).resolve(), expected_version=28)
        else:
            node = practice_node(home, image, Path(wallet).resolve())
        with node as (chain, operator, meta):
            result = exercise(chain, operator, home, meta, worker)
            result["artifacts"] = build_evidence(chain, meta["image"], chain.genesis)
            if four_validator_v28:
                result["launch"] = meta["launch"]
    verify_receipt(result)
    with Path(out).open("x") as f:
        json.dump(result, f, indent=2, allow_nan=False)
        f.write("\n")
    print("Verified miner, validator, staker and owner earned alpha, and unstaked alpha returned to the staker.", flush=True)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--verify-receipt":
        verify_receipt(json.loads(Path(sys.argv[2]).read_text()))
        print("Verified the signed forecast bundle, signed Silt grade binding and payout arithmetic.")
        sys.exit(0)
    from stocktensor_v11 import worker
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True, help="Local Silt node image")
    parser.add_argument("--four-validator-v28", action="store_true",
                        help="launch four funded validators and one observer, require v28 NPoS at registration")
    parser.add_argument("--wallet", type=Path, required=True, help="silt-wallet, next to silt-custody")
    parser.add_argument("--output", type=Path, required=True, help="New file for the public receipt")
    args = parser.parse_args()
    require(not args.output.exists(), "choose a new output file")
    require(args.wallet.is_file() and args.wallet.with_name("silt-custody").is_file(),
            "build the host wallet and custody binaries first")
    run(args.image, args.wallet, args.output, worker, four_validator_v28=args.four_validator_v28)
