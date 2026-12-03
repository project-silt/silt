"""Print the owner challenge, miners' answers and payouts from a saved localnet run."""

import argparse
import json
from pathlib import Path

from graded_task import grade_task, verify_artifact


RECEIPT = Path(__file__).with_name("verified-sdk-graded-work.json")
GRAINS = 10**9


def tokens(grains):
    whole, remainder = divmod(int(grains), GRAINS)
    return f"{whole}.{remainder:09d}".rstrip("0").rstrip(".")


def show_answers(task, submissions, grades, roles):
    print(task["instruction"])
    miners = list(submissions)
    print(f"{'Input':<25} {'Correct':>8}", end="")
    for miner in miners:
        print(f" {roles[miner]:>15}", end="")
    print()
    for index, values in enumerate(task["cases"]):
        print(f"{str(values):<25} {sum(values):>8}", end="")
        for miner in miners:
            print(f" {submissions[miner]['answers'][index]:>15}", end="")
        print()
    print()
    for grade in grades:
        results = [
            f"{roles[miner]} {grade['scores'][miner]['correct']}/{grade['scores'][miner]['total']}"
            for miner in miners
        ]
        print(f"{roles[grade['validator']]} graded " + ", ".join(results))


def read_work(receipt, verify_signatures):
    accounts = {role: ident["account"] for role, ident in receipt["roles"].items()}

    def unpack(entry, role, field):
        artifact = entry["artifact"]
        if artifact[field] != accounts[role]:
            raise ValueError(f"{role} does not match recorded {field}")
        if verify_signatures:
            verify_artifact(artifact, entry["proof"], accounts[role])
        return artifact

    task = unpack(receipt["task"], "owner", "owner")
    submissions = {accounts[role]: unpack(entry, role, "miner")
                   for role, entry in receipt["submissions"].items()}
    grades = []
    for role, entry in receipt["grades"].items():
        grade = unpack(entry, role, "validator")
        computed = grade_task(task, submissions.values(), accounts[role], expected_miners=submissions)
        if grade != computed:
            raise ValueError(f"{role}'s saved grade differs from the miners' answers")
        grades.append(grade)
    roles = {account: role for role, account in accounts.items()}
    return task, submissions, grades, roles


def show_payout(receipt):
    payout = receipt["payout"]
    ticker = receipt["ticker"]
    miners = payout["miners"]
    validators = payout["validators"]
    gross = sum(v["grossDividendGrains"] for v in validators.values())
    issued = payout["ownerGrains"] + sum(m["minedGrains"] for m in miners.values()) + gross
    if issued != payout["issuedGrains"] or issued != payout["scheduledGrains"]:
        raise ValueError("payouts do not add up to scheduled issuance")
    print(f"\n{payout['tempo']} blocks × {tokens(receipt['blockRewardGrains'])} {ticker}"
          f" = {tokens(issued)} {ticker} at finalized block {payout['height']}")
    for role, data in miners.items():
        print(f"  {role:16} {tokens(data['minedGrains']):>12}   miner reward")
    for role, data in validators.items():
        print(f"  {role:16} {tokens(data['grossDividendGrains']):>12}   gross dividend"
              f" (includes {tokens(data['commissionGrains'])} commission)")
    print(f"  {'owner':16} {tokens(payout['ownerGrains']):>12}   owner reward")
    backer = payout["backer"]
    if backer["afterGrains"] - backer["beforeGrains"] != backer["earnedGrains"]:
        raise ValueError("backer's change in stake differs from the recorded earnings")
    warmup = receipt.get("warmup")
    if warmup:
        print(f"\nWarm-up at block {warmup['height']}: {warmup['submittedWeights']} grades submitted,"
              f" {tokens(warmup['minerGrains'])} {ticker} for miners."
              f" The backer earned {tokens(warmup['backerEarnedGrains'])} {ticker} from stake-based dividends.")
    print(f"\nIn the graded period the backer's stake with {backer['validator']} grew from {tokens(backer['beforeGrains'])}"
          f" to {tokens(backer['afterGrains'])} {ticker}.")
    print(f"The {tokens(backer['earnedGrains'])} {ticker} increase came from that validator's dividend.")
    control = payout["control"]
    print(f"The unstaked holder had {tokens(control['liquidGrains'])} {ticker} and earned"
          f" {tokens(control['earnedGrains'])}.")


