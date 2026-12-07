"""Exercise Bittensor wallet, Axon, Dendrite and weight submission on a disposable Silt chain."""

import argparse
import asyncio
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from sdk_graded_work import ROOT, practice_node
from personal_rehearsal import wait_for
from sdk_custody import audit
from sdk_wallet import require
from silt_subtensor import SiltSubtensor, subnet_graph


def demo_wallet(name, root):
    from bittensor_wallet import Keypair, Wallet

    wallet = Wallet(name=name, hotkey="work", path=str(root))
    cold, hot = (Keypair.create_from_mnemonic(Keypair.generate_mnemonic()) for _ in range(2))
    wallet.set_coldkey(cold, encrypt=False)
    wallet.set_coldkeypub(Keypair(ss58_address=cold.ss58_address), encrypt=False)
    wallet.set_hotkey(hot, encrypt=False)
    return wallet


def brief(receipt):
    return {k: receipt[k] for k in ("height", "block", "tx_id", "extrinsic_hash")}


async def back_grader(chain, netuid, miner, validator, own_staking_address, other_staking_address, qty, height):
    from silt_async_subtensor import AsyncSiltSubtensor

    async with AsyncSiltSubtensor(chain.endpoint, chain.genesis, chain.wallet) as connection:
        graph = await connection.metagraph(netuid, lite=False, block=height)
        uid = graph.hotkeys.index(miner.hotkey.ss58_address)
        grader = graph.hotkeys.index(validator.hotkey.ss58_address)
        require(graph.W[grader, uid] == 1, "async client could not replay the finalized grade")
        redeemed = await connection.unstake_alpha(miner, netuid, own_staking_address, qty)
        backed = await connection.stake_alpha(miner, netuid, other_staking_address, qty)
        position = await connection.get_stake(
            miner.coldkeypub.ss58_address, validator.hotkey.ss58_address, netuid, backed["height"]
        )
        require(position.rao >= qty - 1, "backer's Bittensor-style position read disagrees with deposit")

        async def earned_dividend():
            target = backed["height"] + 1
            while await connection.wait_for_block(target):
                position = await connection.get_stake(
                    miner.coldkeypub.ss58_address, validator.hotkey.ss58_address, netuid, block=target
                )
                if position.rao > qty:
                    return target, position.rao
                target += 1
            raise RuntimeError("finality stopped before the backer earned a dividend")

        earned_at, claim = await asyncio.wait_for(earned_dividend(), timeout=150)
        withdrawn = await connection.unstake_alpha(miner, netuid, other_staking_address)
        await graph.sync(block=withdrawn["height"])
        require(int(graph.block) == withdrawn["height"], "async metagraph did not refresh")
        return redeemed, backed, earned_at, claim, withdrawn


