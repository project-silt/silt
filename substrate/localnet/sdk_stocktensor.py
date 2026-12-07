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
from sdk_wallet import local, PQ_SPEC_NAMES, require, supports_runtime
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
    transport = SiltSubtensor(chain.endpoint, chain.genesis, chain.wallet, allow_legacy_plaintext_axons=True)
    owner_key = home / "wallets/accounts/operator/wallet.key"
    backer_key = home / "passive.key"
    backer = local(chain.wallet, "keygen", backer_key)
    backer_id = list(bytes.fromhex(backer["account"]))
    actors = {role: demo_wallet(role, home / "participants") for role in ("miner", "validator")}
    receipts = {}
    runtime = chain.call("state_getRuntimeVersion", chain.head()[1])
    require(supports_runtime(runtime), "unsupported runtime for the private Stocktensor rehearsal")
    quantum = runtime["specName"] in PQ_SPEC_NAMES
    keys = {}
    addresses = {}
    if quantum:
        for role in actors:
            keys[role] = {purpose: home / f"{role}-{purpose}.key" for purpose in ("custody", "work")}
            addresses[role] = {purpose: local(chain.wallet, "keygen", path)["address"]
                               for purpose, path in keys[role].items()}
        cold_accounts = {role: chain.account(pair["custody"]) for role, pair in addresses.items()}
        hot_accounts = {role: chain.account(pair["work"]) for role, pair in addresses.items()}
    else:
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
    reg_parent = chain.call("chain_getHeader", reg["block"])["parentHash"]
    owner_account = {"Account": {"account": list(bytes.fromhex(operator["account"]))}}
    registration = dict(parent=reg_parent, ownerBefore=chain.query(owner_account, reg_parent)["free"],
                        ownerAfter=chain.query(owner_account, reg["block"])["free"],
                        burnedBefore=chain.query("Supply", reg_parent)["burned"],
                        burnedAfter=chain.query("Supply", reg["block"])["burned"], fee=reg["receipt"]["fee"])
    require(registration["burnedAfter"] - registration["burnedBefore"] == 10**9 and
            registration["ownerBefore"] - registration["ownerAfter"] == 10**9 + registration["fee"],
            "the registration burn or separate fee is missing from finalized state")
    for role, wallet in actors.items():
        if quantum:
            retain(role + "_authorize", paid(keys[role]["custody"], "Epoch", "PrepareHotkey",
                                             dict(asset=ASSET, hotkey=hot_accounts[role], operator=None)))
            enrollment = transport.register(keys[role]["work"], netuid, custody_address=addresses[role]["custody"])
        else:
            enrollment = transport.register(wallet, netuid)
        retain(role + "_enroll", enrollment.receipt)

    def ready():
        height, block = chain.head()
        graph = subnet_graph(chain, netuid, height, block)
        rows = {row["hotkey"]: row for row in graph["neurons"]}
        if all(row["stake_grains"] and row["validator_permit"] for row in rows.values()) and len(rows) == 2:
            return {role: rows[addresses[role]["work"] if quantum else w.hotkey.ss58_address] for role, w in actors.items()}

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
        height, block = chain.head()
        current = subnet_graph(chain, netuid, height, block)["neurons"]
        latest = {participant["uid"]: participant for participant in current}
        for role, row in roster.items():
            uid = row["uid"]
            require(uid in latest and latest[uid]["hotkey"] == row["hotkey"] and latest[uid]["coldkey"] == row["coldkey"],
                    f"{role} UID changed before grade submission")
        require(latest[roster["validator"]["uid"]]["validator_permit"], "validator lost its grading permit")
        signer = keys["validator"]["work"] if quantum else actors["validator"]
        submitted = transport.set_weights(signer, netuid, [signed_work["miner_uid"]], [score])
        retain("grade", submitted.receipt)
        return receipts["grade"]

    options = {"submit_grade": submit_grade}
    if quantum:
        options["enrollment"] = dict(keys=keys, roster=roster, transports=actors, directory=home)
    work = worker(transport, netuid, actors["miner"], actors["validator"], **options)
    grade = receipts.get("grade")
    require(grade is not None and work["grade"] == grade, "Stocktensor validator lacks its finalized grade receipt")
    require(stake["height"] < work["serve"]["height"] < grade["height"] and
            chain.call("chain_getBlockHash", work["serve"]["height"]) == work["serve"]["block"],
            "served endpoint was not on this chain before the grade")
    key = actors["validator"].hotkey
    statement = grade_statement(chain.genesis, netuid, key.ss58_address, work["miner_hotkey"],
                                work["miner_uid"], work, grade)
    binding = dict(statement=statement, signature=key.sign(signed_bytes(statement)).hex())
    epoch = query("SubnetEpoch", grade["block"])
    grade_row = epoch["members"][roster["validator"]["uid"]]["weights"]
    require(grade_row == [[work["miner_uid"], 65535]], "final weight row differs from the grade")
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
        if quantum:
            cli_result = json.loads(subprocess.check_output(
                [*cli, "subnet", "balance", TICKER, "--address", backer["address"]], text=True, timeout=30))
            require(cli_result["height"] >= next_height and cli_result["balance"] == retained["liquid"]
                    and chain.call("chain_getBlockHash", cli_result["height"]) == cli_result["block"],
                    "CLI spendable balance differs from the finalized unstake")
            redemption["cliBalance"] = cli_result
    return dict(genesis=chain.genesis, image=meta["image"], runtime=chain.call("state_getRuntimeVersion", block)["specVersion"],
                ticker=TICKER, netuid=netuid, upstream=work, gradeBinding=binding, hostWalletVersion=version("bittensor-wallet"),
                registrationBurnGrains=10**9, registration=registration, receipts=receipts, owner=operator["address"], staker=backer["address"],
                roles={role: {k: row[k] for k in ("uid", "hotkey", "coldkey", "staking_address")}
                       for role, row in roster.items()},
                payout=dict(height=height, hash=block, parent=parent, through=last["through"], issued=last["issued"],
                            minerAward=mined, grossValidatorDividend=gross, ownerAward=owner,
                            positionDeltas=deltas, positions=positions, backerDeposit=PRINCIPAL, backerWithdrawal=proceeds,
                            redemption=redemption,
                            alphaCustody=custody["subnets"][TICKER], bids=0, asks=0))


