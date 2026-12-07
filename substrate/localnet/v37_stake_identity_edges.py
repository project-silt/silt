"""Run staking, fee, work-key and UID replacement checks on a fresh private Silt v37."""

import argparse
import hashlib
import json
import os
import subprocess
import tempfile
from collections.abc import Callable
from dataclasses import dataclass
from decimal import Decimal
from pathlib import Path
from urllib.parse import urlsplit

from private_worker_payout import ROOT, Chain, save, wait_for
from sdk_wallet import extrinsic_bytes, local, require
from signature_rehearsal.run import verify_checkpoint

ASSET = list(b"EDGES")
SYMBOL = "EDGES"
UNIT = 10**9


@dataclass
class RegisteredSubnet:
    meta: dict
    report: dict
    checkpoint: Path
    chain: Chain
    uid: int
    operator: list
    stable: str
    identity: Callable
    address: Callable
    native: Callable
    query: Callable
    cli: Callable
    signed: Callable
    command: Callable
    refuse: Callable
    track: Callable


def paid(family, variant, **fields):
    return {"Paid": {"fee": "Native", "call": {family: {variant: fields}}}}


def registered_subnet(network, home, wallet, executable, scenario, *, expected_versions=(37,)):
    meta = json.loads((network / "network.json").read_bytes())
    require(
        meta["ready"]
        and meta["chain_id"].startswith("silt_private_")
        and meta.get("transport") == "pq-tls-v1"
        and urlsplit(meta["endpoint"]).hostname == "127.0.0.1"
        and urlsplit(meta["endpoint"]).scheme == "https",
        "expected an isolated PQ private launcher",
    )
    cert = network / meta["rpc_certificate"]
    require(
        hashlib.sha256(cert.read_bytes()).hexdigest() == meta["transport_pins"]["observer:rpc"],
        "wrong RPC pin",
    )
    os.environ["SILT_RPC_CERT"] = str(cert)
    os.environ.setdefault("SILT_PQ_RPC_BIN", str(wallet.with_name("silt-pq-rpc")))
    chain = Chain(str(wallet), meta["endpoint"], meta["genesis"])
    vertex = chain.call("state_getRuntimeVersion", chain.head()[1])
    require(vertex["specName"] == "silt-pq" and vertex["specVersion"] in expected_versions,
            "wrong chain runtime")
    home.mkdir(mode=0o700, parents=True, exist_ok=True)
    checkpoint = home / "operations.json"
    report = (
        json.loads(checkpoint.read_text())
        if checkpoint.exists()
        else {
            "scenario": scenario,
            "genesis": chain.genesis,
            "nodeImage": meta["image"],
            "runtime": vertex["specVersion"],
            "runtimeCode": chain.call("state_getStorageHash", "0x3a636f6465", chain.genesis),
            "rpcTransport": meta["transport"],
            "cliSha256": hashlib.sha256(executable.read_bytes()).hexdigest(),
            "walletSha256": hashlib.sha256(wallet.read_bytes()).hexdigest(),
            "accounts": {},
            "funding": {},
            "cases": {},
        }
    )
    require(
        (report["genesis"], report["scenario"]) == (chain.genesis, scenario),
        "wallet state is for a different rehearsal",
    )
    cases = report["cases"]

    def call(role, *args):
        return subprocess.run(
            [
                str(v)
                for v in (
                    executable,
                    "--json",
                    "--home",
                    home / "wallets",
                    "--rpc",
                    chain.endpoint,
                    "--genesis",
                    chain.genesis,
                    "--wallet-bin",
                    wallet,
                    "--account",
                    role,
                    *args,
                )
            ],
            check=False,
            capture_output=True,
            text=True,
            timeout=160,
        )

    def cli(role, *args):
        p = call(role, *args)
        require(p.returncode == 0, p.stderr or p.stdout)
        return json.loads(p.stdout)

    rolenames = ("owner", "miner", "trader", "entrant", "successor")
    for role in rolenames:
        folder = home / "wallets" / "accounts" / role
        if not (folder / "account.json").exists():
            cli(role, "wallet", "create", "--unencrypted")
        for name in (role, role + "/default"):
            if name not in report["accounts"]:
                report["accounts"][name] = {
                    k: v for k, v in cli(name, "wallet", "show").items() if k in ("account", "address")
                }
    save(checkpoint, report)

    def identity(role):
        return list(bytes.fromhex(report["accounts"][role]["account"]))

    def address(role):
        return report["accounts"][role]["address"]

    def key(role):
        parts = role.split("/")
        root = home / "wallets/accounts" / parts[0]
        return (root if len(parts) == 1 else root / "hotkeys" / parts[1]) / "wallet.key"

    def native(role, at):
        return chain.query({"Account": {"account": identity(role)}}, at)

    def q(name, at=None, **args):
        return chain.query({name: dict(asset=ASSET, **args)}, at)

    def save_case(label, entry):
        cases[label] = entry
        save(checkpoint, report)
        print(label, entry.get("height"), entry.get("error") or entry["stage"], flush=True)
        return entry

    def track(label, role, tx, observe=None):
        receipt = tx["receipt"]
        reason = bytes(receipt["error"]).decode() if receipt["error"] is not None else None
        at = tx["block"]
        parent = chain.call("chain_getHeader", at)["parentHash"]
        require(
            tx["finalized"]
            and chain.head()[0] >= tx["height"]
            and chain.call("chain_getBlockHash", tx["height"]) == at,
            "unfinalized transaction",
        )
        require(receipt["account"] == identity(role), "unexpected signer")
        before, after = native(role, parent), native(role, at)
        fee = receipt["fee"]
        require(
            after["nonce"] == before["nonce"] + 1 and receipt["nonce"] == before["nonce"], "unexpected nonce"
        )
        if reason:
            require(before["free"] - after["free"] == fee, "failed dispatch changed free balance beyond fee")
        item = {
            "stage": "finalized dispatch",
            "signer": role,
            "height": tx["height"],
            "block": at,
            "parent": parent,
            "extrinsicHash": tx["extrinsic_hash"],
            "error": reason,
            "fee": fee,
            "before": {k: before[k] for k in ("free", "nonce")},
            "after": {k: after[k] for k in ("free", "nonce")},
        }
        if observe:
            item["stateBefore"], item["stateAfter"] = observe(parent), observe(at)
        return save_case(label, item)

    def signed(label, role, action, observe=None):
        if label in cases:
            return cases[label]
        h, block = chain.head()
        signed_call = local(
            wallet,
            "sign",
            key(role),
            data={"genesis": chain.genesis, "nonce": native(role, block)["nonce"], "action": action},
        )
        chain.submit(signed_call)
        return track(label, role, chain.wait(signed_call, h, parent=block), observe)

    def command(label, role, *args, observe=None):
        if label not in cases:
            track(label, role, cli(role, *args, "--yes"), observe)
        row = cases[label]
        require(row["error"] is None, label)
        return row

    def refuse(label, role, *args):
        if label not in cases:
            b = chain.head()[1]
            before = native(role, b)
            p = call(role, *args, "--yes")
            after_hash = chain.head()[1]
            after = native(role, after_hash)
            require(
                p.returncode == 1
                and "usage:" not in (p.stderr or p.stdout)
                and (before["free"], before["nonce"]) == (after["free"], after["nonce"]),
                "expected uncharged CLI refusal",
            )
            message = (p.stderr or p.stdout).strip().splitlines()[-1]
            save_case(
                label,
                {
                    "stage": "client refusal",
                    "signer": role,
                    "error": message,
                    "fee": 0,
                    "before": {k: before[k] for k in ("free", "nonce")},
                    "after": {k: after[k] for k in ("free", "nonce")},
                    "beforeBlock": b,
                    "afterBlock": after_hash,
                },
            )
        return cases[label]

    vals = {r: list(bytes.fromhex(meta["nodes"][r]["account"])) for r in ("v1", "v2", "v3", "v4")}

    def budgets():
        at = chain.head()[1]
        return {r: chain.query({"Account": {"account": a}}, at)["free"] for r, a in vals.items()}

    quote = cli("owner", "subnet", "create-cost")
    for role, amount in (
        ("owner", int(quote["burn_grains"]) + 110_000_000),
        ("miner", 36_000_000),
        ("miner/default", 25_000_000),
        ("trader", 80_000_000),
        ("entrant", 25_000_000),
        ("successor/default", 25_000_000),
    ):
        if role in report["funding"]:
            continue
        eligible = wait_for(
            budgets, lambda e, target=amount: max(e.values()) > target + 1_000_000, "local test funds"
        )
        sponsor = max(eligible, key=eligible.get)
        p = subprocess.run(
            [
                str(ROOT / "silt-testnet"),
                "cli",
                "--node",
                sponsor,
                "--",
                "--json",
                "transfer",
                str(Decimal(amount) / UNIT),
                "--to",
                address(role),
                "--yes",
            ],
            env=dict(os.environ, SILT_TESTNET_HOME=str(network)),
            check=False,
            capture_output=True,
            text=True,
            timeout=180,
        )
        require(p.returncode == 0, p.stderr)
        tx = json.loads(p.stdout)
        require(tx["finalized"] and tx["receipt"]["error"] is None, "funding failed")
        report["funding"][role] = {
            "sponsor": sponsor,
            "amount": amount,
            "block": tx["block"],
            "extrinsicHash": tx["extrinsic_hash"],
        }
        save(checkpoint, report)

    command(
        "registerSubnet",
        "owner",
        "subnet",
        "create",
        SYMBOL,
        "--mode",
        "Yuma",
        "--tempo",
        "12",
        "--permits",
        "1",
        "--lot-grains",
        "1000",
    )
    uid = q("Netuid")
    require(uid == 1, "use a fresh isolated network")
    command("registerMiner", "miner", "subnet", "register", "--netuid", uid)
    command(
        "setCapacity",
        "owner",
        "subnet",
        "set-roster-policy",
        SYMBOL,
        "--capacity",
        "2",
        "--when-full",
        "replace",
        "--immunity-blocks",
        "0",
        "--protect-owner-uids",
        "1",
    )
    command("start", "owner", "sudo", "start", "--netuid", uid)
    old = q("Neurons", cases["registerMiner"]["block"])[1]
    require(
        old["hotkey"] == identity("miner/default") and old["coldkey"] == identity("miner"),
        "wrong registered participant",
    )
    operator = old["account"]
    stable = local(wallet, "decode-address", bytes(operator).hex())["address"]
    return RegisteredSubnet(
        meta,
        report,
        checkpoint,
        chain,
        uid,
        operator,
        stable,
        identity,
        address,
        native,
        q,
        cli,
        signed,
        command,
        refuse,
        track,
    )


