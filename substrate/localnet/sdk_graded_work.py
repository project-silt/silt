"""Run a graded vector-work subnet on a new, disposable local Silt Docker chain."""
import argparse
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager

from personal_rehearsal import LAUNCHER, wait_for

ROOT = LAUNCHER.parent
sys.path.insert(0, str(ROOT / "substrate" / "clients"))
from sdk_wallet import Chain, local, require

from graded_epoch import BLOCK_REWARD, TICKER, VALIDATORS, grade_window, parallel, settled_epoch

ASSET = list(TICKER.encode("ascii"))
GRAIN = 10**9
MINERS = ("exact-miner", "partial-miner")
ROLES = ("operator", "owner", *MINERS, *VALIDATORS, "backer", "control")


@contextmanager
def practice_node(home, image, wallet, prepare_genesis=None):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    env = dict(os.environ, SILT_LOCALNET_HOME=str(home), SILT_LOCALNET_PORT=str(port),
               SILT_LOCALNET_IMAGE=image)

    def cli(*args):
        return subprocess.check_output([str(LAUNCHER), *args], env=env, text=True, timeout=180)

    name = cli("container").strip()
    try:
        if prepare_genesis is not None:
            prepare_genesis(home, env)
        cli("up")
        meta = json.loads((home / "localnet.json").read_text())
        chain = Chain(str(wallet), f"http://127.0.0.1:{port}", meta["genesis"])
        ident = json.loads(cli("wallet", "create", "--unencrypted", "--json"))
        cli("mine")
        wait_for(lambda: chain.head(False)[0], lambda n: n >= 4, "mining funds")
        cli("bond", "0.15")
        election = wait_for(lambda: chain.call("silt_electionManifest"), bool, "first election")
        require(len(election["committee"]) == 1 and bytes(election["committee"][0][0]).hex() == ident["account"],
                "one independent chain signer expected")
        cli("validate")
        wait_for(lambda: chain.head()[0], lambda n: n >= 34, "first finalized NPoS blocks")
        print(f"Disposable node {chain.endpoint}, genesis {chain.genesis}, finalized NPoS", flush=True)
        yield chain, ident, meta
    finally:
        label = subprocess.run(["docker", "inspect", "--format",
                                '{{index .Config.Labels "org.silt.personal.home"}}', name],
                               capture_output=True, text=True)
        if label.returncode == 0:
            require(label.stdout.strip() == str(home), "refusing to clean up a different node")
            subprocess.run(["docker", "stop", "--time", "45", name], check=True, stdout=subprocess.DEVNULL)
            subprocess.run(["docker", "rm", name], check=True, stdout=subprocess.DEVNULL)


def prior_unscored_epoch(chain, roles, anchor):
    """Trace the latest completed warm-up payout to the exact finalized block."""
    def epoch(block):
        return chain.query({"SubnetEpoch": {"asset": ASSET}}, block)

    observed = epoch(anchor)["last"]
    require(observed is not None, "missing first permit-setting epoch")
    block = anchor
    while True:
        header = chain.call("chain_getHeader", block)
        parent = header["parentHash"]
        prior = epoch(parent)["last"]
        if prior is None or prior["through"] != observed["through"]:
            break
        block = parent
    def addr(role):
        return list(bytes.fromhex(roles[role]["account"]))
    def stake(at):
        return chain.query({"SubnetPosition": dict(asset=ASSET, holder=addr("backer"),
                                                   validator=addr(VALIDATORS[0]))}, at)["stake"]
    pools = {bytes(who).hex(): (mined, dividend) for who, mined, dividend in observed["payouts"]}
    require(all(not member["weights"] for member in epoch(parent)["members"] if member) and
            all(mined == 0 for mined, _ in pools.values()), "expected a warm-up epoch without scored miners")
    gross = {v: pools[roles[v]["account"]][1] for v in VALIDATORS}
    before, after = stake(parent), stake(block)
    require(observed["issued"] == sum(gross.values()) + observed["owner_reward"] and
            after > before, "warm-up epoch rewards did not reconcile")
    return dict(height=int(header["number"], 16), block=block, parent=parent, through=observed["through"],
                submittedWeights=0, minerGrains=0, scheduledGrains=observed["scheduled"],
                issuedGrains=observed["issued"], ownerGrains=observed["owner_reward"],
                validatorGrossGrains=gross, backerBeforeGrains=before, backerAfterGrains=after,
                backerEarnedGrains=after - before)


