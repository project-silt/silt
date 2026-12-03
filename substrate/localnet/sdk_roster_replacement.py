"""Exercise full-roster admission, protected UIDs and retained alpha on a disposable SDK node."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from sdk_graded_work import ROOT, practice_node, wait_for
from sdk_wallet import require
from sdk_custody import audit


def exercise(chain, operator, meta, home):
    symbol = "SEATS"
    asset = list(symbol.encode())
    grain = 10**9
    fee = 10**7

    def cli(role, *args):
        cmd = [sys.executable, str(ROOT / "substrate/clients/siltcli"), "--wallet-bin", chain.wallet,
               "--home", str(home / "wallets"), "--rpc", chain.endpoint, "--genesis", chain.genesis,
               "--json", "--account", role, *args]
        return json.loads(subprocess.check_output(cmd, text=True, timeout=120))

    roles = {"operator": operator}
    for role in ["cold", "hot", "worker", "entrant"]:
        roles[role] = cli(role, "wallet", "create", "--unencrypted")

    def acct(role):
        return list(bytes.fromhex(roles[role]["account"]))

    def key(role):
        return home / "wallets/accounts" / role / "wallet.key"

    def ecall(family, name, fields):
        return {"Paid": {"fee": "Native", "call": {family: {name: fields}}}}

    def query(kind, block, **fields):
        return chain.query({kind: dict(asset=asset, **fields)}, block)

    def state():
        h, block = chain.head()
        return h, block, query("SubnetEpoch", block)

    for role in ("cold", "hot", "worker", "entrant"):
        chain.send(key("operator"), {"Transfer": {"to": acct(role), "amount": grain // 4}})

    cfg = dict(mode="Null", tempo=6, permits=1, activity_cutoff=100, bonds_moving_average=975000,
               kappa=32767, bonds_penalty=0)
    rules = dict(policy={"Epoch": {"config": cfg}}, split=dict(miner=4100, reviewers=4100, owner=1800),
                 admission={"Fee": {"asset": "Silt", "amount": fee, "capacity": 3}})
    registered = chain.send(key("operator"), ecall("Subnet", "Register", dict(
        id=asset, rules=rules, fixed=False, lot_size=1, max_burn=grain, bootstrap_miner=None)))
    cli("operator", "subnet", "set-roster-policy", symbol, "--capacity", "3", "--when-full", "replace",
        "--immunity-blocks", "200", "--protect-owner-uids", "1")
    claimed = cli("operator", "subnet", "claim-uid", symbol, "--max-admission", "0.01")
    wait_for(state, lambda row: row[2]["members"][0]["permitted"] and row[2]["last"]
             and row[2]["last"]["issued"] > 0, "funded Null validator")
    cli("cold", "subnet", "prepare-hotkey", symbol, roles["hot"]["address"])
    old = cli("hot", "subnet", "claim-uid", symbol, "--coldkey", roles["cold"]["address"], "--max-admission", "0.01")
    old_id = query("SubnetEpoch", old["block"])["members"][1]["account"]
    cli("worker", "subnet", "claim-uid", symbol, "--max-admission", "0.01")
    incumbent = lambda hash: query("SubnetPosition", hash, holder=acct("cold"), validator=old_id)["stake"]

    def attempt(max_fee):
        return chain.send(key("entrant"), ecall("Subnet", "RegisterUid", dict(
            id=asset, version=query("Subnet", chain.head()[1])["subnet"]["version"],
            coldkey=None, proof_nonce=None, max_admission=max_fee)))

    def refuses(max_fee, message):
        _, block = chain.head()
        balance = chain.query({"Account": {"account": acct("entrant")}}, block)
        try:
            attempt(max_fee)
        except ValueError as err:
            require(message in str(err).lower(), "unexpected refusal: " + str(err))
        else:
            raise ValueError("admission unexpectedly succeeded")
        _, block = chain.head()
        after = chain.query({"Account": {"account": acct("entrant")}}, block)
        delta_nonce = after["nonce"] - balance["nonce"]
        dispatch_fee = query_fee() if delta_nonce else 0
        require(delta_nonce in (0, 1) and balance["free"] - after["free"] == dispatch_fee,
                "failed registration charged more than its ordinary transaction fee")
        require(query("SubnetEpoch", block)["members"][1]["account"] == old_id, "failed admission evicted someone")

        return dispatch_fee

    def query_fee():
        return chain.query("Supply", chain.head()[1])["fee"]

    rejected_fees = [refuses(fee, "immun"), refuses(fee - 1, "maximum")]
    grade = cli("operator", "subnet", "weights", symbol, "1=65535")
    wait_for(state, lambda row: row[2]["last"]["through"] > grade["height"] and incumbent(row[1]) > 0,
             "miner's alpha funded at its coldkey")
    grade = cli("operator", "subnet", "weights", symbol, "2=65535")
    latest = wait_for(state, lambda row: row[2]["last"]["through"] > grade["height"] and
                      dict(query("NeuronMetrics", row[1]))[1]["emission"] < dict(query("NeuronMetrics", row[1]))[2]["emission"],
                      "UID 1 has lower settled emission than UID 2")
    eligible = cli("operator", "subnet", "set-roster-policy", symbol, "--capacity", "3", "--when-full", "replace",
                   "--protect-owner-uids", "1", "--immunity-blocks", "0")
    before = incumbent(eligible["block"])
    entered = cli("entrant", "subnet", "claim-uid", symbol, "--max-admission", "0.01")
    block = entered["block"]
    rows = query("SubnetEpoch", block)["members"]
    require([r["account"] for r in rows] == [acct("operator"), acct("entrant"), acct("worker")],
            "replacement chose the wrong participant")
    require(not query("Holding", block, account=acct("hot"))["registered_miner"]
            and query("Holding", block, account=acct("entrant"))["registered_miner"]
            and query("Subnet", block)["subnet"]["occupied"] == 3, "fee gate and epoch roster diverged")
    after = incumbent(block)
    require(after >= before > 0 and query("SubnetPosition", block, holder=acct("entrant"), validator=old_id)["stake"] == 0,
            "replacing the UID changed asset ownership")
    claims = audit(chain.endpoint, str(Path(chain.wallet).with_name("silt-custody")), entered["height"])
    require(claims["block"] == block, "custody checked a different block")
    # Restore the retired cold/hot pair, then exercise the public Bittensor-style
    # childkey API using that linked work key and the same coldkey-backed position.
    from silt_subtensor import SiltSubtensor
    cli("cold", "subnet", "prepare-hotkey", symbol, roles["hot"]["address"])
    restored = cli("hot", "subnet", "claim-uid", symbol, "--coldkey", roles["cold"]["address"], "--max-admission", "0.01")
    require(any(m and m["account"] == old_id for m in query("SubnetEpoch", restored["block"])["members"]),
            "linked hotkey did not recover its original operator")
    public = SiltSubtensor(chain.endpoint, chain.genesis, chain.wallet)
    netuid = query("Netuid", restored["block"])
    require(public.get_mechanism_count(netuid) == 1, "wrong active mechanism count")
    source, target = roles["operator"]["address"], roles["hot"]["address"]
    configured = public.set_children(key("operator"), netuid, source, [(0.25, target)], raise_error=True)
    at = configured.receipt["height"]
    links, eligible_at = public.get_children_pending(hotkey=source, netuid=netuid, block=at)
    require(links == [(0.25, target)] and eligible_at > at, "pending childkeys used the wrong identity or boundary")
    wait_for(state, lambda row: row[2]["through"] >= eligible_at, "childkey activation")
    ok, live, err = public.get_children(source, netuid)
    require(ok and not err and live == links and public.get_children_pending(source, netuid) == ([], 0),
            "public childkey activation disagrees with the scheduled graph")
    return dict(genesis=chain.genesis, image=meta["image"], runtime=chain.call("state_getRuntimeVersion", block)["specVersion"],
                childkeys=dict(reenrolledAt=restored["height"], pendingAt=at, effectiveEpochEnd=eligible_at,
                               parentUid=0, childWorkKeyRestored=True, fraction=0.25),
                subnet=symbol, registeredAt=registered["height"], ownerUidAt=claimed["height"],
                linkedUidAt=old["height"], fundedGateFeeGrains=fee, immunityBlocked=True, maxFeeBlocked=True, rejectedTxFeesInSiltGrains=rejected_fees,
                lastScoreHeight=latest[2]["last"]["through"], replacementHeight=entered["height"], replacementBlock=block,
                retainedColdkeyStakeBefore=before, retainedColdkeyStakeAfter=after,
                replacementStakeInFormerPool=0, protectedOwnerUid=0, replacedUid=1, custody=claims["subnets"][symbol])


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--image", required=True)
    p.add_argument("--wallet", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    args = p.parse_args()
    require(not args.output.exists(), "choose a new receipt path")
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="silt-admission-") as d:
        home = Path(d).resolve() / "chain"
        with practice_node(home, args.image, args.wallet.resolve()) as (chain, operator, meta):
            result = exercise(chain, operator, meta, home)
            args.output.write_text(json.dumps(result, indent=2) + "\n")
            print(f"Finalized immune and replacement checks at height {result['replacementHeight']}", flush=True)


if __name__ == "__main__":
    main()
