"""Pay three funded subnets with coincident reward deadlines on a fresh Docker chain."""

import argparse
import json
import os
from pathlib import Path
import tempfile

from sdk_graded_work import practice_node
from personal_rehearsal import wait_for
from sdk_wallet import local, require
from sdk_custody import audit


GRAIN = 1_000_000_000
NAMES = ("REDA", "GREENB", "BLUEC")
TEMPO = 8


def measure(chain, owner, meta, home):
    who = list(bytes.fromhex(owner["account"]))
    key = home / "wallets/accounts/operator/wallet.key"

    def query(name, block, **fields):
        return chain.query({name: fields}, block)

    def balance():
        return query("Account", chain.head()[1], account=who)

    def batch(actions):
        nonce = balance()["nonce"]
        signed = [
            local(chain.wallet, "sign", key, data={"genesis": chain.genesis, "nonce": nonce + i, "action": action})
            for i, action in enumerate(actions)
        ]
        hashes = [chain.submit(tx) for tx in signed]
        wait_for(balance, lambda a: a["nonce"] >= nonce + len(actions), "all signed transactions in the batch")
        return hashes

    def call(module, op, **fields):
        return {"Paid": {"fee": "Native", "call": {module: {op: fields}}}}

    def asset(symbol):
        return list(symbol.encode())

    wait_for(balance, lambda a: a["free"] >= 7 * GRAIN + 8_000_000, "mined and staked funding for three burns")
    config = {
        "tempo": TEMPO, "permits": 1, "activity_cutoff": 100, "bonds_moving_average": 900000,
        "kappa": 32767, "bonds_penalty": 65535,
    }
    registrations = []
    for ticker, mode in zip(NAMES, ("Yuma", "Null", "Null")):
        rules = {
            "policy": {"Epoch": {"config": dict(config, mode=mode)}},
            "admission": "Open", "split": {"miner": 4100, "reviewers": 4100, "owner": 1800},
        }
        registrations.append(call(
            "Subnet", "Register", id=asset(ticker), lot_size=1, fixed=False,
            max_burn=4 * GRAIN, bootstrap_miner=None, rules=rules,
        ))
    registration_hashes = batch(registrations)
    _, head = chain.head()
    subnets = [query("Subnet", head, asset=asset(t))["subnet"] for t in NAMES]
    require(all(s is not None for s in subnets), "registration failed")
    begin = subnets[0]["born"]
    require(all(s["born"] == begin for s in subnets), "test requires registration in one block")
    burns = [s["registration_burn"] for s in subnets]
    require(burns == [GRAIN, 2 * GRAIN, 4 * GRAIN], "registration burn mismatch")
    enrollments = batch([call("Epoch", "Enroll", asset=asset(t)) for t in NAMES])
    # The Yuma validator grades the owner-operated miner before its first
    # boundary. The one-UID Null subnets use their documented empty-row fallback.
    grade = batch([call("Epoch", "SetWeights", asset=asset(NAMES[0]), weights=[[0, 65535]])])
    windows = []
    for i in (1, 2):
        due = begin + i * TEMPO
        wait_for(lambda: chain.head()[0], lambda height: height >= due, "scheduled alpha payouts")
        block = chain.call("chain_getBlockHash", due)
        before = chain.call("chain_getBlockHash", due - 1)
        results = {}
        for ticker in NAMES:
            fields = dict(asset=asset(ticker))
            epoch = query("SubnetEpoch", block, **fields)
            previous_epoch = query("SubnetEpoch", before, **fields)
            gross = query("Subnet", block, **fields)["subnet"]["issued"]
            previous_gross = query("Subnet", before, **fields)["subnet"]["issued"]
            require(epoch["through"] == due and previous_epoch["through"] == due - TEMPO, "incorrect closing height")
            receipt = epoch["last"]
            require(
                len(epoch["members"]) == 1 and epoch["members"][0]["account"] == who
                and receipt["scheduled"] == receipt["issued"] == 2 * GRAIN
                and gross - previous_gross == 2 * GRAIN
                and receipt["owner_reward"] + sum(m + v for _, m, v in receipt["payouts"]) == 2 * GRAIN,
                f"{ticker} at {due} failed conservation: {receipt} with gross {previous_gross} -> {gross}",
            )
            amounts = (*receipt["payouts"][0][1:], receipt["owner_reward"])
            expected = (1_640_000_000, 0, 360_000_000) if i == 1 else (820_000_000, 820_000_000, 360_000_000)
            require(amounts == expected, f"{ticker} at {due} paid the wrong role split: {amounts}")
            results[ticker] = {
                "grossIssued": gross, "windowIssued": receipt["issued"], "miner": receipt["payouts"][0][1],
                "validator": receipt["payouts"][0][2], "owner": receipt["owner_reward"],
            }
        windows.append({"height": due, "block": block, "subnets": results})
    funds = audit(chain.endpoint, str(Path(chain.wallet).with_name("silt-custody")), windows[-1]["height"])
    require(funds["block"] == windows[-1]["block"], "raw custody block mismatch")
    return {
        "scope": "Three simultaneous paid registrations and enrollments on a fresh single-signer PoW-to-NPoS Docker chain",
        "image": meta["image"], "genesis": chain.genesis, "runtime": chain.call("state_getRuntimeVersion", head)["specVersion"],
        "registeredAt": begin, "registrations": registration_hashes, "registrationBurnGrains": burns,
        "enrollments": enrollments, "yumaGrade": grade, "tempo": TEMPO, "windows": windows,
        "rawCustody": {t: funds["subnets"][t] for t in NAMES},
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True)
    parser.add_argument("--wallet", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    require(not args.output.exists(), "choose a new output path")
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="silt-scheduler-") as directory:
        home = Path(directory).resolve() / "chain"
        with practice_node(home, args.image, args.wallet.resolve()) as (chain, owner, meta):
            result = measure(chain, owner, meta, home)
            with args.output.open("x") as out:
                json.dump(result, out, indent=2)
                out.write("\n")
            print("Three subnets paid together at both finalized boundaries.", flush=True)