def verify_receipt(receipt, wallet=None):
    """Replay the off-chain work and arithmetic. Canonical block checks require the live node."""
    from bittensor_wallet import Keypair
    from stocktensor_v11 import replay, SOURCE

    work, binding = receipt["upstream"], receipt["gradeBinding"]
    miner, validator = (receipt["roles"][role] for role in ("miner", "validator"))
    if receipt["runtime"] >= 32:
        from stocktensor_identity import statement as enrollment_statement, verify as verify_identity
        require(wallet is not None, "the Silt wallet binary is required to replay ML-DSA work signatures")
        transport_keys = {role: work[role + "_hotkey"] for role in ("miner", "validator")}
        expected = enrollment_statement(receipt["genesis"], receipt["netuid"], work["serve"]["block"],
                                        receipt["roles"], transport_keys)
        verify_identity(wallet, expected, work["transportBinding"])
        miner = {**miner, "hotkey": transport_keys["miner"]}
        validator = {**validator, "hotkey": transport_keys["validator"]}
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
    if receipt.get("launch") or receipt["runtime"] >= 28:
        launch = receipt["launch"]
        require(receipt["runtime"] in (28, 33) and launch["genesis"] == receipt["genesis"] == receipt["artifacts"]["genesis"]
                and launch["minimumLaunchValidators"] == len(launch["electedStakeGrains"]) == 4
                and all(stake > 0 for stake in launch["electedStakeGrains"].values())
                and launch["minimumSigners"] == 3 and launch["agreeingNodes"] == 5
                and launch["electionHeight"] < launch["finalMiningHeight"]
                and launch["firstStakingHeight"] == launch["finalMiningHeight"] + 1 < receipt["receipts"]["register"]["height"],
                "expected a common four-validator handoff before subnet registration")
    verify_payout(receipt)
    if "quietSubnet" in receipt:
        from siltapp_subnet_evidence import verify_observations
        verify_observations(receipt)


