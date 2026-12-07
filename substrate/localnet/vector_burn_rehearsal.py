"""Verify explicit burn-target weights and resumed VECTOR grading on finalized state."""
import json
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from graded_epoch import BLOCK_REWARD, TICKER, VALIDATORS, grade_window, parallel, settled_epoch
from personal_rehearsal import wait_for
from sdk_custody import audit
from sdk_wallet import require
from silt_subnet import BURN_TARGET

MINERS = ("exact-miner", "partial-miner", "new-miner")


def rehearse_burn(chain, roles, keys, tempo, scored_block, roster, epoch, query):
    def account(role):
        return list(bytes.fromhex(roles[role]["account"]))

    def stake(holder, validator, at):
        return query("SubnetPosition", at, holder=account(holder), validator=account(validator))["stake"]

    def liquid(role, at):
        return query("Holding", at, account=account(role))["balance"]

    def settle(deadline, expected_burn):
        block, parent, header, last = settled_epoch(chain, query, deadline)
        height = int(header["number"], 16)
        rows = {bytes(who).hex(): (mined, gross) for who, mined, gross in last["payouts"]}
        require(set(rows) == {roles[r]["account"] for r in (*MINERS, *VALIDATORS)}, "unexpected epoch roster")
        before, after = (query("SubnetBurn", at) for at in (parent, block))
        scheduled = BLOCK_REWARD * tempo
        require(last["scheduled"] == last["issued"] == after["issued"] - before["issued"] == scheduled,
                "scheduled issuance was deferred, reminted, or underpaid")
        require(after["burned"] - before["burned"] == after["last_burn"] == expected_burn,
                "burn proof or cumulative counter is inconsistent")
        for supply in (before, after):
            require(supply["circulating"] == supply["issued"] - supply["burned"],
                    "circulation does not exclude burned alpha")
        require(after["circulating"] - before["circulating"] == scheduled - expected_burn,
                "burned alpha entered circulation")
        miners = {}
        for role in MINERS:
            reward, dividend = rows[roles[role]["account"]]
            prior, current = (stake(role, role, at) for at in (parent, block))
            prior_free, current_free = (liquid(role, at) for at in (parent, block))
            require(current - prior == reward and current_free == prior_free and dividend == 0,
                    "unexpected miner custody")
            require(reward == 0 if expected_burn else reward > 0, "incorrect miner reward across transition")
            miners[role] = dict(earnedGrains=reward, liquidBefore=prior_free, liquidAfter=current_free,
                                selfStakeBefore=prior, selfStakeAfter=current)
        gross = {v: rows[roles[v]["account"]][1] for v in VALIDATORS}
        owner = liquid("owner", block) - liquid("owner", parent)
        miner_sum = sum(row["earnedGrains"] for row in miners.values())
        require(miner_sum + expected_burn == scheduled * 41 // 100 and owner == last["owner_reward"] == scheduled * 18 // 100
                and all(value > 0 for value in gross.values()) and sum(gross.values()) == scheduled * 41 // 100
                and owner + miner_sum + expected_burn + sum(gross.values()) == after["issued"] - before["issued"],
                "role payouts plus burn do not reconcile")
        backer_before, backer_after = (stake("backer", VALIDATORS[0], at) for at in (parent, block))
        backer_reward = backer_after - backer_before
        require(0 < backer_reward <= gross[VALIDATORS[0]], "staker failed to earn from their validator")
        require(liquid("control", block) == liquid("control", parent) == 20_000_000, "unstaked control changed")
        custody = audit(chain.endpoint, str(Path(chain.wallet).with_name("silt-custody")), height)
        holdings = custody["subnets"][TICKER]
        require(custody["block"] == block and custody["state_root"] == header["stateRoot"] and
                all(holdings[key] == after[key] for key in ("issued", "burned", "circulating")) and
                sum(holdings[key] for key in ("liquid", "staked", "asks", "tasks", "services")) == after["circulating"],
                "independent raw-storage custody did not reconcile")
        return dict(height=height, block=block, parent=parent, through=deadline, stateRoot=header["stateRoot"],
                    before=before, after=after, scheduledGrains=scheduled, minerBurnGrains=expected_burn,
                    miners=miners, validatorsGrossGrains=gross, ownerGrains=owner,
                    backer=dict(before=backer_before, after=backer_after, earnedGrains=backer_reward), custody=holdings)

    start = query("SubnetBurn", scored_block)
    require(start["burned"] == start["last_burn"] == 0, "unexpected burn before graded baseline")
    height, _, end, members = wait_for(roster, bool, "opening burn epoch")
    def burn_vote(role):
        uid = members[roles[role]["account"]][0]
        tx = epoch(f"burn weights {role}", role, "SetWeights", weights=[[BURN_TARGET, 100]])
        row = query("SubnetEpoch", tx["block"])["members"][uid]
        require(height < tx["height"] < end and row["updated"] == tx["height"] and
                row["weights"] == [[BURN_TARGET, 65535]], "validator failed to set 100% burn")
        return dict(uid=uid, block=tx["block"], height=tx["height"], txId=tx["txId"], normalized=row["weights"])
    burn_votes = parallel(VALIDATORS, burn_vote)

    enrolled = epoch("register new miner during burn", "new-miner", "Enroll")
    during_enrollment = query("SubnetEpoch", enrolled["block"])
    require(max(v["height"] for v in burn_votes.values()) < enrolled["height"] < end and
            all(during_enrollment["members"][v["uid"]]["weights"] == v["normalized"] for v in burn_votes.values()),
            "new miner must join while both burn votes are active")
    incoming = next(i for i, m in enumerate(during_enrollment["members"]) if m and m["account"] == account("new-miner"))
    require(incoming != BURN_TARGET and during_enrollment["members"][incoming]["registered"] == enrolled["height"] and
            liquid("new-miner", enrolled["block"]) == stake("new-miner", "new-miner", enrolled["block"]) == 0,
            "new account must begin with zero alpha")
    full_miner_budget = tempo * BLOCK_REWARD * 41 // 100
    # Keep the pause alive for longer than one activity cutoff. The CLI run ends
    # at a predetermined block, before the validators return to ordinary work.
    through = end + 2 * tempo
    cutoff = during_enrollment["config"]["activity_cutoff"]
    require(all(v["height"] + cutoff < through for v in burn_votes.values()),
            "the pause must outlast each validator's initial weight row")

    def maintain(role):
        wallets = keys[role].parents[2]
        cli = Path(__file__).resolve().parents[1] / "clients/siltcli"
        command = [sys.executable, str(cli), "--wallet-bin", chain.wallet, "--home", str(wallets),
                   "--account", role, "--rpc", chain.endpoint, "--genesis", chain.genesis,
                   "--json", "subnet", "burn", TICKER, "--until-block", str(through)]
        return json.loads(subprocess.check_output(command, text=True, timeout=180))

    burn_epochs = []
    with ThreadPoolExecutor(max_workers=len(VALIDATORS)) as pool:
        runners = {role: pool.submit(maintain, role) for role in VALIDATORS}
        for target in range(end, through + 1, tempo):
            item = settle(target, full_miner_budget)
            previous = query("SubnetEpoch", item["parent"])
            require(all(previous["members"][v["uid"]]["weights"] == v["normalized"]
                        for v in burn_votes.values()), "another weight row replaced a burn vote")
            if burn_epochs:
                require(item["before"]["burned"] == burn_epochs[-1]["after"]["burned"], "burn gap between epochs")
            burn_epochs.append(item)
            print(f"Block {item['height']}: burned {full_miner_budget:,} VECTOR grains; new miner earned 0; "
                  f"backer earned {item['backer']['earnedGrains']:,}.", flush=True)
        maintenance = {role: result.result() for role, result in runners.items()}
    for role, result in maintenance.items():
        require(result["reason"] == "until_block" and result["until_block"] == through and result["transactions"],
                f"{role} failed to renew burn weights until the requested cutoff")
        for tx in result["transactions"]:
            block = chain.call("chain_getBlockHash", tx["height"])
            who = account(role)
            row = query("SubnetEpoch", block)["members"][burn_votes[role]["uid"]]
            txid = list(bytes.fromhex(tx["tx_id"].removeprefix("0x")))
            recorded = chain.query({"Receipt": {"tx": txid}}, block)
            require(block == tx["block"] and recorded["error"] is None and recorded["account"] == who and
                    row["updated"] == tx["height"] and row["weights"] == burn_votes[role]["normalized"],
                    "renewal does not match the signed and finalized burn weight row")

    window = wait_for(roster, bool, "opening resumed grading epoch")
    strategies = {"exact-miner": "exact", "partial-miner": "positive-only", "new-miner": "exact"}
    task, answers, grades, votes = grade_window(chain, roles, keys, strategies, window, epoch, query, "resumed weights")
    resumed = settle(window[2], 0)
    require(resumed["before"]["burned"] == resumed["after"]["burned"] == start["burned"] + len(burn_epochs) * full_miner_budget,
            "resuming grading recycled or changed prior burns")
    payouts = resumed["miners"]
    require(abs(payouts["exact-miner"]["earnedGrains"] - payouts["new-miner"]["earnedGrains"]) <= 1 and
            payouts["partial-miner"]["earnedGrains"] < payouts["new-miner"]["earnedGrains"],
            "resumed payouts do not reflect the signed answers")
    print(f"Block {resumed['height']}: fresh graded work paid all three miners. New miner earned "
          f"{payouts['new-miner']['earnedGrains']:,} VECTOR grains.", flush=True)
    return dict(burnTargetUid=BURN_TARGET, activityCutoffBlocks=cutoff, maintenanceEnd=through,
                scoredBaseline=dict(block=scored_block, supply=start),
                burnVotes=burn_votes, maintenance=maintenance, newMiner=dict(role="new-miner", uid=incoming, enrollment=enrolled),
                burnEpochs=burn_epochs, resumedTask=task, resumedSubmissions=answers, resumedGrades=grades,
                resumedWeights=votes, resumedEpoch=resumed)
