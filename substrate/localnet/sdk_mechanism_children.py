"""Two grading mechanisms and a child validator on an isolated, funded NPoS node."""

import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from sdk_graded_work import ROOT, practice_node
from personal_rehearsal import wait_for
from sdk_custody import audit
from sdk_wallet import local, require
from silt_subtensor import SiltSubtensor

ASSET = list(b"DUAL")


def exercise(chain, ident, meta, home):
    parent_key = home / "wallets/accounts/operator/wallet.key"
    parent = list(bytes.fromhex(ident["account"]))

    def q(name, block, **fields):
        return chain.query({name: dict(asset=ASSET, **fields)}, block)

    def send(key, name, **fields):
        return chain.send(
            key,
            {
                "Paid": {
                    "fee": "Native",
                    "call": {"Epoch": {name: dict(asset=ASSET, **fields)}},
                }
            },
        )

    def state():
        height, block = chain.head()
        return height, block, q("SubnetEpoch", block)

    def cli(*args):
        return json.loads(
            subprocess.check_output(
                [
                    sys.executable,
                    str(ROOT / "substrate/clients/siltcli"),
                    "--wallet-bin",
                    str(chain.wallet),
                    "--rpc",
                    chain.endpoint,
                    "--genesis",
                    chain.genesis,
                    "--home",
                    str(home / "wallets"),
                    "--json",
                    "subnet",
                    *args,
                ],
                text=True,
            )
        )

    def worker(name):
        key = home / (name + ".key")
        address = local(chain.wallet, "keygen", key)
        account = list(bytes.fromhex(address["account"]))
        chain.send(parent_key, {"Transfer": {"to": account, "amount": 15_000_000}})
        send(key, "Enroll")
        return key, account

    cli(
        "create",
        "DUAL",
        "--mode",
        "Null",
        "--tempo",
        "10",
        "--permits",
        "1",
        "--lot-grains",
        "1",
        "--max-burn",
        "1",
    )
    send(parent_key, "Enroll")
    # Let the parent earn real alpha before delegating its scoring weight.
    wait_for(
        state,
        lambda row: row[2]["last"] and row[2]["last"]["issued"] > 0,
        "funded parent",
    )
    child_key, child = worker("child")
    _, a = worker("miner-a")
    _, b = worker("miner-b")
    pre_split = chain.head()[0]
    cli("set-mechanisms", "DUAL", "70,30")
    child_address = local(chain.wallet, "decode-address", bytes(child).hex())["address"]
    parent_address = local(chain.wallet, "decode-address", bytes(parent).hex())[
        "address"
    ]
    cli("set-children", "DUAL", parent_address, child_address + "=100")
    send(child_key, "SetChildTake", operator=child, take=16384)
    wait_for(
        state,
        lambda row: (
            q("Mechanisms", row[1])["split"] == [45875, 19660]
            and q("ChildKeys", row[1], operator=child)["active"]["take"] == 16384
            and row[2]["members"][1]["permitted"]
        ),
        "both scoring lanes and child permit active",
    )
    send(child_key, "SetWeights", weights=[[2, 65535]])
    submitted = send(
        child_key,
        "SetMechanismWeights",
        mechanism=1,
        version_key=0,
        weights=[[3, 65535]],
    )
    # Compare ratios from the actual signed u16 split, including the rounding grain for lane zero.
    shares = cli("mechanisms", "DUAL")["split"]
    miner_total = 10 * 250_000_000 * 41 // 100
    second = miner_total * shares[1] // 65535
    miner_expected = [0, 0, miner_total - second, second]
    height, block, s = wait_for(
        state,
        lambda row: (
            row[2]["last"]["through"] > submitted["height"]
            and [v[1] for v in row[2]["last"]["payouts"]] == miner_expected
        ),
        "independent miner grades paid",
    )
    height = s["last"]["through"]
    block = chain.call("chain_getBlockHash", height)
    last = q("SubnetEpoch", block)["last"]
    previous = chain.call("chain_getHeader", block)["parentHash"]
    wallets = [parent, child, a, b]
    own = {tuple(m["account"]): m["stake"] for m in q("Neurons", previous)}
    stake = [own[tuple(key)] for key in wallets]
    pooled = stake[0] + stake[1]
    effective = [0, pooled, *stake[2:]]
    dividends = [0] * len(effective)
    for budget in (miner_total - second, second):
        before = 0
        for i in range(len(effective)):
            after = budget * sum(effective[: i + 1]) // sum(effective)
            dividends[i] += after - before
            before = after
    returned = (dividends[1] * stake[0] // pooled) * (65535 - 16384) // 65535
    require(returned > 0, "expected a return to the parent pool")
    dividends[0] += returned
    dividends[1] -= returned
    require(
        [v[2] for v in last["payouts"]] == dividends,
        "child or parent received wrong dividend",
    )
    require(
        last["issued"] == last["scheduled"] == 2_500_000_000
        and sum(miner_expected) + sum(dividends) + last["owner_reward"]
        == last["issued"],
        "incorrect combined issuance",
    )
    client = SiltSubtensor(chain.endpoint, chain.genesis, str(chain.wallet))
    netuid = q("Netuid", block)
    require(
        client.get_mechanism_emission_split(netuid, block=pre_split) is None
        and client.get_mechanism_count(netuid, block=pre_split) == 1,
        "historical DUAL split differs from the implicit single-mechanism default",
    )
    sdk_split = client.get_mechanism_emission_split(netuid, block=height)
    require(
        sdk_split == [70, 30]
        and client.get_mechanism_count(netuid, block_hash=block) == 2,
        "stock SDK mechanism terms differ from the active DUAL split",
    )
    for mechanism, target in enumerate((2, 3)):
        rows = dict(client.weights(netuid, block=height, mechid=mechanism))
        require(rows[1] == [(target, 65535)], "client confused the two sets of grades")
    for mechanism, target in enumerate((2, 3)):
        terms = q("MechanismTerms", block, mechanism=mechanism)
        graph = client.metagraph(netuid, block=height, mechid=mechanism)
        require(
            graph.payout_grains[target] == sum(terms["payouts"][target][1:]),
            "metagraph displayed a payout from the wrong mechanism",
        )
        require(
            terms["through"] == height,
            "mechanism terms have a different settlement height",
        )
        require(
            terms["payouts"][target][1] == miner_expected[target],
            "incorrect per-mechanism payout",
        )
        require(
            sum(paid[1] for paid in terms["payouts"]) == terms["miner_budget"],
            "miner budget discrepancy",
        )
    custody = audit(
        chain.endpoint, str(Path(chain.wallet).with_name("silt-custody")), height
    )["subnets"]["DUAL"]
    from silt_timed_grades import seal, relay_one
    from sdk_timed_grades import PULSE

    # Switch on encrypted grading without disabling either mechanism. Replay uses a
    # documented historical beacon signature to exercise decryption entirely offline.
    cli("schedule-commit-reveal", "DUAL", "--period", "1")
    wait_for(
        state,
        lambda r: (
            q("WeightCommitments", r[1], validator=child)["policy"]["period"] == 1
        ),
        "reveal policy activation",
    )
    envelope = seal(
        chain.genesis, netuid, child, [2], [65535], 0, PULSE["round"], mechanism=1
    )
    commit = send(child_key, "MechanismGrade", mechanism=1, grade={"Timed": envelope})

    def open_window(row):
        pending = q("MechanismCommitments", row[1], mechanism=1, operator=child)
        return (
            pending["envelope"]
            and pending["policy"]["epoch"] == pending["envelope"]["reveal_epoch"]
        )

    wait_for(state, open_window, "secondary reveal window")
    require(
        q("TimedGrade", chain.head()[1], operator=child) is None,
        "secondary envelope appeared on primary mechanism",
    )
    relayed = relay_one(
        chain,
        parent_key,
        ASSET,
        netuid,
        child,
        lambda _, call: {"Paid": {"fee": "Native", "call": {"Epoch": call}}},
        lambda _: PULSE["signature"],
        mechanism=1,
    )
    require(
        relayed
        and dict(client.weights(netuid, block=relayed["height"], mechid=1))[1]
        == [(2, 65535)],
        "secondary reveal not applied",
    )
    require(
        relay_one(chain, parent_key, ASSET, netuid, child, lambda *_: None, mechanism=1)
        is None,
        "secondary envelope replayed",
    )
    cli("set-children", "DUAL", parent_address)
    wait_for(
        state,
        lambda row: q("ChildKeys", row[1], operator=parent)["active"]["children"] == [],
        "child relationship removed",
    )
    return dict(
        runtime=chain.call("state_getRuntimeVersion", block)["specVersion"],
        image=meta["image"],
        genesis=chain.genesis,
        netuid=netuid,
        paidAt=height,
        paidBlock=block,
        split=shares,
        sdkSplitPercent=sdk_split,
        ownAlphaStakeBefore=stake,
        scoringStake=effective,
        miners=miner_expected,
        dividends=dividends,
        childTakeU16=16384,
        returnedToParent=returned,
        owner=last["owner_reward"],
        grossIssuedThisEpoch=last["issued"],
        custody=custody,
        childrenCleared=True,
        secondaryTimedCommit=commit["height"],
        secondaryTimedReveal=relayed["height"],
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--image", required=True)
    p.add_argument("--wallet", required=True, type=Path)
    p.add_argument("--output", required=True, type=Path)
    args = p.parse_args()
    require(not args.output.exists(), "choose a new receipt path")
    with tempfile.TemporaryDirectory(prefix="silt-dual-") as temp:
        home = Path(temp).resolve() / "chain"
        with practice_node(home, args.image, args.wallet.resolve()) as (
            chain,
            ident,
            meta,
        ):
            result = exercise(chain, ident, meta, home)
            with args.output.open("x") as f:
                json.dump(result, f, indent=2)
                f.write("\n")
            print(
                f"Verified separate grade rows, one issuance, and {result['returnedToParent']} dividend grains returned to parent.",
                flush=True,
            )