def verify_payout(receipt):
    """Recompute epoch splits, custody and stake/redemption changes from public observations."""
    payout, txs = receipt["payout"], receipt["receipts"]
    if receipt["runtime"] >= 32:
        reg = receipt["registration"]
        burn = receipt["registrationBurnGrains"]
        require(burn == 10**9 and reg["fee"] > 0 and reg["burnedAfter"] - reg["burnedBefore"] == burn
                and reg["ownerBefore"] - reg["ownerAfter"] == burn + reg["fee"],
                "registration fee and burn do not reconcile")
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
    if receipt["runtime"] >= 28:
        require(redeem and redeem.get("book") == {
                "before": {"bids": 0, "asks": 0}, "after": {"bids": 0, "asks": 0}},
                "expected an empty order book before and after unstaking")
        held = redeem.get("nextBlock")
        require(held and held["height"] == txs["redeem_backer"]["height"] + 1
                and held["liquid"] == redeem["liquidAfter"] and held["staked"] == 0,
                "unstaked alpha did not remain in the free balance")
    if receipt["runtime"] >= 32:
        readback = redeem.get("cliBalance")
        require(readback and readback["height"] >= held["height"] and readback.get("block")
                and readback["balance"] == redeem["liquidAfter"], "CLI free alpha differs from the redeemed position")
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


def run(image, wallet, out, worker, *, funded_runtime=None, explorer=False):
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="silt-external-subnet-") as folder:
        home = Path(folder).resolve() / "chain"
        if funded_runtime is not None:
            from sdk_funded_localnet import launch_funded_localnet
            node = launch_funded_localnet(home, image, Path(wallet).resolve(), expected_version=funded_runtime)
        else:
            node = practice_node(home, image, Path(wallet).resolve())
        with node as (chain, operator, meta):
            if explorer:
                print(f"Disposable explorer observer {chain.endpoint}, genesis {chain.genesis}", flush=True)
            result = exercise(chain, operator, home, meta, worker)
            result["artifacts"] = build_evidence(chain, meta["image"], chain.genesis)
            if funded_runtime is not None:
                result["launch"] = meta["launch"]
            if explorer:
                from siltapp_subnet_evidence import observe
                observe(chain, result, home, meta)
    verify_receipt(result, wallet)
    with Path(out).open("x") as f:
        json.dump(result, f, indent=2, allow_nan=False)
        f.write("\n")
    print("Verified miner, validator, staker and owner earned alpha, and unstaked alpha returned to the staker.", flush=True)


if __name__ == "__main__":
    verification = argparse.ArgumentParser(add_help=False)
    verification.add_argument("--verify-receipt", type=Path)
    receipt_path = verification.parse_known_args()[0].verify_receipt
    archived = receipt_path and "gradeAttestation" not in json.loads(receipt_path.read_bytes())
    if not archived and "--historical-reference" not in sys.argv:
        import runpy
        runpy.run_module("private_worker_payout", run_name="__main__")
        sys.exit(0)
    from stocktensor_v11 import historical_worker
    parser = argparse.ArgumentParser(description="Replay an archived v11 integration or run the explicit historical local reference")
    parser.add_argument("--historical-reference", action="store_true", help="run the original upstream transport in an isolated historical rehearsal")
    parser.add_argument("--verify-receipt", type=Path, help="offline replay of signed forecasts and accounting")
    parser.add_argument("--image", help="local Silt node image")
    parser.add_argument("--four-validator-v28", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--four-validators", action="store_true", help="use the current four-validator localnet")
    parser.add_argument("--explorer", action="store_true", help="also record block-level explorer observations and an idle subnet")
    parser.add_argument("--wallet", type=Path, help="silt-wallet, next to silt-custody")
    parser.add_argument("--output", type=Path, help="new file for the public receipt")
    args = parser.parse_args()
    if args.verify_receipt:
        verify_receipt(json.loads(args.verify_receipt.read_text()), args.wallet or os.environ.get("SILT_WALLET_BIN", "silt-wallet"))
        print("Verified the signed forecast bundle, enrollment, finalized grade binding and payout arithmetic.")
    else:
        require(args.image and args.wallet and args.output, "provide --image, --wallet and --output")
        require(not (args.four_validators and args.four_validator_v28), "choose one localnet profile")
        require(not args.output.exists(), "choose a new output file")
        require(args.wallet.is_file() and args.wallet.with_name("silt-custody").is_file(),
                "build the host wallet and custody binaries first")
        require(not args.explorer or args.four_validators, "explorer evidence needs the four-validator rehearsal")
        run(args.image, args.wallet, args.output, historical_worker,
            funded_runtime=33 if args.four_validators else (28 if args.four_validator_v28 else None),
            explorer=args.explorer)