def exercise(chain, operator, meta, home):
    from importlib.metadata import version

    owner = home / "wallets/accounts/operator/wallet.key"
    # This v16 interoperability rehearsal deliberately exercises upstream sr25519 Dendrite.
    transport = SiltSubtensor(chain.endpoint, chain.genesis, chain.wallet, allow_legacy_plaintext_axons=True)
    asset = list(b"VECTOR")
    wallets = {n: demo_wallet(n, home / "bittensor") for n in ("miner", "validator")}

    def cli(*args):
        return json.loads(
            subprocess.check_output(
                [
                    sys.executable,
                    str(ROOT / "substrate/clients/siltcli"),
                    "--home",
                    str(home / "wallets"),
                    "--rpc",
                    chain.endpoint,
                    "--genesis",
                    chain.genesis,
                    "--wallet-bin",
                    chain.wallet,
                    "--json",
                    *args,
                ],
                text=True,
                timeout=120,
            )
        )

    def q(name, h, **kw):
        return chain.query({name: dict(asset=asset, **kw)}, h)

    for wallet in wallets.values():
        for pub in (wallet.coldkeypub.ss58_address, wallet.hotkey.ss58_address):
            dest = chain.account("bittensor:" + pub)
            chain.send(owner, {"Transfer": dict(to=dest, amount=40_000_000)})
    reg = cli(
        "subnets",
        "create",
        "VECTOR",
        "--tempo",
        "10",
        "--permits",
        "2",
        "--lot-grains",
        "1000",
        "--max-burn",
        "1",
    )
    netuid = q("Netuid", reg["block"])
    require(
        netuid == 1 and q("Subnet", reg["block"])["subnet"]["registration_burn"] == 10**9,
        "registration mismatch",
    )
    roles = {}
    for name, wallet in wallets.items():
        r = transport.register(wallet, netuid)
        uid = transport.get_uid_for_hotkey_on_subnet(wallet.hotkey.ss58_address, netuid)
        require(
            uid is not None and transport.register(wallet, netuid).receipt is None,
            "registration was not idempotent",
        )
        roles[name] = dict(
            hotkey=wallet.hotkey.ss58_address,
            coldkey=wallet.coldkeypub.ss58_address,
            uid=uid,
            registration=brief(r.receipt),
        )
    print("Stock Bittensor coldkeys and hotkeys enrolled on VECTOR", flush=True)

    def current():
        return cli("subnets", "metagraph", "--netuid", str(netuid))

    def ready(g):
        return (
            all(r["validator_permit"] and r["stake_grains"] > 0 for r in g["neurons"])
            and len(g["neurons"]) == 2
        )

    elected = wait_for(current, ready, "both alpha-backed participants active")
    from compat_axon import run_axon_work

    work = run_axon_work(transport, netuid, wallets["miner"], wallets["validator"])
    grade = work["weights"]

    def paid():
        height, b = chain.head()
        last = q("SubnetEpoch", b)["last"]
        return (height, b, last) if last and last["through"] > grade["height"] else None

    _, settled, epoch = wait_for(paid, bool, "the signed work payout")
    h = int(chain.call("chain_getHeader", settled)["number"], 16)
    while (
        q("SubnetEpoch", chain.call("chain_getHeader", settled)["parentHash"])["last"]["through"]
        == epoch["through"]
    ):
        settled = chain.call("chain_getHeader", settled)["parentHash"]
        h -= 1
    parent = chain.call("chain_getHeader", settled)["parentHash"]
    g = subnet_graph(chain, netuid, h, settled)
    public = transport.metagraph(netuid, block=h)
    by_name = {n: next(r for r in g["neurons"] if r["hotkey"] == roles[n]["hotkey"]) for n in roles}
    require(
        by_name["miner"]["miner_grains"] > 0 and by_name["validator"]["dividend_grains"] > 0,
        "work or grading unpaid",
    )
    subnet_owner = q("Subnet", settled)["subnet"]["owner"]
    owner_credit = (
        q("Holding", settled, account=subnet_owner)["balance"]
        - q("Holding", parent, account=subnet_owner)["balance"]
    )
    require(owner_credit == 450_000_000, "the owner did not receive 18% of the ten-block epoch")
    for n, row in by_name.items():
        uid = row["uid"]
        require(
            public.E[uid] > 0
            and public.Tv[uid] >= 0
            and int(public.payout_grains[uid]) == row["miner_grains"] + row["dividend_grains"],
            "metagraph diagnostics or gross payout disagree with the finalized epoch",
        )
        holder = chain.account("bittensor:" + roles[n]["coldkey"])
        hot = chain.account("bittensor:" + roles[n]["hotkey"])
        if chain.call("state_getRuntimeVersion", settled)["specVersion"] >= 17:
            cold_income = q("MinerEpochIncome", settled, account=holder)["miner_income"]
            hot_income = q("MinerEpochIncome", settled, account=hot)["miner_income"]
            require(cold_income == row["miner_grains"] and hot_income == 0,
                    "wallet mining income differs from the coldkey's on-chain award")
            roles[n]["walletMinerIncomeGrains"] = cold_income
        fields = dict(validator=chain.account(row["staking_address"]))
        stake_before = q("SubnetPosition", parent, holder=holder, **fields)["stake"]
        stake_after = q("SubnetPosition", settled, holder=holder, **fields)["stake"]
        require(
            stake_after > stake_before and q("SubnetPosition", settled, holder=hot, **fields)["stake"] == 0,
            "coldkey must own the proceeds from the work key",
        )
        roles[n].update(
            stakingAddress=row["staking_address"],
            before=stake_before,
            after=stake_after,
            minerGrains=row["miner_grains"],
            dividendGrains=row["dividend_grains"],
            metagraphEmission=float(public.E[uid]),
            validatorTrust=float(public.Tv[uid]),
        )
    funds = audit(chain.endpoint, str(Path(chain.wallet).with_name("silt-custody")), h)
    require(funds["block"] == settled, "custody checked different block")
    print(f"Paid miner and validator at {h}; querying alpha custody", flush=True)
    from compat_manual_reveal import exercise_commit_reveal

    revealed = exercise_commit_reveal(
        chain, owner, transport, netuid, wallets["validator"], roles["miner"]["uid"]
    )
    from silt_reads import SiltReads

    snapshot = SiltReads(transport, block=revealed["reveal"]["height"])
    enrolled = roles["validator"]
    address = enrolled["hotkey"]
    require(
        snapshot.block_hash == revealed["reveal"]["block"]
        and snapshot.neurons.uid(hotkey_ss58=address, netuid=netuid) == enrolled["uid"]
        and snapshot.read("uid", hotkey_ss58=address, netuid=netuid) == enrolled["uid"]
        and snapshot.neurons.netuids_for_hotkey(hotkey_ss58=address) == [netuid]
        and snapshot.subnets.commit_reveal_enabled(netuid=netuid)
        and snapshot.hyperparameters.reveal_period(netuid=netuid) == 1,
        "named subnet reads disagree with the signed reveal",
    )
    scoped_stake = snapshot.staking.get(coldkey_ss58=enrolled["coldkey"], hotkey_ss58=address, netuid=netuid)
    at_reveal = q(
        "SubnetPosition",
        snapshot.block_hash,
        holder=chain.account("bittensor:" + enrolled["coldkey"]),
        validator=chain.account(enrolled["stakingAddress"]),
    )
    require(scoped_stake.rao == at_reveal["stake"], "named stake query differs from custody")
    # The miner can move its own earnings to the grading validator without any market orders.
    qty = 10_000_000
    miner = wallets["miner"]
    redeemed, backed, earned_at, claim, withdrawn = asyncio.run(
        back_grader(
            chain,
            netuid,
            miner,
            wallets["validator"],
            by_name["miner"]["staking_address"],
            by_name["validator"]["staking_address"],
            qty,
            h,
        )
    )
    holder = chain.account(by_name["miner"]["custody_address"])
    pool = chain.account(by_name["validator"]["staking_address"])
    pos = q("SubnetPosition", backed["block"], holder=holder, validator=pool)
    require(
        pos["stake"] >= qty - 1 and int(pos["deposited"]) == qty,
        "alpha stake did not reach the selected validator",
    )
    require(
        q("SubnetPosition", withdrawn["block"], holder=holder, validator=pool)["stake"] == 0, "full exit failed"
    )
    after = chain.call("chain_getHeader", withdrawn["block"])["parentHash"]
    before_free = q("Holding", after, account=holder)["balance"]
    after_free = q("Holding", withdrawn["block"], account=holder)["balance"]
    require(after_free - before_free >= claim > qty, "withdrawn alpha and dividend missing from wallet")
    end_funds = audit(chain.endpoint, str(Path(chain.wallet).with_name("silt-custody")), withdrawn["height"])
    require(end_funds["block"] == withdrawn["block"], "final stake audit read a different block")
    return dict(
        genesis=chain.genesis,
        image=meta["image"],
        runtime=chain.call("state_getRuntimeVersion", settled)["specVersion"],
        bittensor=version("bittensor"),
        bittensorWallet=version("bittensor-wallet"),
        netuid=netuid,
        registration=brief(reg),
        roles=roles,
        work=work,
        paidBlock=dict(height=h, hash=settled, parent=parent),
        ownerGrains=owner_credit,
        custody=funds["subnets"]["VECTOR"],
        initialPermitsAt=elected["block"],
        commitReveal=revealed,
        namedReads=dict(
            block=snapshot.block_hash, validatorUid=enrolled["uid"], validatorStakeGrains=scoped_stake.rao
        ),
        alphaStaking=dict(
            redeemMinerReward=brief(redeemed),
            stake=brief(backed),
            withdraw=brief(withdrawn),
            depositGrains=qty,
            redeemableAtDeposit=pos["stake"],
            earnedAtHeight=earned_at,
            redeemableAfterDividend=claim,
            redeemableBeforeExit=q("SubnetPosition", after, holder=holder, validator=pool)["stake"],
            withdrawnGrains=after_free - before_free,
            custody=end_funds["subnets"]["VECTOR"],
        ),
    )


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--image", default="silt-sdk:subnet-compat-v16")
    p.add_argument("--wallet", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    args = p.parse_args()
    require(not args.output.exists(), "choose a new receipt path")
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="silt-subnet-compat-") as directory:
        home = Path(directory).resolve() / "chain"
        with practice_node(home, args.image, args.wallet.resolve()) as (chain, operator, meta):
            report = exercise(chain, operator, meta, home)
            with args.output.open("x") as f:
                json.dump(report, f, indent=2)
                f.write("\n")
            print(f"Confirmed and saved {args.output}", flush=True)


if __name__ == "__main__":
    main()