def run(network, home, wallet, executable):
    fixture = registered_subnet(
        network,
        home,
        wallet,
        executable,
        "Silt subnet stake, chain exit, hotkey rotation and UID replacement",
    )
    report, meta = fixture.report, fixture.meta
    cases, uid, operator, stable = report["cases"], fixture.uid, fixture.operator, fixture.stable
    identity, address, native, q = fixture.identity, fixture.address, fixture.native, fixture.query
    command, signed, refuse = fixture.command, fixture.signed, fixture.refuse
    trader = identity("trader")

    def positions(at):
        return {
            "stake": q("SubnetPosition", at, holder=trader, validator=operator)["stake"],
            "liquid": q("Holding", at, account=trader)["balance"],
        }

    def roster(at):
        return [
            {
                "uid": row["uid"],
                "operator": bytes(row["account"]).hex(),
                "hot": bytes(row["hotkey"]).hex(),
                "cold": bytes(row["coldkey"]).hex(),
            }
            for row in q("Neurons", at)
        ]

    def directory(at):
        return dict(roster=roster(at), **positions(at))

    def buy(n):
        return paid(
            "Delegation",
            "BuyAndStake",
            asset=ASSET,
            validator=operator,
            amount=n,
            max_price=1000,
            max_spend=n,
        )

    def sell(n):
        return paid("Delegation", "WithdrawAndSell", asset=ASSET, validator=operator, amount=n, min_price=500)

    def failed(label, role, action, observe):
        tx = signed(label, role, action, observe)
        require(
            tx["error"] and tx["stateBefore"] == tx["stateAfter"] and tx["fee"] == 1_000_000,
            "expected a paid failure preserving state: " + label,
        )
        return tx

    ref = ["--netuid", uid, "--hotkey", address("miner/default")]
    refuse("emptyBookCLI", "trader", "stake", "add", *ref, "--amount", "0.01")
    failed("emptyBookDispatch", "trader", buy(10_000_000), positions)
    refuse("noStakeCLI", "trader", "stake", "remove", *ref, "--amount", "0.005")
    failed("noStakeDispatch", "trader", sell(5_000_000), positions)
    wait_for(
        lambda: q("Holding", account=identity("owner"))["balance"],
        lambda b: b >= 120_000_000,
        "owner bootstrap liquidity",
    )
    ask = paid("Market", "PassiveSell", asset=ASSET, quantity=100_000_000, price=1000)
    require(signed("makerAsk", "owner", ask)["error"] is None, "no ask")
    refuse("overBalanceCLI", "trader", "stake", "add", *ref, "--amount", "0.09")
    failed("overBalanceDispatch", "trader", buy(90_000_000), positions)
    add = command("buyAndStake", "trader", "stake", "add", *ref, "--amount", "0.01", observe=positions)
    require(
        add["stateAfter"]["stake"] - add["stateBefore"]["stake"] == 10_000_000
        and add["before"]["free"] - add["after"]["free"] == 10_000_000 + add["fee"],
        "wrong successful stake",
    )
    refuse("noBidCLI", "trader", "stake", "remove", *ref, "--amount", "0.004")
    failed("noBidDispatch", "trader", sell(4_000_000), positions)
    require(
        signed(
            "makerBid", "owner", paid("Market", "PassiveBuy", asset=ASSET, quantity=20_000_000, price=500)
        )["error"]
        is None,
        "no bid",
    )
    refuse("overPositionCLI", "trader", "stake", "remove", *ref, "--amount", "0.015")
    failed("overPositionDispatch", "trader", sell(15_000_000), positions)
    removed = command(
        "withdrawAndSell", "trader", "stake", "remove", *ref, "--amount", "0.004", observe=positions
    )
    require(
        removed["stateBefore"]["stake"] - removed["stateAfter"]["stake"] == 4_000_000
        and removed["after"]["free"] - removed["before"]["free"] == 2_000_000 - removed["fee"],
        "wrong successful withdrawal",
    )
    new = identity("successor/default")
    rotation = paid("Epoch", "PrepareHotkey", asset=ASSET, hotkey=new, operator=operator)
    failed("foreignRotation", "trader", rotation, directory)
    command(
        "proposeRotation",
        "miner",
        "subnet",
        "prepare-hotkey",
        SYMBOL,
        address("successor/default"),
        "--operator",
        stable,
        observe=directory,
    )
    failed(
        "wrongRotationAcceptance",
        "miner/default",
        paid("Epoch", "AcceptHotkey", asset=ASSET, coldkey=identity("miner")),
        directory,
    )
    rotated = command(
        "acceptRotation",
        "successor/default",
        "subnet",
        "accept-hotkey",
        SYMBOL,
        address("miner"),
        observe=directory,
    )
    before, after = rotated["stateBefore"], rotated["stateAfter"]
    require(
        before["roster"][1]["operator"] == after["roster"][1]["operator"] == bytes(operator).hex()
        and before["roster"][1]["hot"] != after["roster"][1]["hot"] == bytes(new).hex()
        and before["roster"][1]["cold"] == after["roster"][1]["cold"] == bytes(identity("miner")).hex()
        and before["stake"] == after["stake"] > 0,
        "rotation changed UID or pool",
    )
    grant = paid("Epoch", "SetMechWeightDelegate", asset=ASSET, mechanism=0, delegate=trader)
    failed("retiredKeyCannotAct", "miner/default", grant, directory)
    accepted = signed("replacementKeyCanAct", "successor/default", grant, directory)
    require(
        accepted["error"] is None
        and q("MechWeightDelegate", accepted["block"], mechanism=0, hotkey=new) == trader,
        "replacement work key failed",
    )
    replaced = command(
        "replaceAtCapacity", "entrant", "subnet", "register", "--netuid", uid, observe=directory
    )
    original = replaced["stateBefore"]["roster"]
    current = replaced["stateAfter"]["roster"]
    require(
        len(original) == len(current) == 2
        and original[0] == current[0]
        and original[1]["uid"] == current[1]["uid"] == 1
        and current[1]["hot"] == bytes(identity("entrant/default")).hex()
        and current[1]["operator"] != original[1]["operator"]
        and replaced["stateAfter"]["stake"] == replaced["stateBefore"]["stake"] > 0,
        "UID replacement transferred the old stake or failed",
    )
    failed("evictedKeyCannotAct", "successor/default", grant, directory)
    post = replaced["block"]
    entrant_id = list(bytes.fromhex(current[1]["operator"]))
    zero = q("SubnetPosition", post, holder=trader, validator=entrant_id)["stake"]
    entrant_old = q("SubnetPosition", post, holder=identity("entrant"), validator=operator)["stake"]
    require(
        zero == entrant_old == 0
        and q("MechWeightDelegate", post, mechanism=0, hotkey=identity("entrant/default")) is None,
        "new participant inherited stake or authority",
    )
    report["reusedUid"] = {
        "uid": 1,
        "oldStablePool": stable,
        "newStablePool": local(wallet, "decode-address", bytes(entrant_id).hex())["address"],
        "traderStakeInReplacementPool": zero,
        "replacementClaimInOldPool": entrant_old,
        "successorGrant": None,
        "oldPosition": replaced["stateAfter"]["stake"],
    }
    released = command(
        "withdrawFormerPosition", "trader", "subnet", "withdraw", SYMBOL, stable, "0.006", observe=positions
    )
    require(
        released["stateAfter"]["stake"] == 0
        and released["stateAfter"]["liquid"] - released["stateBefore"]["liquid"] == 6_000_000,
        "old staker could not withdraw units",
    )

    def native_stake(at):
        info = native("trader", at)["stake"]
        return {k: info[k] for k in ("bonded", "nomination", "unlocking")}

    refuse("emptyNativeWithdrawalCLI", "trader", "stake", "withdraw")
    failed(
        "emptyNativeWithdrawalDispatch",
        "trader",
        {"Paid": {"fee": "Native", "call": {"Stake": "Withdraw"}}},
        native_stake,
    )
    amount = 5_000_000
    nomination = command(
        "nominateNative", "trader", "nominate", "0.005", meta["nodes"]["v1"]["address"], observe=native_stake
    )
    require(nomination["stateAfter"]["nomination"][0] == amount, "native nomination missing")
    refuse("oversizedNativeUnbondCLI", "trader", "unbond", "0.015")
    failed(
        "oversizedNativeUnbondDispatch",
        "trader",
        paid("Stake", "UnbondNomination", amount=15_000_000),
        native_stake,
    )
    unbond = command("unbondNative", "trader", "unbond", "0.005", observe=native_stake)
    require(
        not unbond["stateAfter"]["nomination"]
        and unbond["stateAfter"]["unlocking"] == []
        and unbond["after"]["free"] - unbond["before"]["free"] == amount - unbond["fee"],
        "v37 instant exit failed",
    )
    for label, case in cases.items():
        if case["error"] and label in (
            "emptyBookDispatch",
            "noStakeDispatch",
            "overBalanceDispatch",
            "noBidDispatch",
            "overPositionDispatch",
        ):
            book = q("Book", case["parent"])
            require(book == q("Book", case["block"]), "a failed call changed the resting order book")
            case["unchangedOrderBookSha256"] = hashlib.sha256(
                json.dumps(book, sort_keys=True, separators=(",", ":")).encode()
            ).hexdigest()
    return finish(fixture, unbond, home)


