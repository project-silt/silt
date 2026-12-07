"""Stop the most-backed signer on a disposable four-validator chain and audit the finalized payouts."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from sdk_funded_localnet import launch_funded_localnet
from sdk_cli_nominator import observed_receipt
from sdk_docker import REWARD, ROOT, STOP, common_hash, docker, parallel, require, wait
from sdk_signer_rewards_observer import commit_signers
from silt_cli_status import Scale, consensus
from silt_nominations import elected_exposures
from silt_rewards import staking_share

# FRAME key, twox_128("SiltStake") ++ twox_128("Sessions"). SCALE Session { first_pos, installed }.
SESSIONS_KEY = "0x61a3bae22957dc8798f9a6d0137886b0028685274e698e781f7f2766cba0cc83"
NOMINATION = 500_000_000


def session(chain, block):
    row = Scale(chain.call("state_getStorage", SESSIONS_KEY, block))
    first, installed = row.number(4), row.number(8)
    row.finish()
    return dict(firstPosHeight=first, installedGeneration=installed)


def credit(chain, account, block):
    row = Scale(chain.call("state_call", "SiltApi_staking_reward", "0x" + account, block))
    amount = row.number(8)
    row.finish()
    return amount


def confirmed(chain, height):
    require(chain.head()[0] >= height, "observer has not finalized this height")
    return chain.call("chain_getBlockHash", height)


def committee_at(chain, block, version):
    state = consensus(chain, block)
    backing = {key: sum(owners.values()) for key, owners in elected_exposures(chain, block).items()}
    require(state["pos"] and len(backing) == 4 and backing == state["committee"], "unexpected elected backing")
    equal = version >= 30
    if equal:
        require(chain.call("state_call", "SiltFinalityApi_equal_votes", "0x", block) == "0x01",
                "equal votes inactive at this finalized electorate")
    return dict(block=block, session=session(chain, block), backingGrains=backing,
                votingRule="equalSeats" if equal else "stakeWeighted",
                voteUnits={account: 1 for account in backing} if equal else backing,
                minimumSigners=state["minSigners"], minimumSigningStakeGrains=state["minSigningStakeGrains"])


def qualify_backers(chain, backers, target):
    height, block = chain.head()
    # A subsidy reflects the parent's certificate. Wait for all three backers to have
    # actually earned from the same elected signer before taking that signer offline.
    elected = elected_exposures(chain, block)
    if any(elected.get(target, {}).get(account) != NOMINATION for account in backers):
        return None
    earnings = {account: credit(chain, account, block) for account in backers}
    if not all(earnings.values()):
        return None
    return dict(height=height, block=block, creditGrains=earnings)


def positions(chain, accounts, block):
    def one(account):
        funds = chain.query({"Account": {"account": list(bytes.fromhex(account))}}, block)
        return dict(freeGrains=funds["free"], selfBondGrains=funds["stake"]["bonded"],
                    nominationGrains=(funds["stake"]["nomination"] or [0])[0])
    return dict(zip(accounts, parallel(accounts, one)))


def payout_block(chain, height, previous, accounts, fees=0):
    block = confirmed(chain, height)
    body = chain.call("chain_getBlock", block)["block"]
    require(body["header"]["parentHash"] == previous and int(body["header"]["number"], 16) == height,
            "disconnected canonical ancestry")
    parent_header = chain.call("chain_getHeader", previous)
    electorate = parent_header["parentHash"]
    _, signers = commit_signers(body["extrinsics"][0])
    eligible = elected_exposures(chain, electorate)
    signing_exposure = {key: eligible[key] for key in signers}
    actual = {a: credit(chain, a, block) for a in accounts}
    payout = REWARD + fees
    require(sum(actual.values()) == payout and
            all(actual[a] == staking_share(a, signing_exposure, payout) for a in accounts),
            f"staking payments differ from the verified signers and their backing at {height}")
    return dict(height=height, block=block, parent=previous, electorate=electorate, signers=signers,
                paidGrains=actual, session=session(chain, block)["installedGeneration"])


def rehearse(home, image, wallet, version):
    with launch_funded_localnet(home, image, wallet, expected_version=version) as (chain, funder, meta):
        operators, observer = meta["validators"], meta["observer"]
        target, online = operators[0], operators[1:] + [observer]
        all_nodes = [*operators, observer]
        cli = [sys.executable, str(ROOT / "substrate/clients/siltcli"), "--wallet-bin", str(wallet),
               "--home", str(home / "wallets"), "--genesis", chain.genesis, "--rpc", chain.endpoint, "--json"]

        def run(*args):
            return json.loads(subprocess.check_output([*cli, *args], text=True, timeout=180))

        deposits = {}
        for name in ("backer-a", "backer-b", "backer-c"):
            holder = run("--account", name, "wallet", "create", "--unencrypted")
            funding = observed_receipt(observer, run("transfer", "0.55", "--to", holder["address"]), funder["account"])
            staking = observed_receipt(observer, run("--account", name, "nominate", "0.5", target.address), holder["account"])
            deposits[holder["account"]] = dict(funding=funding, nomination=staking)
        backers = list(deposits)
        accounts = [n.account for n in operators] + backers
        require(len(set([*accounts, funder["account"]])) == 8, "validator and holder wallets must be independent")
        warm = wait("all three nominators earned from the largest elected validator",
                    lambda: qualify_backers(chain, backers, target.account), 240)
        electorate = committee_at(chain, warm["block"], version)
        economic, voting = electorate["backingGrains"], electorate["voteUnits"]
        online_keys = {n.account for n in operators if n is not target}
        require(economic[target.account] == 1_650_000_000 and sum(economic.values()) == 2_100_000_000 and
                len(online_keys) >= electorate["minimumSigners"] and
                sum(economic[k] for k in online_keys) >= electorate["minimumSigningStakeGrains"],
                "outage setup must isolate the relative voting threshold")
        require((3 * sum(voting[k] for k in online_keys) > 2 * sum(voting.values())) == (version >= 30),
                "unexpected relative quorum")
        report = dict(scope="Fresh local Docker chain with four elected signers, three nominator wallets and an archive observer.",
                      runtimeVersion=version, image=meta["image"],
                      runtimeWasmSha256=docker("run", "--rm", "--network", "none", meta["image"], "sha256sum",
                                             "/usr/local/share/silt/runtime.wasm").split()[0],
                      launch=meta["launch"], target=target.account, deposits=deposits,
                      enrolledPayout=warm, electorate=electorate)
        displayed = run("validators")
        cli_electorate = committee_at(chain, displayed["block"], version)
        cli_votes = {row["signingAccount"]: row["voteWeight"] for row in displayed["validators"]}
        cli_backing = {row["signingAccount"]: row["backingGrains"] for row in displayed["validators"]}
        require(displayed["finalized"] and displayed["signingRule"] == cli_electorate["votingRule"] and
                cli_votes == cli_electorate["voteUnits"] == voting and displayed["totalVoteWeight"] == sum(voting.values())
                and cli_backing == cli_electorate["backingGrains"] == economic,
                "siltcli voting power or economic backing differs from finalized runtime state")
        report["cliValidators"] = dict(height=displayed["height"], block=displayed["block"], rule=displayed["signingRule"],
                                       totalVoteWeight=displayed["totalVoteWeight"], voteWeights=cli_votes,
                                       backingGrains=cli_backing)
        # Wait for one block whose parent had all four signatures and the fully backed slate.
        # Validate its credits separately so a wrong payout fails at the first eligible block.
        def all_four():
            height, block = chain.head()
            body = chain.call("chain_getBlock", block)["block"]
            parent = body["header"]["parentHash"]
            _, signers = commit_signers(body["extrinsics"][0])
            if set(signers) != set(economic):
                return None
            slate = chain.call("chain_getHeader", parent)["parentHash"]
            exposure = elected_exposures(chain, slate)
            if any(exposure.get(target.account, {}).get(owner) != NOMINATION for owner in backers):
                return None
            return height, parent

        height, parent = wait("four signatures with fully elected backing", all_four)
        paid = payout_block(chain, height, parent, accounts)
        group = sum(paid["paidGrains"][owner] for owner in [target.account, *backers])
        report["allSignedPayout"] = dict(**paid, groupPaidGrains=group,
                                        groupBackingGrains=economic[target.account],
                                        totalBackingGrains=sum(economic.values()), subsidyGrains=REWARD)
        target.inside("python3", "-c", STOP)
        docker("stop", "--time", "1", target.name)
        running = lambda: docker("inspect", "--format", "{{.State.Running}}", target.name)
        require(running() == "false", "validator should be offline")
        stopped = max(parallel(online, lambda n: n.best()))
        print(f"v{version} stopped validator with 1.65 of 2.10 SILT elected backing at or before block {stopped}.", flush=True)

        if version == 29:
            time.sleep(3)  # Allow pre-shutdown messages to settle.
            start = chain.head()
            begin = time.monotonic()
            time.sleep(18)
            require(chain.head() == start and common_hash(online, start[0]) == start[1] and running() == "false",
                    "legacy weighted finality advanced with less than two-thirds of the stake")
            report["outage"] = dict(stoppedByHeight=stopped, elapsedSeconds=round(time.monotonic()-begin, 2),
                                    heldFinalizedHeight=start[0], heldFinalizedHash=start[1])
            end, last = start
        else:
            # A signature sent just before stopping can still pay in the first child.
            # The second child onwards can only contain fresh votes by the remaining nodes.
            end = stopped + 18
            wait("three validators finalized across a new session while the fourth was offline",
                 lambda: min(parallel(online, lambda n: n.final())) >= end, 300)
            baseline = confirmed(chain, stopped + 1)
            before = positions(chain, accounts, baseline)
            rows, last = [], baseline
            totals = dict.fromkeys(accounts, 0)
            for height in range(stopped + 2, end + 1):
                row = payout_block(chain, height, last, accounts)
                require(set(row["signers"]) == online_keys, f"unexpected votes while offline at {height}")
                for account, amount in row["paidGrains"].items():
                    totals[account] += amount
                supply = chain.query("Supply", row["block"])
                terminal = meta["launch"]["finalMiningHeight"]
                require(supply["pow"] == REWARD * terminal and supply["pos"] == REWARD * (height - terminal),
                        f"historical issuance mismatch at {height}")
                row.update(posIssuedGrains=supply["pos"])
                last = row["block"]
                rows.append(row)
            after = positions(chain, accounts, last)
            for a in accounts:
                require(after[a]["freeGrains"] - before[a]["freeGrains"] == totals[a] and
                        after[a]["selfBondGrains"] == before[a]["selfBondGrains"] and
                        after[a]["nominationGrains"] == before[a]["nominationGrains"],
                        "wallet balance delta disagrees with observed credits or principal")
            post = committee_at(chain, last, version)
            require(post["session"]["installedGeneration"] > session(chain, baseline)["installedGeneration"] and
                    post["backingGrains"] == economic and post["voteUnits"] == voting and
                    all(after[a]["nominationGrains"] == NOMINATION and totals[a] == 0 for a in backers) and
                    totals[target.account] == 0 and all(totals[a] > 0 for a in online_keys) and
                    running() == "false" and common_hash(online, end) == last,
                    "outage did not preserve backed principal, progress and payout across the election")
            report["outage"] = dict(stoppedByHeight=stopped, balanceBaselineHeight=stopped + 1,
                                    balanceBaselineHash=baseline, agreeingOnlineNodes=len(online), balancesBefore=before,
                                    balancesAfter=after, totalPaidGrains=totals, committeeAfter=post, blocks=rows)
            print(f"Three signers and observer finalized through {end}; balances and every signer payout reconcile.", flush=True)

        restart_tip = max(parallel(online, lambda n: n.best()))
        docker("start", target.name)
        target.start()
        def resumed_payment():
            paid = qualify_backers(chain, backers, target.account)
            if not paid or paid["height"] < restart_tip + 2:
                return None
            inherent = chain.call("chain_getBlock", paid["block"])["block"]["extrinsics"][0]
            _, signers = commit_signers(inherent)
            require(target.account in signers, "returned validator's backers were paid without its signature")
            return dict(**paid, signers=signers)
        resumed = wait("restarted validator signed fresh blocks and its backers resumed earning", resumed_payment, 240)
        recovered = max(restart_tip + 6, resumed["height"])
        wait("five nodes finalized after restarting the original validator",
             lambda: min(parallel(all_nodes, lambda n: n.final())) >= recovered, 240)
        require(common_hash(all_nodes, end) == last, "a returning validator disagreed at the outage checkpoint")
        blocks = []
        terminal = meta["launch"]["finalMiningHeight"]
        for height in range(end + 1, recovered + 1):
            block = confirmed(chain, height)
            header = chain.call("chain_getHeader", block)
            require(header["parentHash"] == last, "chain history changed after restart")
            supply = chain.query("Supply", block)
            require(supply["pow"] == REWARD * terminal and supply["pos"] == REWARD * (height - terminal),
                    "resumed chain has missing or duplicated issuance")
            blocks.append(dict(height=height, block=block, posIssuedGrains=supply["pos"]))
            last = block
        require(common_hash(all_nodes, recovered) == last, "five nodes disagree after syncing")
        report["restart"] = dict(bestAtRestart=restart_tip, agreeingNodes=len(all_nodes), samePeerIdentity=True,
                                 returnedSignerPayment=resumed, blocks=blocks)
        return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", type=int, choices=(29, 30, 31, 32), default=32, help="v29 runs the weighted negative control")
    parser.add_argument("--image", help="override the version's default local Docker image")
    parser.add_argument("--wallet", type=Path, required=True, help="path to the native silt-wallet executable")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    image = args.image or {29: "silt-sdk:instant-exit-v29", 30: "silt-sdk:equal-votes-v30", 31: "silt-sdk:key-migration-v31",
                           32: "silt-sdk:quantum-accounts-v32"}[args.version]
    with tempfile.TemporaryDirectory() as temp:
        receipt = rehearse(Path(temp) / "chain", image, args.wallet.resolve(), args.version)
    args.output.write_text(json.dumps(receipt, indent=2) + "\n")
    print(f"Wrote the v{args.version} outage and recovery results.", flush=True)
