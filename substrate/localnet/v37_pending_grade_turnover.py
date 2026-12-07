"""Test pending delegated grades through private v37 work-key rotation and actual UID reuse.

Run each scenario with a separate wallet home on the same disposable five-node launcher.
The validator scenario turns over the committing participant. The miner scenario turns over
its scored destination while the signer and delegate keep their original authorizations.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import tempfile
from urllib.parse import urlsplit

from private_worker_payout import Chain, ROOT, cli, save, wait_for
from sdk_wallet import extrinsic_bytes, local, require
from signature_rehearsal.run import verify_checkpoint
from silt_weight_commits import fields_from_file, save_reveal, weight_hash

CODE = "0xef402870d8e93f291b1eb17d3d31512c64fd40f80075fe2bf7046fd2f3a99638"
OLD = "validator/default"
NEW = "successor/default"
ENTRANT = "entrant/default"
DELEGATE = "delegate/default"
MINER = "miner/default"
NO_GRANT = "account is not this hotkey's weight delegate on this mechanism"
RETIRED_KEY = "reveal hotkey not enrolled"
NO_COMMITMENT = "no unexpired matching weight commitment"


def run(network, home, wallet, executable, scenario):
    symbol = "TURN" if scenario == "validator" else "TARGET"
    asset = list(symbol.encode())
    meta = json.loads((network / "network.json").read_bytes())
    endpoint = urlsplit(meta["endpoint"])
    require(meta["ready"] and meta["chain_id"].startswith("silt_private_") and meta["transport"] == "pq-tls-v1"
            and endpoint.scheme == "https" and endpoint.hostname == "127.0.0.1", "expected isolated private launcher")
    cert = network / meta["rpc_certificate"]
    require(hashlib.sha256(cert.read_bytes()).hexdigest() == meta["transport_pins"]["observer:rpc"], "wrong RPC certificate")
    os.environ.update(SILT_RPC_CERT=str(cert), SILT_PQ_RPC_BIN=str(wallet.with_name("silt-pq-rpc")))
    chain = Chain(str(wallet), meta["endpoint"], meta["genesis"])
    genesis = chain.genesis
    start = chain.head()[1]
    version = chain.call("state_getRuntimeVersion", start)
    require((version["specName"], version["specVersion"]) == ("silt-pq", 37) and
            chain.call("state_getStorageHash", "0x3a636f6465", start) == CODE, "wrong v37 runtime code")
    home.mkdir(parents=True, exist_ok=True, mode=0o700)
    state = home / "turnover.json"
    report = json.loads(state.read_bytes()) if state.exists() else dict(
        genesis=genesis, runtimeCode=CODE, runtime=37, scenario=scenario, asset=symbol, nodeImage=meta["image"], rpcTransport=meta["transport"],
        accounts={}, funding={}, transactions={}, boundaries={}, settlements={})
    require(report["genesis"] == genesis and report["asset"] == symbol, "restore the matching wallet workspace")
    report["scenario"] = scenario
    report["gradeFixture"] = dict(method="manual salted commitment", weights=[[2, 65535]], mechanism=0)
    txs, boundaries = report["transactions"], report["boundaries"]

    def persist():
        save(state, report)

    def command(role, *args):
        return cli([executable, "--json", "--home", home / "wallets", "--rpc", chain.endpoint,
                    "--genesis", genesis, "--wallet-bin", wallet, "-w", role, *args])

    def raw(role):
        return list(bytes.fromhex(report["accounts"][role]["account"]))

    def addr(role):
        return report["accounts"][role]["address"]

    def key(role):
        pieces = role.split("/")
        folder = home / "wallets/accounts" / pieces[0]
        return (folder if len(pieces) == 1 else folder / "hotkeys" / pieces[1]) / "wallet.key"

    def query(tag, block=None, **fields):
        return chain.query({tag: dict(asset=asset, **fields)}, block)

    def native(who, block):
        return chain.query({"Account": {"account": who}}, block)

    def record(tag, response):
        block, height = response["block"], response["height"]
        require(response["finalized"] and chain.head()[0] >= height and
                chain.call("chain_getBlockHash", height) == block, "unfinalized " + tag)
        body = chain.call("chain_getBlock", block)["block"]
        hashes = ["0x" + hashlib.blake2b(extrinsic_bytes(e), digest_size=32).hexdigest() for e in body["extrinsics"]]
        require(hashes.count(response["extrinsic_hash"]) == 1, "signed bytes absent from block")
        receipt = response["receipt"]
        row = dict(height=height, block=block, parent=body["header"]["parentHash"], extrinsic=response["extrinsic_hash"],
                   signer=bytes(receipt["account"]).hex(), nonce=receipt["nonce"], fee=receipt["fee"],
                   error=bytes(receipt["error"]).decode() if receipt["error"] is not None else None)
        require(native(receipt["account"], block)["nonce"] == receipt["nonce"] + 1 and
                native(receipt["account"], row["parent"])["nonce"] == receipt["nonce"], "unexpected signer nonce")
        txs[tag] = row
        persist()
        print(tag, height, row["error"] or "finalized", flush=True)
        return row

    def perform(tag, role, *args):
        row = txs.get(tag) or record(tag, command(role, *args, "--yes"))
        require(row["error"] is None, tag + ": " + str(row["error"]))
        return row

    def dispatch(tag, role, action, *, error=None):
        if tag not in txs:
            height, block = chain.head()
            signed = local(wallet, "sign", key(role), data=dict(genesis=genesis, nonce=native(raw(role), block)["nonce"],
                            action={"Paid": {"fee": "Native", "call": {"Epoch": action}}}))
            chain.submit(signed)
            record(tag, chain.wait(signed, height, parent=block))
        row = txs[tag]
        require(row["signer"] == bytes(raw(role)).hex() and row["error"] == error, tag + ": " + str(row["error"]))
        if error:
            delta = native(raw(role), row["parent"])["free"] - native(raw(role), row["block"])["free"]
            require(delta == row["fee"] == 1_000_000, "unexpected fee on failed reveal")
        return row

    for role in ("owner", "validator", "miner", "successor", "entrant", "delegate"):
        if not (home / "wallets/accounts" / role / "account.json").exists():
            command(role, "wallet", "create", "--unencrypted")
        for ref in (role, role + "/default"):
            if ref not in report["accounts"]:
                account = command(ref, "wallet", "show")
                report["accounts"][ref] = {k: account[k] for k in ("address", "account")}
    persist()
    burn = int(command("owner", "subnet", "create-cost")["burn_grains"])
    amounts = {"owner": burn + 100_000_000, "validator": 55_000_000, "entrant": 55_000_000,
               OLD: 40_000_000, NEW: 40_000_000, MINER: 20_000_000, DELEGATE: 55_000_000, ENTRANT: 40_000_000}
    if scenario == "miner":
        amounts["miner"] = 45_000_000
    for role, amount in amounts.items():
        if role in report["funding"]:
            continue
        def budgets():
            at = chain.head()[1]
            return {r: native(list(bytes.fromhex(meta["nodes"][r]["account"])), at)["free"] for r in ("v1","v2","v3","v4")}
        candidates = wait_for(budgets, lambda f: max(f.values()) >= amount + 1_000_000, "private sponsor")
        sponsor = max(candidates, key=candidates.get)
        response = cli([ROOT / "silt-testnet", "cli", "--node", sponsor, "--", "--json", "transfer",
                        f"{amount//10**9}.{amount%10**9:09}", "--to", addr(role), "--yes"],
                       env={**os.environ, "SILT_TESTNET_HOME": str(network)})
        require(response["finalized"] and response["receipt"]["error"] is None, "funding failed")
        report["funding"][role] = dict(amount=amount, extrinsic=response["extrinsic_hash"], block=response["block"])
        persist()

    perform("create", "owner", "subnet", "create", symbol, "--mode", "Yuma", "--tempo", 12, "--permits", 3)
    netuid = query("Netuid")
    require(netuid is not None, "subnet registration missing")
    report["netuid"] = netuid
    # Isolate the participant under test as the single candidate under the ordinary replacement policy.
    if scenario == "validator":
        perform("registerValidator", "validator", "subnet", "register", "--netuid", netuid)
        perform("prepareMiner", "owner", "subnet", "prepare-hotkey", symbol, addr(MINER))
        perform("acceptMiner", MINER, "subnet", "accept-hotkey", symbol, addr("owner"))
    else:
        perform("prepareValidator", "owner", "subnet", "prepare-hotkey", symbol, addr(OLD))
        perform("acceptValidator", OLD, "subnet", "accept-hotkey", symbol, addr("owner"))
        perform("registerMiner", "miner", "subnet", "register", "--netuid", netuid)
    policy = perform("replacementPolicy", "owner", "subnet", "set-roster-policy", symbol, "--capacity", 3,
                     "--when-full", "replace", "--immunity-blocks", 0, "--protect-owner-uids", 2)
    roster = query("Neurons", policy["block"])
    require(len(roster) == 3 and roster[1]["hotkey"] == raw(OLD) and roster[2]["hotkey"] == raw(MINER)
            and roster[2 if scenario == "validator" else 1]["coldkey"] == raw("owner"), "unexpected initial UID mapping")
    operator = roster[1]["account"]
    stable = local(wallet, "decode-address", bytes(operator).hex())["address"]
    perform("start", "owner", "sudo", "start", "--netuid", netuid)
    perform("enableManual", "owner", "subnet", "schedule-commit-reveal", symbol, "--period", 1)
    if "stakeValidator" not in txs:
        wait_for(lambda: query("Holding", account=raw("owner"))["balance"], lambda n: n >= 100_000_000, "owner balance")
    stake_owner = "owner"
    if scenario == "validator":
        stake_owner = "validator"
        perform("fundValidatorStake", "owner", "subnet", "transfer-alpha", symbol, "0.1", "--to", addr(stake_owner))
    perform("stakeValidator", stake_owner, "subnet", "stake", symbol, addr(OLD), "0.1")

    def snapshot(at, ids):
        members = query("MechanismEpoch", at, mechanism=0)["members"]
        return dict(roster=[dict(uid=n["uid"], operator=bytes(n["account"]).hex(), hot=bytes(n["hotkey"]).hex(),
                                 cold=bytes(n["coldkey"]).hex(), weights=members[n["uid"]]["weights"],
                                 registered=members[n["uid"]]["registered"], updated=members[n["uid"]]["updated"],
                                 permitted=members[n["uid"]]["permitted"])
                            for n in query("Neurons", at)],
                    queues={name: query("WeightCommitments", at, validator=ident)["commits"] for name, ident in ids.items()},
                    grants={h: (lambda d: bytes(d).hex() if d else None)(query("MechWeightDelegate", at, mechanism=0, hotkey=raw(h)))
                            for h in (OLD, NEW, ENTRANT)})

    def boundary(name, row, operators):
        before = snapshot(row["parent"], operators)
        after = snapshot(row["block"], operators)
        boundaries[name] = dict(height=row["height"], block=row["block"], parent=row["parent"], before=before, after=after)
        persist()
        return before, after

    def readiness(op):
        def state_at_tip():
            _, at = chain.head()
            entry = query("MechanismEpoch", at, mechanism=0)["members"][1]
            return entry["permitted"] and entry["account"] == op and query("WeightCommitments", at, validator=op)["policy"]["period"] == 1
        wait_for(state_at_tip, bool, "grading permit and manual policy")

    def grant(tag, hotkey):
        return perform(tag, hotkey, "weights", "delegate", "set", "--netuid", netuid, "--delegate", addr(DELEGATE))

    def prepare(tag, target):
        file = home / (tag + ".reveal.json")
        ident = bytes(raw(target))
        return fields_from_file(file, ident) if file.exists() else save_reveal(file, ident, [2], [65535], 0)

    def commit(tag, target, op):
        fields = prepare(tag, target)
        digest = list(weight_hash(netuid, fields))
        row = dispatch(tag, DELEGATE, {"CommitMechanismWeightsFor": dict(asset=asset, mechanism=0, hotkey=raw(target), commit_hash=digest)})
        queued = query("WeightCommitments", row["block"], validator=op)
        entry, = [c for c in queued["commits"] if c["hash"] == digest]
        require(row["height"] == entry["height"] and queued["policy"]["period"] == 1, "missing manual commitment")
        row["commitment"] = entry
        persist()
        return row

    def reveal(tag, signer, target, source, error=None):
        fields = {k: v for k, v in source.items() if k != "hotkey"}
        action = {"RevealMechanismWeightsFor": dict(asset=asset, mechanism=0, hotkey=raw(target), **fields)} if signer == DELEGATE else {
            "RevealWeights": dict(asset=asset, hotkey=raw(target), **fields)}
        return dispatch(tag, signer, action, error=error)

    def window(op, commitment):
        wait_for(lambda: query("WeightCommitments", validator=op)["policy"]["epoch"],
                 lambda epoch: epoch >= commitment["commitment"]["epoch"] + 1, "manual reveal epoch")

    def confirm_window(tag, op, commitment):
        row = txs[tag]
        policy = query("WeightCommitments", row["block"], validator=op)["policy"]
        required = commitment["commitment"]["epoch"] + policy["period"]
        require(policy["epoch"] == required, "control outside the original reveal window: " + tag)
        row.update(revealEpoch=policy["epoch"], originalRevealEpoch=required)
        persist()

    def settle(tag, after, active_operator, expected_weights, positive, previous_operator=None):
        cfg = query("SubnetEpoch", after["block"])
        threshold = cfg["through"] + cfg["config"]["tempo"]
        wait_for(lambda: chain.head()[0], lambda h: h >= threshold, "next finalized settlement")
        block = chain.call("chain_getBlockHash", threshold)
        parent = chain.call("chain_getHeader", block)["parentHash"]
        epoch = query("SubnetEpoch", block)["last"]
        member = query("MechanismEpoch", parent, mechanism=0)["members"][1]
        require(epoch["through"] == threshold and member["account"] == active_operator
                and member["weights"] == expected_weights, "wrong grade or settlement boundary")
        rewards = {bytes(a).hex(): dict(mining=m, dividend=d) for a, m, d in epoch["payouts"]}
        members = query("Neurons", parent)
        miner = members[2]["account"]
        mining = rewards[bytes(miner).hex()]["mining"]
        require((mining > 0 if positive else mining == 0) and sum(v["mining"] + v["dividend"] for v in rewards.values())
                + epoch["owner_reward"] == epoch["issued"], "unexpected payout under stored grade")
        require(bytes(raw(DELEGATE)).hex() not in rewards, "delegate received a participant payout")
        if previous_operator:
            require(bytes(previous_operator).hex() not in rewards, "evicted operator received a participant payout")
        # Holdings plus all self-cold/operator staking positions isolate reward from routing into stake.
        positions = {}
        for cold in {bytes(n["coldkey"]) for n in members}:
            def units(at):
                return query("Holding", at, account=list(cold))["balance"] + sum(
                    query("SubnetPosition", at, holder=list(cold), validator=n["account"])["stake"] for n in members)
            earned = sum(sum(rewards[bytes(n["account"]).hex()].values()) for n in members if bytes(n["coldkey"]) == cold)
            if cold == bytes(raw("owner")):
                earned += epoch["owner_reward"]
            before, current = units(parent), units(block)
            require(current - before == earned, "payout does not reconcile to participant balances")
            positions[cold.hex()] = dict(before=before, after=current, credited=earned)
        report["settlements"][tag] = dict(height=threshold, block=block, parent=parent, issued=epoch["issued"],
            ownerReward=epoch["owner_reward"], row=member["weights"], updated=member["updated"], minerUid=2,
            minerOperator=bytes(miner).hex(), minerHotkey=bytes(members[2]["hotkey"]).hex(),
            minerReward=mining, payouts=rewards, holderTotals=positions)
        if previous_operator:
            retired, = [n for n in roster if n["account"] == previous_operator]
            def former_balance(at):
                return dict(liquid=query("Holding", at, account=retired["coldkey"])["balance"],
                            oldPool=query("SubnetPosition", at, holder=retired["coldkey"], validator=previous_operator)["stake"])
            previous, current = former_balance(parent), former_balance(block)
            require(previous == current, "departing holder received a credit on its retired position")
            report["settlements"][tag]["retired"] = dict(operator=bytes(previous_operator).hex(),
                coldkey=bytes(retired["coldkey"]).hex(), before=previous, after=current, credited=0)
        persist()
        print("settled", tag, threshold, "miner", mining, flush=True)

    if "originalGrant" not in txs:
        readiness(operator)
    grant("originalGrant", OLD)
    def validator_turnover():
        perform("prepareRotation", "validator", "subnet", "prepare-hotkey", symbol, addr(NEW), "--operator", stable)
        first = commit("pendingBeforeRotation", OLD, operator)
        rotated = perform("acceptRotation", NEW, "subnet", "accept-hotkey", symbol, addr("validator"))
        before, after = boundary("rotation", rotated, {"validator": operator})
        require(before["queues"]["validator"] == [first["commitment"]] and not after["queues"]["validator"]
                and before["grants"][OLD] == after["grants"][NEW] == bytes(raw(DELEGATE)).hex()
                and after["grants"][OLD] is None and before["roster"][1]["operator"] == after["roster"][1]["operator"]
                and before["roster"][1]["hot"] == bytes(raw(OLD)).hex() and after["roster"][1]["hot"] == bytes(raw(NEW)).hex()
                and after["roster"][1]["weights"] == [], "rotation failed to isolate pending grades")
        window(operator, first)
        old_fields = prepare("pendingBeforeRotation", OLD)
        reveal("oldDelegateOriginalTarget", DELEGATE, OLD, old_fields, NO_GRANT)
        reveal("retiredSignerOriginalCommit", OLD, OLD, old_fields, RETIRED_KEY)
        reveal("movedDelegateOldCommit", DELEGATE, NEW, old_fields, NO_COMMITMENT)
        reveal("rotatedSignerOldCommit", NEW, NEW, old_fields, NO_COMMITMENT)
        for tag in ("oldDelegateOriginalTarget", "retiredSignerOriginalCommit", "movedDelegateOldCommit", "rotatedSignerOldCommit"):
            confirm_window(tag, operator, first)
        settle("firstAfterRotation", rotated, operator, [], False)

        good = commit("freshAfterRotation", NEW, operator)
        window(operator, good)
        good_reveal = reveal("freshDelegatedReveal", DELEGATE, NEW, prepare("freshAfterRotation", NEW))
        require(query("WeightCommitments", good_reveal["block"], validator=operator)["commits"] == [], "fresh reveal remained queued")
        settle("freshRotationGrade", good_reveal, operator, [[2,65535]], True)

        pending = commit("pendingBeforeEviction", NEW, operator)
        replaced = perform("entrantReusesValidatorUid", "entrant", "subnet", "register", "--netuid", netuid)
        entrant = query("Neurons", replaced["block"])[1]["account"]
        before, after = boundary("eviction", replaced, {"formerValidator":operator,"entrant":entrant})
        require(before["roster"][1]["uid"] == after["roster"][1]["uid"] == 1 and operator != entrant
                and before["roster"][1]["hot"] == bytes(raw(NEW)).hex() and after["roster"][1]["hot"] == bytes(raw(ENTRANT)).hex()
                and before["roster"][1]["weights"] == [[2,65535]] and not after["roster"][1]["weights"]
                and before["queues"]["formerValidator"] == [pending["commitment"]]
                and all(not q for q in after["queues"].values()) and all(v is None for v in after["grants"].values()),
                "real UID eviction did not clear the departing grade, pending commitment and authority")
        window(entrant, pending)
        old_fields = prepare("pendingBeforeEviction", NEW)
        reveal("evictedSignerOldCommit", NEW, NEW, old_fields, RETIRED_KEY)
        reveal("oldDelegateEvictedTarget", DELEGATE, NEW, old_fields, NO_GRANT)
        reveal("oldDelegateEntrantTarget", DELEGATE, ENTRANT, old_fields, NO_GRANT)
        reveal("entrantCannotRevealOld", ENTRANT, ENTRANT, old_fields, NO_COMMITMENT)
        for tag in ("evictedSignerOldCommit", "oldDelegateEvictedTarget", "oldDelegateEntrantTarget", "entrantCannotRevealOld"):
            confirm_window(tag, entrant, pending)
        settle("firstAfterUidReplacement", replaced, entrant, [], False, operator)
        perform("fundEntrantStake", "owner", "subnet", "transfer-alpha", symbol, "0.1", "--to", addr("entrant"))
        perform("stakeEntrant", "entrant", "subnet", "stake", symbol, addr(ENTRANT), "0.1")
        if "entrantGrant" not in txs:
            readiness(entrant)
        grant("entrantGrant", ENTRANT)
        reveal("freshGrantCannotRevealOld", DELEGATE, ENTRANT, old_fields, NO_COMMITMENT)
        good = commit("entrantFreshCommit", ENTRANT, entrant)
        window(entrant, good)
        end = reveal("entrantFreshReveal", DELEGATE, ENTRANT, prepare("entrantFreshCommit", ENTRANT))
        settle("freshEntrantGrade", end, entrant, [[2,65535]], True, operator)
        return report["settlements"]["freshEntrantGrade"]

    def miner_turnover():
        original = roster[2]["account"]
        old_pool = local(wallet, "decode-address", bytes(original).hex())["address"]
        perform("proposeMinerRotation", "miner", "subnet", "prepare-hotkey", symbol, addr(NEW), "--operator", old_pool)
        first = commit("pendingBeforeMinerRotation", OLD, operator)
        rotated = perform("acceptMinerRotation", NEW, "subnet", "accept-hotkey", symbol, addr("miner"))
        before, after = boundary("scoredMinerRotation", rotated, {"validator": operator})
        require(before["queues"] == after["queues"] == {"validator": [first["commitment"]]}
                and before["grants"][OLD] == after["grants"][OLD] == bytes(raw(DELEGATE)).hex()
                and before["roster"][2]["operator"] == after["roster"][2]["operator"] == bytes(original).hex()
                and before["roster"][2]["registered"] == after["roster"][2]["registered"] < first["height"]
                and before["roster"][2]["hot"] == bytes(raw(MINER)).hex() and after["roster"][2]["hot"] == bytes(raw(NEW)).hex(),
                "scored miner rotation changed its operator or validator authority")
        window(operator, first)
        accepted = reveal("revealAcrossMinerRotation", DELEGATE, OLD, prepare("pendingBeforeMinerRotation", OLD))
        confirm_window("revealAcrossMinerRotation", operator, first)
        require(not query("WeightCommitments", accepted["block"], validator=operator)["commits"], "successful reveal still queued")
        settle("scoredMinerRotation", accepted, operator, [[2, 65535]], True)
        record = report["settlements"]["scoredMinerRotation"]
        require(record["minerOperator"] == bytes(original).hex() and record["minerHotkey"] == bytes(raw(NEW)).hex(),
                "rotation payout did not reach the continuing operator")

        pending = commit("pendingBeforeScoredUidReuse", OLD, operator)
        reused = perform("entrantReusesMinerUid", "entrant", "subnet", "register", "--netuid", netuid)
        entrant = query("Neurons", reused["block"])[2]["account"]
        before, after = boundary("scoredMinerUidReuse", reused, {"validator": operator})
        require(before["queues"] == after["queues"] == {"validator": [pending["commitment"]]}
                and before["grants"][OLD] == after["grants"][OLD] == bytes(raw(DELEGATE)).hex()
                and before["roster"][1]["weights"] == [[2, 65535]] and not after["roster"][1]["weights"]
                and before["roster"][2]["uid"] == after["roster"][2]["uid"] == 2 and original != entrant
                and before["roster"][2]["registered"] < pending["height"] < after["roster"][2]["registered"] == reused["height"]
                and before["roster"][2]["operator"] == bytes(original).hex() and after["roster"][2]["hot"] == bytes(raw(ENTRANT)).hex(),
                "scored UID turnover failed to isolate the old grade")
        window(operator, pending)
        fields = prepare("pendingBeforeScoredUidReuse", OLD)
        for tag, signer in (("delegateCannotRedirectToEntrant", DELEGATE), ("validatorCannotRedirectToEntrant", OLD)):
            failed = reveal(tag, signer, OLD, fields, "weight target must be registered before the commitment block")
            confirm_window(tag, operator, pending)
            state_before, state_after = boundary(tag, failed, {"validator": operator})
            require(state_before["queues"] == state_after["queues"] == {"validator": [pending["commitment"]]}
                    and state_before["roster"][1]["weights"] == state_after["roster"][1]["weights"] == [],
                    "failed reveal changed the grade or consumed the commitment")
        settle("firstAfterScoredUidReuse", reused, operator, [], False, original)
        good = commit("freshForNewMiner", OLD, operator)
        window(operator, good)
        accepted = reveal("freshForNewMinerReveal", DELEGATE, OLD, prepare("freshForNewMiner", OLD))
        require(not query("WeightCommitments", accepted["block"], validator=operator)["commits"], "old commitment survived fresh reveal")
        settle("gradedEntrant", accepted, operator, [[2, 65535]], True, original)
        own = commit("freshForRegisteredSigner", OLD, operator)
        window(operator, own)
        signed = reveal("registeredValidatorFreshReveal", OLD, OLD, prepare("freshForRegisteredSigner", OLD))
        confirm_window("registeredValidatorFreshReveal", operator, own)
        require(not query("WeightCommitments", signed["block"], validator=operator)["commits"], "registered hotkey failed to consume its pending grade")
        settle("registeredSignerGradedEntrant", signed, operator, [[2, 65535]], True, original)
        return report["settlements"]["registeredSignerGradedEntrant"]

    end = validator_turnover() if scenario == "validator" else miner_turnover()
    body = chain.call("chain_getBlock", end["block"])
    certificate, = [extrinsic_bytes(data) for engine, data in body["justifications"] if extrinsic_bytes(engine) == b"SILT"]
    with tempfile.TemporaryDirectory(dir=home) as tmp:
        votes = verify_checkpoint(chain, end["height"], end["block"], body, Path(tmp))
    require(all(len(votes[p]) >= 3 and set(votes[p].values()) == {65} for p in ("prepare","commit")), "wrong finality")
    require(chain.call("state_getStorageHash", "0x3a636f6465", end["block"]) == CODE, "runtime changed")
    report["finality"] = dict(block=end["block"], height=end["height"], votes=votes,
                              certificateSha256=hashlib.sha256(certificate).hexdigest())
    report["passed"] = True
    persist()
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for field in ("network", "home", "wallet", "cli", "output"):
        parser.add_argument("--" + field, type=Path, required=True)
    parser.add_argument("--scenario", choices=("validator", "miner"), default="validator")
    args = parser.parse_args()
    os.umask(0o077)
    save(args.output, run(args.network.resolve(), args.home.resolve(), args.wallet.resolve(), args.cli.resolve(), args.scenario))
