"""Enroll independently signed participants, pay a high UID, then reuse its slot on a disposable node."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from sdk_graded_work import ROOT, practice_node
from personal_rehearsal import wait_for
from sdk_custody import audit
from sdk_wallet import local, require


ASSET = list(b"ROSTER")
FUNDING = 6_000_000


def observe_finality(chain, blocks=6):
    """Client-observed monotonic intervals, including any skipped-head observations."""
    first = last = chain.head()[0]
    prior = time.monotonic()
    deadline = prior + 90
    intervals = []
    while last < first + blocks:
        require(time.monotonic() < deadline, "finalized block progression stalled at the tested capacity")
        time.sleep(0.15)
        head = chain.head()[0]
        if head > last:
            now = time.monotonic()
            # The first interval begins at an arbitrary point within a block.
            if last != first:
                intervals.append(dict(blocks=head - last, elapsedMs=round(1000 * (now - prior))))
            last, prior = head, now
    return dict(fromHeight=first, toHeight=last, intervals=intervals)


def exercise(chain, operator, meta, home, count, mode, check_full):
    wallet = chain.wallet
    owner_key = home / "wallets/accounts/operator/wallet.key"
    owner_account = list(bytes.fromhex(operator["account"]))

    def q(name, block, **fields):
        return chain.query({name: dict(asset=ASSET, **fields)}, block)

    def epoch(name, **fields):
        return {"Paid": {"fee": "Native", "call": {"Epoch": {name: dict(asset=ASSET, **fields)}}}}

    def current():
        height, block = chain.head()
        return height, block, q("SubnetEpoch", block)

    def sign(key, nonce, action):
        return local(wallet, "sign", key, data={"genesis": chain.genesis, "nonce": nonce, "action": action})

    def make_worker(i):
        key = home / f"worker-{i}.key"
        account = bytes.fromhex(local(wallet, "keygen", key)["account"])
        return account, key

    registered = json.loads(
        subprocess.check_output(
            [
                sys.executable,
                str(ROOT / "substrate/clients/siltcli"),
                "--home",
                str(home / "wallets"),
                "--wallet-bin",
                wallet,
                "--rpc",
                chain.endpoint,
                "--genesis",
                chain.genesis,
                "--json",
                "subnets",
                "create",
                "ROSTER",
                "--mode",
                mode,
                "--tempo",
                "8",
                "--permits",
                "1",
                "--lot-grains",
                "1",
                "--max-burn",
                "1",
            ],
            text=True,
        )
    )
    chain.send(owner_key, epoch("Enroll"))
    wait_for(current, lambda row: row[2]["members"][0]["permitted"] and row[2]["last"], "funded grader")

    with ThreadPoolExecutor(max_workers=6) as pool:
        # One reserve account exercises both the full-roster guard and UID reuse.
        workers = list(pool.map(make_worker, range(count)))
        by_account = dict(workers)
        require(len(by_account) == count and bytes(owner_account) not in by_account, "duplicate worker key")
        for start in range(0, count, 48):
            group = workers[start : start + 48]
            _, at = chain.head()
            nonce = chain.query({"Account": {"account": owner_account}}, at)["nonce"]
            funded = list(
                pool.map(
                    lambda ix: sign(
                        owner_key, nonce + ix[0], {"Transfer": {"to": list(ix[1][0]), "amount": FUNDING}}
                    ),
                    enumerate(group),
                )
            )
            # A finalized last transfer proves the earlier nonces ran first.
            for tx in funded:
                chain.submit(tx)
            last = list(group[-1][0])

            def last_funded():
                return chain.query({"Account": {"account": last}}, chain.head()[1])["free"]

            wait_for(last_funded, lambda n: n == FUNDING, "batch funding")
            entrants = group[: min(len(group), count - 1 - start)]
            txs = list(pool.map(lambda worker: sign(worker[1], 0, epoch("Enroll")), entrants))
            for tx in txs:
                chain.submit(tx)
            target_size = min(count, start + len(entrants) + 1)
            _, at, state = wait_for(
                current,
                lambda row: len(row[2]["members"]) == target_size,
                "each separately signed registration",
            )
            print(f"{mode}: {target_size} registered UIDs", flush=True)

    members = state["members"]
    require(
        {bytes(m["account"]) for m in members} == {bytes(owner_account), *(a for a, _ in workers[:-1])},
        "registered population differs from signed participants",
    )
    uid = count - 1
    recipient = members[uid]["account"]
    reserve, reserve_key = workers[-1]
    if check_full:
        try:
            chain.send(reserve_key, epoch("Enroll"))
        except ValueError as error:
            require(
                "full" in str(error).lower() or "capacity" in str(error).lower(), f"unexpected refusal: {error}"
            )
        else:
            raise ValueError("an additional account enrolled beyond capacity")
        require(len(current()[2]["members"]) == count, "full-roster attempt changed the roster")

    grade = chain.send(owner_key, epoch("SetWeights", weights=[[uid, 65535]]))

    def paid(row):
        last = row[2]["last"]
        return (
            last
            and last["through"] > grade["height"]
            and any(a == recipient and m > 0 for a, m, _ in last["payouts"])
        )

    height, block, state = wait_for(current, paid, "productive work by the highest UID")
    paid_grains = next(m for a, m, _ in state["last"]["payouts"] if a == recipient)
    version = chain.call("state_getRuntimeVersion", block)["specVersion"]
    if version >= 17:
        income = q("MinerEpochIncome", block, account=recipient)
        require(income["miner_income"] == paid_grains, "high-UID wallet payout differs from the epoch receipt")
    position = dict(holder=recipient, validator=recipient)
    old_claim = q("SubnetPosition", block, **position)["stake"]
    require(old_claim >= paid_grains, "miner's alpha missing from custody")
    cadence = observe_finality(chain)
    leave = chain.send(by_account[bytes(recipient)], epoch("Resign"))
    join = chain.send(reserve_key, epoch("Enroll"))
    replaced = q("SubnetEpoch", join["block"])["members"]
    require(len(replaced) == count and replaced[uid]["account"] == list(reserve), "UID reuse failed")
    require(not any(target == uid for target, _ in replaced[0]["weights"]), "reused UID inherited a grade")
    require(q("SubnetPosition", join["block"], **position)["stake"] >= old_claim, "departing miner lost stake")
    require(
        q("SubnetPosition", join["block"], holder=list(reserve), validator=recipient)["stake"] == 0,
        "replacement inherited departing miner's assets",
    )
    totals = audit(chain.endpoint, str(Path(wallet).with_name("silt-custody")), join["height"])
    require(totals["block"] == join["block"], "custody audit read a different block")
    return dict(
        mode=mode,
        genesis=chain.genesis,
        image=meta["image"],
        runtime=version,
        registeredAt=registered["height"],
        members=count,
        highestUid=uid,
        fullChecked=check_full,
        gradedAt=grade["height"],
        paidAt=height,
        paidBlock=block,
        minerGrains=paid_grains,
        resignedAt=leave["height"],
        replacedAt=join["height"],
        replacedBlock=join["block"],
        retiredMinerClaimGrains=old_claim,
        custody=totals["subnets"]["ROSTER"],
        observedFinality=cadence,
    )


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--image", required=True)
    p.add_argument("--wallet", required=True, type=Path)
    p.add_argument("--mode", choices=("Yuma", "Null"), required=True)
    p.add_argument("--members", type=int, required=True)
    p.add_argument("--expect-full", action="store_true")
    p.add_argument("--output", type=Path, required=True)
    args = p.parse_args()
    require(
        2 <= args.members < 65535 and not args.output.exists(), "choose a valid roster and new evidence file"
    )
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="silt-roster-") as d:
        home = Path(d).resolve() / "chain"
        with practice_node(home, args.image, args.wallet.resolve()) as (chain, owner, meta):
            result = exercise(chain, owner, meta, home, args.members, args.mode, args.expect_full)
            with args.output.open("x") as out:
                json.dump(result, out, indent=2)
                out.write("\n")
            print(
                f"Finalized {result['members']} participants, paid UID {result['highestUid']} and reused the slot.",
                flush=True,
            )


if __name__ == "__main__":
    main()