def finish(fixture, last, home):
    """Bind every reported submission and the closing finality certificate to the private chain."""
    for label, case in fixture.report["cases"].items():
        if case["stage"] != "finalized dispatch":
            continue
        body = fixture.chain.call("chain_getBlock", case["block"])
        hashes = [
            "0x" + hashlib.blake2b(extrinsic_bytes(x), digest_size=32).hexdigest()
            for x in body["block"]["extrinsics"]
        ]
        require(
            hashes.count(case["extrinsicHash"]) == 1
            and body["block"]["header"]["parentHash"] == case["parent"],
            "could not match the recorded extrinsic against its finalized block: " + label,
        )
    report, chain = fixture.report, fixture.chain
    tip = last["block"]
    with tempfile.TemporaryDirectory(dir=home) as temp:
        report["finality"] = verify_checkpoint(
            chain, last["height"], tip, chain.call("chain_getBlock", tip), Path(temp)
        )
    require(
        all(
            len(report["finality"][phase]) >= 3 and set(report["finality"][phase].values()) == {65}
            for phase in ("prepare", "commit")
        ),
        "wrong private finality signers or suite",
    )
    report["passed"] = True
    save(fixture.checkpoint, report)
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("network", "home", "wallet", "cli", "output"):
        parser.add_argument("--" + arg, type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    save(
        args.output,
        run(args.network.resolve(), args.home.resolve(), args.wallet.resolve(), args.cli.resolve()),
    )