def graded_work(chain, operator, meta, home, burn_cycle=False, split_vote=False):
    from sdk_custody import audit

    def cli(role, *args):
        cmd = [sys.executable, str(ROOT / "substrate/clients/siltcli"), "--wallet-bin", chain.wallet,
               "--home", str(home / "wallets"), "--rpc", chain.endpoint, "--genesis", chain.genesis,
               "--json", "--account", role, *args]
        return json.loads(subprocess.check_output(cmd, text=True, timeout=120))

    keys = {"operator": home / "wallets" / "accounts" / "operator" / "wallet.key"}
    identities = {"operator": operator}
    live_roles = ROLES
    if burn_cycle:
        live_roles += ("new-miner",)
    elif split_vote:
        live_roles += ("backer-b",)
    for role in live_roles[1:]:
        keys[role] = home / "wallets" / "accounts" / role / "wallet.key"
        identities[role] = cli(role, "wallet", "create", "--unencrypted")
    roles = {role: {k: ident[k] for k in ("address", "account")} for role, ident in identities.items()}
    require(len({row["account"] for row in roles.values()}) == len(live_roles), "roles must be distinct")

    def account(role):
        return list(bytes.fromhex(roles[role]["account"]))

    def query(which, block, **fields):
        return chain.query({which: dict(asset=ASSET, **fields)}, block)

    def free(role, block):
        return query("Holding", block, account=account(role))["balance"]

    def position(role, validator, block):
        return query("SubnetPosition", block, holder=account(role), validator=account(validator))

    transactions = {}

    def receipt(label, role, result):
        block = result["block"]
        receipt = chain.query({"Receipt": {"tx": list(bytes.fromhex(result["tx_id"]))}}, block)
        require(result["finalized"] and chain.call("chain_getBlockHash", result["height"]) == block and
                receipt == result["receipt"] and receipt["error"] is None and receipt["account"] == account(role),
                f"unconfirmed {label}")
        record = dict(signer=role, height=result["height"], block=block, txId=result["tx_id"],
                      extrinsicHash=result["extrinsic_hash"], feeGrains=receipt["fee"], nonce=receipt["nonce"])
        transactions[label] = record
        return record

    def send(label, role, action):
        return receipt(label, role, chain.send(keys[role], action))

    def paid(label, role, family, call, **fields):
        return send(label, role, {"Paid": {"fee": "Native", "call": {family: {call: fields}}}})

    def subnet(label, role, call, **fields):
        return paid(label, role, "Subnet", call, id=ASSET, **fields)

    def delegate(label, role, call, **fields):
        return paid(label, role, "Delegation", call, asset=ASSET, **fields)

    def epoch(label, role, call, **fields):
        if call == "SetWeights":
            from silt_subnet import BURN_TARGET
            scores = ",".join(f"{'burn' if uid == BURN_TARGET else uid}={weight}" for uid, weight in fields["weights"])
            return receipt(label, role, cli(role, "subnet", "weights", TICKER, scores))
        return paid(label, role, "Epoch", call, asset=ASSET, **fields)

    start_height, start_block = chain.head()
    version = chain.call("state_getRuntimeVersion", start_block)
    supported = (15, 16, 17, 18, 19) if burn_cycle or split_vote else (14, 15, 16, 17, 18, 19)
    require(version["specName"] == "silt-sdk" and version["specVersion"] in supported,
            f"this rehearsal requires Silt runtime {supported}")
    supply = chain.query("Supply", start_block)
    for role in live_roles[1:]:
        require(chain.query({"Account": {"account": account(role)}}, start_block)["free"] == 0, "funded at genesis")
        amount = 2 * GRAIN if role == "owner" else 30_000_000
        send(f"fund {role}", "operator", {"Transfer": {"to": account(role), "amount": amount}})
    print(f"Funded {len(live_roles) - 1} distinct role accounts from the chain signer's earned SILT.", flush=True)

    def dot_rules():
        return dict(admission="Open", policy="Dot", split={"miner": 10000, "owner": 0, "reviewers": 0})

    reg = subnet("register", "owner", "Register", fixed=False, max_burn=supply["next_registration"],
                 lot_size=1, bootstrap_miner=None, rules=dot_rules())
    registration = query("Subnet", reg["block"])["subnet"]
    require(registration["issued"] == 0 and registration["owner"] == account("owner") and
            registration["registration_burn"] == supply["next_registration"], "unexpected subnet genesis")
    # Each miner first earns liquid alpha from an on-chain, objectively checked job.
    # Part of this earned supply then gives the new validator pools their backing.
    seeds = {}
    for number, role in enumerate(MINERS, 1):
        left, right = [number, -2, 3], [2, 1, 4]
        result = sum(a * b for a, b in zip(left, right))
        subnet(f"open seed task {number}", "owner", "Open", version=1, worker=account(role),
               deadline=chain.head()[0] + 32, assignment={"Dot": {"left": left, "right": right}},
               bounty=0, fee_per_vote=0)
        settled = subnet(f"solve seed task {number}", role, "Submit", task=number, output={"Integer": result})
        require(free(role, settled["block"]) == BLOCK_REWARD and
                query("Subnet", settled["block"])["subnet"]["issued"] == number * BLOCK_REWARD,
                "did not earn the seed alpha through work")
        seeds[role] = dict(left=left, right=right, answer=result, payoutGrains=BLOCK_REWARD)

    second_backer = "backer-b" if split_vote else VALIDATORS[1]
    seed_transfers = [(MINERS[0], "backer", 100_000_000), (MINERS[1], second_backer, 100_000_000),
                      (MINERS[1], "control", 20_000_000)]
    for source, dest, amount in seed_transfers:
        subnet(f"seed {dest}", source, "Transfer", to=account(dest), amount=amount)
    take = 6553  # 10% requested, encoded as floor(65535 * 0.10) by siltcli.
    parallel(VALIDATORS, lambda role: delegate(f"commission {role}", role, "SetCommission", take=take))
    for source, validator in [("backer", VALIDATORS[0]), (second_backer, VALIDATORS[1])]:
        staked = delegate(f"stake {source}", source, "Stake", validator=account(validator), amount=100_000_000)
        require(position(source, validator, staked["block"])["stake"] == 100_000_000, "incorrect seed delegation")

    tempo = 8
    config = dict(mode="Yuma", tempo=tempo, permits=2, activity_cutoff=tempo * 2,
                  bonds_moving_average=0, kappa=32767, bonds_penalty=65535)
    split = {"miner": 4100, "reviewers": 4100, "owner": 1800}
    edited = subnet("enable Yuma", "owner", "Edit", version=1,
                    rules=dict(admission="Open", policy={"Epoch": {"config": config}}, split=split))
    confirmed_net = query("Subnet", edited["block"])["subnet"]
    require(confirmed_net["rules"]["policy"]["Epoch"]["config"] == config, "owner policy mismatch")
    if split_vote:
        # Fix UID order to make cumulative grain rounding reproducible.
        for role in (*VALIDATORS, *MINERS):
            epoch(f"enroll {role}", role, "Enroll")
    else:
        parallel((*VALIDATORS, *MINERS), lambda role: epoch(f"enroll {role}", role, "Enroll"))

    def roster():
        height, block = chain.head()
        state = query("SubnetEpoch", block)
        members = {bytes(m["account"]).hex(): (uid, m["permitted"]) for uid, m in enumerate(state["members"]) if m}
        if not all(members.get(roles[v]["account"], (None, False))[1] for v in VALIDATORS):
            return None
        # Select a full window with time for the off-chain work before the chain closes it.
        if height > state["through"] + 1:
            return None
        return height, block, state["through"] + tempo, members

    window = wait_for(roster, bool, "two funded Yuma scoring permits")
    height, anchor, deadline, members = window
    print(f"Both subnet validators hold scoring permits at block {height}.", flush=True)
    if split_vote:
        from vector_split_rehearsal import split_cases
        warmup = prior_unscored_epoch(chain, roles, anchor)
        cases = split_cases(chain, roles, keys, tempo, window, roster, epoch, delegate, query)
        return dict(scope="One signer on one disposable local Docker node", ticker=TICKER, mode="Yuma",
                    genesis=chain.genesis, image=meta["image"], specVersion=version["specVersion"],
                    startHeight=start_height, grainScale=GRAIN, blockRewardGrains=BLOCK_REWARD,
                    roles=roles, config=config, splitBps=split, seedTasks=seeds, warmup=warmup,
                    registrationBurnGrains=registration["registration_burn"], transactions=transactions, cases=cases)
    strategies = dict(zip(MINERS, ("exact", "positive-only")))
    task, submissions, grades, vote_rows = grade_window(chain, roles, keys, strategies, window, epoch, query, "weights")
    print("Owner task, both answers and independent grades verified. Both weight rows finalized.", flush=True)
    block, parent, header, last = settled_epoch(chain, query, deadline)
    h = int(header["number"], 16)
    subsidies = {bytes(who).hex(): (mined, gross) for who, mined, gross in last["payouts"]}
    scheduled = tempo * BLOCK_REWARD
    issued = query("Subnet", block)["subnet"]["issued"] - query("Subnet", parent)["subnet"]["issued"]
    require(last["scheduled"] == last["issued"] == issued == scheduled and
            last["owner_reward"] + sum(m + d for m, d in subsidies.values()) == issued, "alpha budget failed")
    require(set(subsidies) == {roles[r]["account"] for r in (*MINERS, *VALIDATORS)}, "unexpected epoch roster")
    miners = {}
    for role in MINERS:
        reward, dividend = subsidies[roles[role]["account"]]
        before, after = (position(role, role, b)["stake"] for b in (parent, block))
        require(dividend == 0 and after - before == reward > 0 and free(role, block) == free(role, parent),
                "miner's default self-stake did not receive the award")
        miners[role] = dict(minedGrains=reward, beforeGrains=before, afterGrains=after)
    miner_total = sum(m["minedGrains"] for m in miners.values())
    require(miner_total == issued * 41 // 100, "miner allocation mismatch")
    normalized = dict(vote_rows[VALIDATORS[0]]["normalized"])
    for role in MINERS:
        uid = members[roles[role]["account"]][0]
        expected = miner_total * normalized[uid] // sum(normalized.values())
        # Each Yuma integer apportionment floors a cumulative UID prefix. Here
        # both validators sent identical rows, so at most one grain shifts.
        require(abs(miners[role]["minedGrains"] - expected) <= 1,
                "miner income differs from the finalized relative grades")

    def validator_pools(b):
        page = query("SubnetValidators", b, after=None, limit=32)
        return {bytes(who).hex(): (pool, take_at) for (who, pool), take_at in zip(page["entries"], page["epoch_takes"])}

    previous, current = validator_pools(parent), validator_pools(block)
    validators = {}
    for role in VALIDATORS:
        raw = roles[role]["account"]
        mined, gross = subsidies[raw]
        old, effective = previous[raw]
        new, _ = current[raw]
        commission = new["commission_earned"] - old["commission_earned"]
        require(not mined and effective == take and
                commission == (gross * ((take << 32) // 65535)) >> 32 and
                new["stake"] - old["stake"] == gross > 0, "validator gross or commission mismatch")
        validators[role] = dict(grossDividendGrains=gross, commissionGrains=commission,
                                netDividendGrains=gross - commission)
    require(sum(v["grossDividendGrains"] for v in validators.values()) == issued * 41 // 100,
            "validator allocation mismatch")
    owner_delta = free("owner", block) - free("owner", parent)
    require(owner_delta == last["owner_reward"] == issued * 18 // 100, "owner allocation mismatch")
    before, after = (position("backer", VALIDATORS[0], b) for b in (parent, block))
    earned = after["stake"] - before["stake"]
    require(after["shares"] == before["shares"] and
            int(after["earned"]) - int(before["earned"]) == earned > 0 and
            free("backer", block) == free("backer", parent) == 0, "backer got no compounded share")
    require(free("control", block) == free("control", parent) == 20_000_000 and
            all(position("control", v, b)["stake"] == 0 for v in VALIDATORS for b in [parent, block]),
            "unstaked control should have no dividend")
    for role in live_roles[1:]:
        old_native, new_native = (chain.query({"Account": {"account": account(role)}}, b)["free"]
                                  for b in (parent, block))
        require(old_native == new_native, f"unexpected SILT change for {role} at graded settlement")
    custody = audit(chain.endpoint, str(Path(chain.wallet).with_name("silt-custody")), h)
    require(custody["block"] == block and custody["subnets"][TICKER]["issued"] ==
            query("Subnet", block)["subnet"]["issued"], "independent custody scan mismatch")
    payout = dict(height=h, block=block, parent=parent, stateRoot=header["stateRoot"], through=deadline,
                  tempo=tempo, scheduledGrains=scheduled, issuedGrains=issued, ownerGrains=owner_delta,
                  miners=miners, validators=validators, backer=dict(validator=VALIDATORS[0], principalGrains=100_000_000,
                      beforeGrains=before["stake"], afterGrains=after["stake"], earnedGrains=earned,
                      shares=before["shares"]), control=dict(liquidGrains=20_000_000, earnedGrains=0))
    extra = {}
    if burn_cycle:
        from vector_burn_rehearsal import rehearse_burn
        extra["burnCycle"] = rehearse_burn(chain, roles, keys, tempo, block, roster, epoch, query)
    withdrawn = delegate("redeem backer", "backer", "Withdraw", validator=account(VALIDATORS[0]), amount=None)
    b = withdrawn["block"]
    p = chain.call("chain_getHeader", b)["parentHash"]
    redeemed = free("backer", b) - free("backer", p)
    require(redeemed == position("backer", VALIDATORS[0], p)["stake"] > 100_000_000 and
            position("backer", VALIDATORS[0], b)["stake"] == 0, "backer redemption failed")
    print(f"Finalized block {h} issued {issued:,} VECTOR grains. Backer earned {earned:,} grains in this epoch.", flush=True)
    return dict(scope="One signer on one disposable local Docker node", ticker=TICKER, mode="Yuma",
                genesis=chain.genesis, image=meta["image"], specVersion=version["specVersion"],
                startHeight=start_height, grainScale=GRAIN, blockRewardGrains=BLOCK_REWARD, roles=roles,
                registrationBurnGrains=registration["registration_burn"], seedTasks=seeds, splitBps=split,
                warmup=prior_unscored_epoch(chain, roles, anchor),
                task=task, submissions=submissions, grades=grades, weights=vote_rows,
                transactions=transactions, payout=payout, custody=custody,
                redemption=dict(grains=redeemed, block=b, height=withdrawn["height"]), **extra)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    scenarios = parser.add_mutually_exclusive_group()
    scenarios.add_argument("--burn-cycle", action="store_true", help="follow the scored epoch with burn weights and resumed grading on v15")
    scenarios.add_argument("--split-vote", action="store_true", help="compare two disagreeing validators at 50:50, 60:40 and 40:60 backing on v15")
    parser.add_argument("--image", help="Docker image for the practice node")
    parser.add_argument("--wallet", type=Path, default=ROOT / ".runs/siltcli/bin/silt-wallet",
                        help="host silt-wallet executable with silt-custody in the same directory")
    parser.add_argument("--output", type=Path, required=True, help="new, public JSON evidence path")
    parser.add_argument("--hold-seconds", type=int, choices=range(0, 3601), metavar="0-3600", default=0,
                        help="keep the disposable node running after writing the receipt for interactive inspection")
    args = parser.parse_args()
    require(not args.output.exists(), "choose a new receipt path")
    wallet = args.wallet.resolve()
    require(wallet.is_file() and wallet.with_name("silt-custody").is_file(), "build the two host wallet binaries first")
    v15 = args.burn_cycle or args.split_vote
    if v15:
        try:
            local(wallet, "query-encode", data={"SubnetBurn": {"asset": ASSET}})
            require("SiltSubnets.Burned" in local(wallet.with_name("silt-custody"), "prefixes"),
                    "the custody decoder lacks alpha burns")
        except ValueError as error:
            parser.error(f"the selected scenario requires v15 host wallet and custody binaries: {error}")
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="silt-graded-work-") as directory:
        home = Path(directory).resolve() / "chain"
        image = args.image or ("silt-sdk:vector-burn-v15" if v15 else "silt-sdk:active-signing-v14")
        with practice_node(home, image, wallet) as (chain, ident, meta):
            report = graded_work(chain, ident, meta, home, burn_cycle=args.burn_cycle, split_vote=args.split_vote)
            with args.output.open("x") as out:
                json.dump(report, out, indent=2)
                out.write("\n")
            if args.hold_seconds:
                print(f"Inspect {chain.endpoint}, genesis {chain.genesis}, for up to {args.hold_seconds}s.", flush=True)
                for role, identity in report["roles"].items():
                    print(f"  {role}: {identity['address']}", flush=True)
                try:
                    time.sleep(args.hold_seconds)
                except KeyboardInterrupt:
                    pass


if __name__ == "__main__":
    main()
