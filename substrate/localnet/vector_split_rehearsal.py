"""Compare an explicit burn vote against a validator grading signed VECTOR work."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from graded_epoch import BLOCK_REWARD, TICKER, VALIDATORS, grade_window, settled_epoch
from personal_rehearsal import wait_for
from sdk_custody import audit
from sdk_wallet import require
from silt_subnet import BURN_TARGET

BURNER, GRADER = VALIDATORS
MINERS = ("exact-miner", "partial-miner")


def split_cases(chain, roles, keys, tempo, first_window, roster, epoch, delegate, query):
    def account(role):
        return list(bytes.fromhex(roles[role]["account"]))

    def liquid(role, at):
        return query("Holding", at, account=account(role))["balance"]

    def position(holder, validator, at):
        return query("SubnetPosition", at, holder=account(holder), validator=account(validator))

    def pools(at):
        page = query("SubnetValidators", at, after=None, limit=32)
        return {bytes(who).hex(): (pool, take) for (who, pool), take in zip(page["entries"], page["epoch_takes"])}

    def vote(window, name):
        height, _, end, members = window
        uid = members[roles[BURNER]["account"]][0]

        def vote_burn():
            tx = epoch(f"{name} burn {BURNER}", BURNER, "SetWeights", weights=[[BURN_TARGET, 100]])
            row = query("SubnetEpoch", tx["block"])["members"][uid]
            require(height < tx["height"] < end and row["updated"] == tx["height"] and
                    row["weights"] == [[BURN_TARGET, 65535]], "missing signed burn row")
            return dict(uid=uid, submitted=[[BURN_TARGET, 100]], normalized=row["weights"])

        strategies = dict(zip(MINERS, ("exact", "positive-only")))
        with ThreadPoolExecutor(max_workers=1) as executor:
            burning = executor.submit(vote_burn)
            task, submissions, grades, weights = grade_window(
                chain, roles, keys, strategies, window, epoch, query, f"{name} weights", graders=(GRADER,))
            weights[BURNER] = burning.result()
        return dict(task=task, submissions=submissions, grades=grades, weights=weights)

    def settle(window, name, burn_parts, total_parts, signed):
        block, parent, header, last = settled_epoch(chain, query, window[2])
        height = int(header["number"], 16)
        voting = query("SubnetEpoch", parent)
        rows = {bytes(who).hex(): (mined, gross) for who, mined, gross in last["payouts"]}
        require(set(rows) == {roles[r]["account"] for r in (*MINERS, *VALIDATORS)}, "unexpected epoch participants")
        permitted = {bytes(m["account"]).hex() for m in voting["members"] if m and m["permitted"]}
        require(permitted == {roles[r]["account"] for r in VALIDATORS}, "unexpected eligible validators")
        prior, current = pools(parent), pools(block)
        validators = {}
        for role in VALIDATORS:
            raw = roles[role]["account"]
            old, take = prior[raw]
            new, _ = current[raw]
            mined, gross = rows[raw]
            commission = new["commission_earned"] - old["commission_earned"]
            weight = signed["weights"][role]
            member = voting["members"][weight["uid"]]
            require(member["account"] == account(role) and member["weights"] == weight["normalized"] and
                    window[0] < member["updated"] < last["through"] and
                    member["updated"] + voting["config"]["activity_cutoff"] >= last["through"],
                    "inactive or replaced weight row")
            require(mined == 0 and take == 6553 and commission == (gross * ((take << 32) // 65535)) >> 32 and
                    new["stake"] - old["stake"] == gross, "validator commission or stake failed to reconcile")
            validators[role] = dict(uid=weight["uid"], permitted=member["permitted"], updated=member["updated"],
                                    effectiveTake=take, stakeBeforeGrains=old["stake"], stakeAfterGrains=new["stake"],
                                    grossDividendGrains=gross, commissionGrains=commission,
                                    netDividendGrains=gross - commission)
        active_stake = sum(v["stakeBeforeGrains"] for v in validators.values())
        require(active_stake > 0 and validators[BURNER]["stakeBeforeGrains"] * total_parts == active_stake * burn_parts,
                f"{name} had different effective backing at its settlement parent: {validators}")
        budget = tempo * BLOCK_REWARD
        validator_budget = miner_budget = budget * 41 // 100
        gross_burner = validators[BURNER]["grossDividendGrains"]
        gross_grader = validators[GRADER]["grossDividendGrains"]
        before, after = (query("SubnetBurn", at) for at in (parent, block))
        burned = after["burned"] - before["burned"]
        require(burned == after["last_burn"] and before["circulating"] == before["issued"] - before["burned"] and
                after["circulating"] == after["issued"] - after["burned"] and
                after["issued"] - before["issued"] == last["scheduled"] == last["issued"] == budget,
                "issuance or circulation failed to reconcile")
        miners = {}
        for role in MINERS:
            paid, dividend = rows[roles[role]["account"]]
            old, new = (position(role, role, at)["stake"] for at in (parent, block))
            require(new - old == paid and dividend == 0 and liquid(role, parent) == liquid(role, block),
                    "miner self-stake failed to reconcile")
            miners[role] = dict(uid=window[3][roles[role]["account"]][0], paidGrains=paid,
                                selfStakeBeforeGrains=old, selfStakeAfterGrains=new)
        miner_paid = sum(m["paidGrains"] for m in miners.values())
        grading_row = dict(signed["weights"][GRADER]["normalized"])
        for miner in miners.values():
            expected = miner_paid * grading_row[miner["uid"]] // sum(grading_row.values())
            require(abs(miner["paidGrains"] - expected) <= 1,
                    "miner allocation differs from the relative grades")
        owner = liquid("owner", block) - liquid("owner", parent)
        require(miner_paid + burned == miner_budget and gross_burner + gross_grader == validator_budget and
                owner == last["owner_reward"] == budget * 18 // 100 and
                miner_paid + burned + gross_burner + gross_grader + owner == budget, "allocations do not conserve issuance")
        if burn_parts * 2 == total_parts:
            require(abs(2 * burned - miner_budget) <= 2 and gross_burner == gross_grader and
                    miners[MINERS[0]]["paidGrains"] > miners[MINERS[1]]["paidGrains"] > 0, "unexpected split at equal backing")
        elif burn_parts * 2 > total_parts:
            require(burned == miner_budget and gross_grader == 0, "minority grades unexpectedly received weight")
        else:
            require(burned == gross_burner == 0 and miners[MINERS[0]]["paidGrains"] > miners[MINERS[1]]["paidGrains"] > 0,
                    "minority burn unexpectedly received weight")
        holders = {}
        for role in ("backer", "backer-b", "owner", *VALIDATORS):
            holders[role] = {}
            for validator in VALIDATORS:
                old, new = (position(role, validator, at) for at in (parent, block))
                increase = new["stake"] - old["stake"]
                ledger_gain = int(new["earned"]) - int(old["earned"])
                for state in (old, new):
                    basis = int(state["deposited"]) - int(state["withdrawn"])
                    require(int(state["earned"]) == max(state["stake"] - basis, 0), "invalid holder earnings basis")
                # The first grain gained after a rounded-down deposit can restore the
                # principal before it appears as income in the nonnegative earned counter.
                require(new["deposited"] == old["deposited"] and new["withdrawn"] == old["withdrawn"] and
                        0 <= ledger_gain <= increase and
                        (validators[validator]["grossDividendGrains"] > 0 or increase == 0),
                        "holder return differs from the on-chain earned counter")
                holders[role][validator] = dict(beforeGrains=old["stake"], afterGrains=new["stake"],
                                                claimGrowthGrains=increase, earnedGrains=ledger_gain,
                                                depositedGrains=int(old["deposited"]), withdrawnGrains=int(old["withdrawn"]),
                                                earnedBeforeGrains=int(old["earned"]), earnedAfterGrains=int(new["earned"]))
        for validator, pool in validators.items():
            # Each redemption quote floors the holder's rational interest in the pool.
            positions = [holder[validator] for holder in holders.values()]
            for period, pool_key, claim_key in (("Before", "stakeBeforeGrains", "beforeGrains"),
                                                 ("After", "stakeAfterGrains", "afterGrains")):
                residual = pool[pool_key] - sum(p[claim_key] for p in positions)
                require(0 <= residual < sum(p[claim_key] > 0 for p in positions),
                        "holder claims do not account for the validator pool")
                pool[f"redemptionRounding{period}Grains"] = residual
        require(liquid("control", block) == liquid("control", parent) == 20_000_000, "passive holder balance changed")
        print(f"{name} at block {height}: backing {validators[BURNER]['stakeBeforeGrains']} / "
              f"{validators[GRADER]['stakeBeforeGrains']}; burned {burned}; miners {miner_paid}; "
              f"gross dividends {gross_burner} / {gross_grader}.", flush=True)
        return dict(name=name, through=last["through"], height=height, block=block, parent=parent,
                    stateRoot=header["stateRoot"], before=before, after=after, scheduledGrains=budget,
                    minerBurnGrains=burned, ownerGrains=owner, miners=miners, validators=validators,
                    holders=holders, **signed)

    cases = []
    window = first_window
    for name, burn_parts, total_parts in (("equal", 1, 2), ("burn-majority", 3, 5), ("grade-majority", 2, 5)):
        adjustment = None
        if cases:
            window = wait_for(roster, bool, f"opening {name} epoch")
            height, anchor, end, _ = window
            require(end == cases[-1]["through"] + tempo, "missed a settlement between comparisons")
            old = pools(anchor)
            a, b = (old[roles[v]["account"]][0]["stake"] for v in VALIDATORS)
            if name == "burn-majority":
                amount = 3 * b // 2 - a
                require(b % 2 == 0 and 0 < amount <= liquid("owner", anchor), "owner cannot fund exact 60:40 backing")
                adjustment = delegate("owner backs burn voter", "owner", "Stake", validator=account(BURNER), amount=amount)
            else:
                amount = a - 2 * (a + b) // 5
                require((a + b) % 5 == 0 and 0 < amount <= position("backer", BURNER, anchor)["stake"],
                        "backer cannot switch exact 40:60 backing")
                adjustment = delegate("backer switches to grading voter", "backer", "Switch",
                                      **{"from": account(BURNER), "to": account(GRADER), "amount": amount})
            require(height < adjustment["height"] < end, "stake adjustment missed its window")
            adjustment = dict(amountGrains=amount, transaction=adjustment)
        signed = vote(window, name)
        record = settle(window, name, burn_parts, total_parts, signed)
        if cases:
            require(all(record["before"][k] == cases[-1]["after"][k] for k in ("issued", "burned", "circulating")),
                    "supply changed between adjacent scoring settlements")
        record["adjustment"] = adjustment
        cases.append(record)

    # Perform the slower raw storage walks after all three adjacent voting windows.
    for case in cases:
        custody = audit(chain.endpoint, str(Path(chain.wallet).with_name("silt-custody")), case["height"])
        holdings = custody["subnets"][TICKER]
        require(custody["block"] == case["block"] and custody["state_root"] == case["stateRoot"] and
                all(holdings[k] == case["after"][k] for k in ("issued", "burned", "circulating")) and
                sum(holdings[k] for k in ("liquid", "staked", "asks", "tasks", "services")) == holdings["circulating"],
                "raw custody failed to reconcile")
        case["custody"] = holdings
    return cases