def show_burn_cycle(receipt, verify_signatures):
    cycle = receipt["burnCycle"]
    ticker = receipt["ticker"]
    entrant = cycle["newMiner"]
    print(f"\nBoth validators assigned their full weight to burn. A new miner enrolled at "
          f"block {entrant['enrollment']['height']} as UID {entrant['uid']}.")
    print(f"{'Block':>7} {'Phase':<7} {'Miner burn':>12} {'All burned':>12} {'New miner':>14} {'Backer reward':>14}")
    for phase, epoch in [("burn", e) for e in cycle["burnEpochs"]] + [("graded", cycle["resumedEpoch"])]:
        before, after = epoch["before"], epoch["after"]
        burned = epoch["minerBurnGrains"]
        rewards = sum(m["earnedGrains"] for m in epoch["miners"].values()) + sum(epoch["validatorsGrossGrains"].values()) + epoch["ownerGrains"]
        if (after["burned"] - before["burned"] != burned or after["circulating"] + after["burned"] != after["issued"]
                or rewards + burned != after["issued"] - before["issued"]):
            raise ValueError(f"burn, supply and role payments do not reconcile at {epoch['height']}")
        print(f"{epoch['height']:7} {phase:<7} {tokens(burned):>12} {tokens(after['burned']):>12} "
              f"{tokens(epoch['miners'][entrant['role']]['earnedGrains']):>14} {tokens(epoch['backer']['earnedGrains']):>14}")
    print(f"\nResumed grading in {ticker}")
    resumed = dict(roles=receipt["roles"], task=cycle["resumedTask"], submissions=cycle["resumedSubmissions"],
                   grades=cycle["resumedGrades"])
    show_answers(*read_work(resumed, verify_signatures))
    for role, data in cycle["resumedEpoch"]["miners"].items():
        print(f"  {role:16} {tokens(data['earnedGrains']):>12} {ticker}")


def show_disagreement(receipt, verify_signatures):
    ticker = receipt["ticker"]
    print(f"{ticker} | Yuma | validator A votes to burn, validator B grades the miners")
    for case in receipt["cases"]:
        if set(case["grades"]) != {"validator-b"} or set(case["submissions"]) != set(case["miners"]):
            raise ValueError("missing or unexpected signed work for the split vote")
        work = dict(roles=receipt["roles"], task=case["task"],
                    submissions=case["submissions"], grades=case["grades"])
        task, _, (grade,), role_by_account = read_work(work, verify_signatures)
        if (task["genesis"] != receipt["genesis"].removeprefix("0x") or task["subnet"] != ticker
                or task["epoch_end"] != case["through"]):
            raise ValueError("signed task refers to a different chain, subnet or scoring period")
        graded_weights = sorted([case["miners"][role_by_account[account]]["uid"], score]
                                for account, score in grade["weights"].items())
        if (case["weights"]["validator-b"]["submitted"] != graded_weights
                or case["weights"]["validator-a"]["normalized"] != [[65535, 65535]]):
            raise ValueError("recorded votes differ from the burn instruction or signed grades")
        pools = case["validators"]
        before, after = case["before"], case["after"]
        burn = case["minerBurnGrains"]
        miner_total = sum(row["paidGrains"] for row in case["miners"].values())
        dividends = sum(row["grossDividendGrains"] for row in pools.values())
        paid = miner_total + dividends + case["ownerGrains"]
        if (after["issued"] - before["issued"] != paid + burn
                or after["burned"] - before["burned"] != burn
                or after["circulating"] - before["circulating"] != paid):
            raise ValueError(f"payouts and supply disagree at block {case['height']}")
        backing = [tokens(pools[v]["stakeBeforeGrains"]) for v in ("validator-a", "validator-b")]
        print(f"\nBlock {case['height']} | backing before payout: A {backing[0]}, B {backing[1]} {ticker}")
        print(f"  Permanently burned    {tokens(burn)}")
        for role, row in case["miners"].items():
            print(f"  {role:20}  {tokens(row['paidGrains'])}")
        print(f"  Owner reward          {tokens(case['ownerGrains'])}")
        for role, row in pools.items():
            print(f"  {role} and stakers   {tokens(row['grossDividendGrains'])} gross")
        print("  Earned within those dividends          From A          From B")
        for role, positions in case["holders"].items():
            for p in positions.values():
                basis = p["depositedGrains"] - p["withdrawnGrains"]
                gain = max(0, p["afterGrains"] - basis) - max(0, p["beforeGrains"] - basis)
                if (p["earnedGrains"] != gain
                        or p["claimGrowthGrains"] != p["afterGrains"] - p["beforeGrains"]):
                    raise ValueError(f"{role}'s staking position does not reconcile")
            a, b = (tokens(positions[v]["earnedGrains"]) for v in ("validator-a", "validator-b"))
            print(f"    {role:32} {a:>11}     {b:>11}")
    if verify_signatures:
        print("\nVerified the owner's assignments, both miners' answers and validator B's grades.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("receipt", type=Path, nargs="?", default=RECEIPT)
    parser.add_argument("--verify-signatures", action="store_true",
                        help="also verify the owner, miner and validator signatures using Node.js")
    args = parser.parse_args()
    with args.receipt.open() as infile:
        receipt = json.load(infile)
    if "cases" in receipt:
        show_disagreement(receipt, args.verify_signatures)
        return
    task, submissions, grades, roles = read_work(receipt, args.verify_signatures)
    print(f"{receipt['ticker']}  |  {receipt['mode']}  |  task opened at block {task['anchor_height']}\n")
    show_answers(task, submissions, grades, roles)
    show_payout(receipt)
    if "burnCycle" in receipt:
        show_burn_cycle(receipt, args.verify_signatures)
    print(f"The backer later unstaked {tokens(receipt['redemption']['grains'])} {receipt['ticker']} to their wallet.")
    if args.verify_signatures:
        print("\nVerified each owner assignment, miner submission and validator grade.")


if __name__ == "__main__":
    main()
