"""Practice subnet, run by silt-testnet-demo inside its network's persistent Docker volumes."""

import fcntl
import json
import os
from pathlib import Path
import sys
import time

sys.path.insert(0, "/opt/silt/substrate/clients")
from sdk_wallet import Chain, local, require

GRAIN = 1_000_000_000
ASSET = list(b"GAMMA")
WALLET = "silt-wallet"
ROOT = Path("/silt/gamma-demo")
ROLES = ("owner", "miner", "grader", "backer", "trader")


def save(path, data):
    tmp = path.with_suffix(".new")
    with tmp.open("w") as out:
        json.dump(data, out, indent=2)
        out.write("\n")
        out.flush()
        os.fsync(out.fileno())
    tmp.replace(path)
    fd = os.open(path.parent, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def wallets(create):
    rows = {}
    for name in ROLES:
        key = ROOT / (name + ".key")
        if create and not key.exists():
            local(WALLET, "keygen", key)
        identity = local(WALLET, "address", key)
        rows[name] = dict(account=identity["account"], address=identity["address"])
    return rows


class Demo:
    def __init__(self, chain):
        self.chain = chain
        self.path = ROOT / "transactions.json"
        self.journal = (
            json.loads(self.path.read_text())
            if self.path.exists()
            else dict(genesis=chain.genesis, steps={})
        )
        require(self.journal["genesis"] == chain.genesis, "demo volume belongs to another chain")
        self.steps = self.journal["steps"]

    def tx(self, label, key, action):
        entry = self.steps.get(label)
        if entry and "receipt" in entry:
            return entry["receipt"]
        if not entry:
            preview = self.chain.prepare(key, action)
            signed = local(
                WALLET,
                "sign",
                key,
                data=dict(genesis=self.chain.genesis, nonce=preview["nonce"], action=action),
            )
            entry = dict(signed=signed, since=preview["height"], parent=preview["block"], action=action)
            self.steps[label] = entry
            save(self.path, self.journal)
        else:
            require(entry["action"] == action, f"{label}: existing transaction has different terms")
        signed = entry["signed"]
        actor = list(bytes.fromhex(signed["account"].removeprefix("0x")))
        if self.chain.query({"Account": {"account": actor}})["nonce"] == signed["nonce"]:
            try:
                self.chain.submit(signed)
            except ValueError as exc:
                if "already imported" not in str(exc).lower():
                    raise
        result = self.chain.wait(signed, entry["since"], True, entry["parent"])
        receipt = result["receipt"]
        require(
            receipt and receipt["nonce"] == signed["nonce"] and receipt["account"] == actor,
            "observer found a different transaction",
        )
        require(receipt["error"] is None, f"{label}: {bytes(receipt['error'] or []).decode()}")
        entry["receipt"] = dict(
            height=result["height"],
            block=result["block"],
            txId=signed["tx_id"],
            feeGrains=receipt["fee"],
            nonce=receipt["nonce"],
        )
        save(self.path, self.journal)
        print(f"{label}: finalized at {result['height']}", file=sys.stderr, flush=True)
        return entry["receipt"]

    def query(self, which, block=None, **fields):
        return self.chain.query({which: dict(asset=ASSET, **fields)}, block)


def wait_finalized(chain, since, read, label):
    """Inspect each finalized block in order so the evidence also survives a rerun."""
    end = time.monotonic() + 240
    while time.monotonic() < end:
        height, _ = chain.head()
        while since <= height:
            block = chain.call("chain_getBlockHash", since)
            result = read(block)
            if result:
                return since, block, result
            since += 1
        time.sleep(1)
    raise TimeoutError(label)


def exercise(demo, target):
    chain = demo.chain
    report_path = ROOT / "complete.json"
    if report_path.exists():
        report = json.loads(report_path.read_text())
        require(report["genesis"] == chain.genesis, "snapshot belongs to another chain")
        return report
    accounts = wallets(False)
    ids = {name: list(bytes.fromhex(row["account"])) for name, row in accounts.items()}
    keys = {name: ROOT / (name + ".key") for name in ROLES}

    def tx(label, role, action):
        return demo.tx(label, keys[role], action)

    def paid(label, role, family, call, **fields):
        return tx(label, role, {"Paid": dict(fee="Native", call={family: {call: fields}})})

    def subnet(label, role, call, **fields):
        return paid(label, role, "Subnet", call, id=ASSET, **fields)

    def epoch(label, role, call, **fields):
        return paid(label, role, "Epoch", call, asset=ASSET, **fields)

    def holding(role, block):
        return demo.query("Holding", block, account=ids[role])["balance"]

    def alpha_stake(block):
        return demo.query("SubnetPosition", block, holder=ids["backer"], validator=ids["grader"])[
            "stake"
        ]

    # Each wallet has ordinary spendable SILT for its own fees. No genesis endowment.
    for role, amount in [
        ("miner", 35_000_000),
        ("grader", 20_000_000),
        ("backer", 90_000_000),
        ("trader", 70_000_000),
    ]:
        tx("fund " + role, "owner", {"Transfer": dict(to=ids[role], amount=amount)})
    rules = dict(admission="Open", policy="Dot", split=dict(miner=10000, reviewers=0, owner=0))
    reg = subnet(
        "register GAMMA",
        "owner",
        "Register",
        fixed=False,
        max_burn=GRAIN,
        lot_size=1000,
        bootstrap_miner=None,
        rules=rules,
    )
    net = demo.query("Subnet", reg["block"])["subnet"]
    require(net["owner"] == ids["owner"] and net["issued"] == 0, "unexpected GAMMA genesis")
    vectors = dict(left=[2, -1, 3], right=[4, 5, 2])
    opened = subnet(
        "assign dot product",
        "owner",
        "Open",
        version=1,
        worker=ids["miner"],
        deadline=reg["height"] + 4090,
        assignment={"Dot": vectors},
        bounty=0,
        fee_per_vote=0,
    )
    task = demo.query("Subnet", opened["block"])["subnet"]["active"]
    problem = task["assignment"]["Dot"]
    answer = sum(a * b for a, b in zip(problem["left"], problem["right"]))
    solved = subnet("solve dot product", "miner", "Submit", task=task["id"], output={"Integer": answer})
    solution = demo.query("Subnet", solved["block"])["subnet"]["last"]
    require(
        solution["result"] == {"Integer": 9}
        and solution["miner_reward"] == 250_000_000
        and holding("miner", solved["block"]) == solution["miner_reward"],
        "unverified seed work or miner earnings",
    )
    subnet("share earned GAMMA", "miner", "Transfer", to=ids["backer"], amount=50_000_000)
    paid("publish grader commission", "grader", "Delegation", "SetCommission", asset=ASSET, take=6553)
    locked = paid(
        "back subnet grader",
        "backer",
        "Delegation",
        "Stake",
        asset=ASSET,
        validator=ids["grader"],
        amount=50_000_000,
    )
    require(alpha_stake(locked["block"]) == 50_000_000, "incorrect initial alpha stake")
    config = dict(
        mode="Yuma",
        tempo=8,
        permits=1,
        activity_cutoff=32,
        bonds_moving_average=0,
        kappa=32767,
        bonds_penalty=65535,
    )
    rules = dict(
        admission="Open",
        policy={"Epoch": {"config": config}},
        split=dict(miner=4100, reviewers=4100, owner=1800),
    )
    subnet("enable Yuma", "owner", "Edit", version=1, rules=rules)
    epoch("enroll grader", "grader", "Enroll")
    enrolled = epoch("enroll miner", "miner", "Enroll")

    def permitted(block):
        rows = demo.query("SubnetEpoch", block)["members"]
        if any(member and member["account"] == ids["grader"] and member["permitted"] for member in rows):
            return next(
                (
                    {"uid": uid}
                    for uid, member in enumerate(rows)
                    if member and member["account"] == ids["miner"]
                ),
                None,
            )

    _, _, roster = wait_finalized(
        chain, enrolled["height"], permitted, "grader did not receive a permit"
    )
    # The grader independently checks the worker's finalized output from the original assigned inputs.
    correct = solution["result"]["Integer"] == sum(
        problem["left"][i] * v for i, v in enumerate(problem["right"])
    )
    require(correct, "grader rejected task solution")
    score = epoch("grade miner", "grader", "SetWeights", weights=[[roster["uid"], 65535]])

    def rewarded(block):
        last = demo.query("SubnetEpoch", block)["last"]
        if last and any(who == ids["miner"] and amount > 0 for who, amount, _ in last["payouts"]):
            return last

    height, block, last = wait_finalized(chain, score["height"], rewarded, "no scored miner payout")
    parent = chain.call("chain_getHeader", block)["parentHash"]
    payouts = {bytes(who).hex(): (miner, validator) for who, miner, validator in last["payouts"]}
    miner_reward = payouts[accounts["miner"]["account"]][0]
    validator_reward = payouts[accounts["grader"]["account"]][1]
    delta = alpha_stake(block) - alpha_stake(parent)
    require(
        miner_reward + validator_reward + last["owner_reward"] == last["issued"]
        and delta > 0
        and validator_reward > 0,
        "Yuma shares or staking rewards differ",
    )

    def place(label, role, side, price):
        return paid(
            label, role, "Market", "Place", asset=ASSET, side=side, price=price, quantity=40_000_000
        )

    for index, price in enumerate((90, 80)):
        place("bid " + str(index + 1), "trader", "Buy", price)
    for index, price in enumerate((110, 120)):
        place("ask " + str(index + 1), "miner", "Sell", price)
    purchase = paid(
        "buy GAMMA from miner",
        "backer",
        "Market",
        "Immediate",
        asset=ASSET,
        side="Buy",
        price=110,
        quantity=10_000_000,
        min_fill=10_000_000,
    )
    before = chain.call("chain_getHeader", purchase["block"])["parentHash"]
    bought = holding("backer", purchase["block"]) - holding("backer", before)
    require(bought == 10_000_000, "buyer did not receive the agreed GAMMA amount")

    def spendable(role, block):
        return chain.query({"Account": {"account": ids[role]}}, block)["free"]

    proceeds = spendable("miner", purchase["block"]) - spendable("miner", before)
    buyer_debit = spendable("backer", before) - spendable("backer", purchase["block"])
    require(
        proceeds == bought // 1000 * 110 and buyer_debit == proceeds + purchase["feeGrains"],
        "finalized SILT balances differ from the filled price and network fee",
    )
    book = demo.query("Book", purchase["block"])
    require(
        all(
            any(o["price"] == p and o["remaining"] == q and o["owner"] == ids[role] for o in book[side])
            for side, p, q, role in [
                ("bids", 90, 40_000_000, "trader"),
                ("bids", 80, 40_000_000, "trader"),
                ("asks", 110, 30_000_000, "miner"),
                ("asks", 120, 40_000_000, "miner"),
            ]
        ),
        "unexpected remaining book",
    )
    nomination = tx(
        "nominate chain validator",
        "backer",
        {"Nominate": dict(amount=50_000_000, targets=[chain.account(target)])},
    )

    def credited(block):
        credits = chain.call(
            "state_call", "SiltApi_staking_reward", "0x" + accounts["backer"]["account"], block
        )
        wire = bytes.fromhex(credits.removeprefix("0x"))
        require(len(wire) == 8, "invalid staking credit")
        return int.from_bytes(wire, "little")

    reward_height, reward_block, credit = wait_finalized(
        chain, nomination["height"], credited, "no chain nominator credit"
    )
    staked = chain.query({"Account": {"account": ids["backer"]}}, reward_block)["stake"]
    require(staked["nomination"] == [50_000_000, [chain.account(target)]], "unexpected nomination")
    report = dict(
        genesis=chain.genesis,
        network="private five-node Docker testnet",
        roles=accounts,
        registrationBurnGrains=net["registration_burn"],
        task=dict(inputs=problem, answer=answer, earnedGrains=solution["miner_reward"]),
        yuma=dict(
            height=height,
            block=block,
            scheduledGrains=last["scheduled"],
            issuedGrains=last["issued"],
            minerGrains=miner_reward,
            validatorGrossGrains=validator_reward,
            ownerGrains=last["owner_reward"],
            backerDividendGrains=delta,
        ),
        market=dict(
            height=purchase["height"],
            block=purchase["block"],
            lotSizeGrains=1000,
            filledGrains=bought,
            siltPaidGrains=proceeds,
            restingOrders=book,
        ),
        nomination=dict(
            target=target,
            principalGrains=50_000_000,
            firstCreditGrains=credit,
            height=reward_height,
            block=reward_block,
        ),
        transactions={label: entry["receipt"] for label, entry in demo.steps.items()},
    )
    save(report_path, report)
    return report


def main():
    genesis, endpoint, command, *rest = sys.argv[1:]
    os.umask(0o077)
    chain = Chain(WALLET, endpoint, genesis)
    version = chain.call("state_getRuntimeVersion", chain.head()[1])
    require(
        (version["specName"], version["specVersion"]) in (("silt-sdk", 20), ("silt-sdk", 21), ("silt-pq", 32)),
        "this practice demo requires the quantum-only chain or the original v20/v21 practice chain",
    )
    ROOT.mkdir(mode=0o700, exist_ok=True)
    with (ROOT / "run.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        demo = Demo(chain)
        if command == "accounts":
            result = wallets(True)
        elif command == "seed":
            result = demo.tx(
                "fund GAMMA owner",
                Path("/silt/cli/accounts/operator/wallet.key"),
                {"Transfer": dict(to=chain.account(rest[0]), amount=1_500_000_000)},
            )
        elif command == "run":
            result = exercise(demo, rest[0])
        elif command == "status":
            height, block = chain.head()
            accounts = wallets(False)
            for row in accounts.values():
                fields = {"account": list(bytes.fromhex(row["account"]))}
                row["spendableSiltGrains"] = chain.query({"Account": fields}, block)["free"]
                row["spendableGammaGrains"] = demo.query("Holding", block, **fields)["balance"]
            result = dict(
                height=height,
                block=block,
                genesis=chain.genesis,
                roles=accounts,
                subnet=demo.query("Subnet", block)["subnet"],
                market=demo.query("Book", block),
            )
        else:
            raise ValueError("unknown demo command")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (KeyError, OSError, ValueError, TimeoutError) as error:
        sys.exit(f"GAMMA demo: {error}")
