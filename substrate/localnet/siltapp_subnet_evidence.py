"""Capture public, hash-anchored observations on a disposable Stocktensor chain."""
import json
import os
from hashlib import blake2b
from pathlib import Path
import subprocess
import sys

from sdk_graded_work import ROOT
from sdk_wallet import local, require


def verify_observations(result):
    payout = result["payout"]
    commission = payout["validatorCommission"]
    require(commission["denominator"] == 65535 and 0 <= commission["take"] <= 65535, "commission terms invalid")
    expected = payout["grossValidatorDividend"] * ((commission["take"] << 32) // 65535) >> 32
    require(commission["amountGrains"] == expected == commission["afterGrains"] - commission["beforeGrains"],
            "commission counter, effective rate and dividend must reconcile")
    balances = payout["ownerBalance"]
    require(balances["after"] - balances["before"] == payout["ownerAward"], "owner position mismatch")
    require(result["policy"]["mode"] == "Yuma" and
            [result["policy"][k] for k in ("minerBps", "validatorBps", "ownerBps")] == [4100,4100,1800],
            "unexpected STOCK policy")
    g = result["preGrade"]
    backed = result["receipts"]["back_validator"]
    require(g["height"] == backed["height"] and g["hash"] == backed["block"] and g["gradedRows"] == 0 and
            g["memberCount"] == 2 and g["asks"] == g["bids"] == 0 and
            result["gradeRow"] == [[result["roles"]["miner"]["uid"],65535]], "grade history is inconsistent")
    quiet = result["quietSubnet"]
    require(quiet["netuid"] != result["netuid"] and quiet["ticker"] == "QUIET" and quiet["policy"]["mode"] == "Null" and
            quiet["height"] >= quiet["registration"]["height"] + quiet["policy"]["tempo"] and
            quiet["gradedRows"] == quiet["memberCount"] == quiet["bids"] == quiet["asks"] == 0,
            "expected an unstaffed second subnet at a later finalized height")


def observe(chain, result, home, meta):
    if not chain.endpoint.startswith("http://127.0.0.1:") or not meta.get("validators"):
        raise ValueError("Explorer rehearsal requires a disposable funded localnet")
    asset = list(result["ticker"].encode())
    payout = result["payout"]
    at, parent = payout["hash"], payout["parent"]
    validators = chain.account(result["roles"]["validator"]["staking_address"])
    staker = chain.account(result["staker"])
    miner = chain.account(result["roles"]["miner"]["staking_address"])
    owner = chain.account(result["owner"])
    reads = {}

    def read(name, block, **fields):
        request = {name: fields}
        payload = local(chain.wallet, "query-encode", data=request)
        response = chain.call("state_call", "SiltApi_holder_query", payload, block)
        reads.setdefault(block, {})[payload] = response
        answer = local(chain.wallet, "query-decode", data=response)
        require(name in answer, "Missing " + name + " on disposable archive")
        return answer[name]

    def snapshot(ticker, sn, block):
        token = list(ticker.encode())
        net = read("Subnet", block, asset=token)["subnet"]
        epoch = read("SubnetEpoch", block, asset=token)
        directory = read("SubnetSymbol", block, netuid=sn)
        require(read("Netuid", block, asset=token) == sn and bytes(directory) == bytes(token), "subnet ID changed")
        read("SubnetBurn", block, asset=token)
        read("Mechanisms", block, asset=token)
        read("MechanismEpoch", block, asset=token, mechanism=0)
        book = read("Book", block, asset=token)
        config = net["rules"]["policy"]["Epoch"]["config"]
        split = net["rules"]["split"]
        members = [row for row in epoch["members"] if row]
        return dict(height=int(chain.call("chain_getHeader", block)["number"], 16), hash=block,
                    policy=dict(mode=config["mode"], minerBps=split["miner"], validatorBps=split["reviewers"],
                                ownerBps=split["owner"], tempo=config["tempo"], permits=config["permits"]),
                    memberCount=len(members), gradedRows=sum(bool(m["weights"]) for m in members),
                    bids=len(book["bids"]), asks=len(book["asks"]))

    def pool(block):
        page = read("SubnetValidators", block, asset=asset, after=None, limit=16)
        for i, (identity, record) in enumerate(page["entries"]):
            if list(identity) == validators:
                return page["epoch_takes"][i], record
        raise ValueError("Missing funded validator")

    before_take, before = pool(parent)
    _, after = pool(at)
    require(before_take is not None, "missing effective commission")
    paid = after["commission_earned"] - before["commission_earned"]
    fixed_take = (before_take << 32) // 65535
    require(paid == (fixed_take * payout["grossValidatorDividend"]) >> 32, "commission does not match epoch dividend")
    payout["validatorCommission"] = dict(take=before_take, denominator=65535, amountGrains=paid,
                                         beforeGrains=before["commission_earned"], afterGrains=after["commission_earned"])
    balances = {key: read("Holding", block, asset=asset, account=owner)["balance"]
                for key, block in [("before", parent), ("after", at)]}
    require(balances["after"] - balances["before"] == payout["ownerAward"], "owner reward mismatch")
    payout["ownerBalance"] = balances
    for block in (parent, at):
        read("MinerEpochIncome", block, asset=asset, account=miner)
        read("MinerEpochIncome", block, asset=asset, account=[0] * 32)
        read("SubnetPosition", block, asset=asset, holder=staker, validator=validators)
        snapshot("STOCK", result["netuid"], block)
    established = snapshot("STOCK", result["netuid"], result["receipts"]["register"]["block"])
    result["policy"] = established["policy"]
    pregrade = snapshot("STOCK", result["netuid"], result["receipts"]["back_validator"]["block"])
    require(pregrade["gradedRows"] == pregrade["bids"] == pregrade["asks"] == 0, "expected no grades or orders before work")
    result["preGrade"] = pregrade
    grade = result["receipts"]["grade"]
    e = read("SubnetEpoch", grade["block"], asset=asset)
    result["gradeRow"] = e["members"][result["roles"]["validator"]["uid"]]["weights"]
    require(result["gradeRow"] == [[result["roles"]["miner"]["uid"], 65535]], "weight row changed")
    def save_wire():
        path = os.environ.get("SILTAPP_CAPTURE_RPC")
        if not path:
            return
        def concat(value):
            return blake2b(value, digest_size=16).digest() + value
        ticker = bytes([len(asset) << 2, *asset])
        storage_key = ("0x103ee8456b2bd0d2bfa2115482b2ddc44c72016d74b63ae83d79b02efdb5528e"
                       + (concat(ticker) + concat(bytes(validators))).hex())
        evidence = dict(genesis=chain.genesis, ticker=result["ticker"], netuid=result["netuid"],
                        settlementHash=at, parent=parent, operator=validators, staker=staker,
                        header=chain.call("chain_getHeader", at), reads=reads,
                        block=chain.call("chain_getBlock", at), poolKey=storage_key,
                        poolStorage={h:chain.call("state_getStorage", storage_key, h) for h in (parent, at)})
        output = Path(path)
        temp = output.with_suffix(".tmp")
        temp.write_text(json.dumps(evidence, separators=(",", ":")) + "\n")
        temp.replace(output)
    save_wire()

    # Register a completely separate research subnet and leave it unstaffed.
    # The signer below belongs exclusively to this temporary, generated localnet.
    _, tip = chain.head()
    cost = chain.query("Supply", tip)["next_registration"]
    transfer = cost + 2_000_000
    operator = next((n for n in meta["validators"] if
                    chain.query({"Account": {"account": list(bytes.fromhex(n.account))}}, tip)["free"] >= transfer + 1_000_000), None)
    require(operator is not None, "no funded disposable validator for independent idle subnet registration")
    height, tip = chain.head()
    nonce = chain.query({"Account": {"account": list(bytes.fromhex(operator.account))}}, tip)["nonce"]
    signed = operator.sign({"Transfer": {"to":owner, "amount":transfer}}, nonce)
    chain.submit(signed)
    require(chain.wait(signed, height, parent=tip)["receipt"]["error"] is None, "cannot fund local registration")
    cmd = [sys.executable, str(ROOT / "substrate/clients/siltcli"), "--home", str(home / "wallets"),
           "--rpc", chain.endpoint, "--genesis", chain.genesis, "--wallet-bin", chain.wallet, "--json",
           "subnet", "create", "QUIET", "--mode", "Null", "--tempo", "10", "--permits", "1",
           "--max-burn", "10", "--lot-grains", "1000"]
    registration = json.loads(subprocess.check_output(cmd, text=True, timeout=120))
    require(registration["finalized"] and registration["receipt"]["error"] is None, "idle registration failed")
    from sdk_subnet_compat import brief
    from personal_rehearsal import wait_for
    wait_for(chain.head, lambda h: h[0] >= registration["height"] + 11, "a quiet epoch")
    _, head = chain.head()
    quiet = snapshot("QUIET", 2, head)
    require(quiet["memberCount"] == quiet["gradedRows"] == quiet["asks"] == quiet["bids"] == 0, "expected an idle subnet")
    result["quietSubnet"] = dict(netuid=2, ticker="QUIET", registration=brief(registration), **quiet)
    verify_observations(result)
    save_wire()
