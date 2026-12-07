"""Measure stake custody, fee headroom, liquidity limits and whole-lot behavior on a private chain."""
import os
import io
import shlex

import pexpect

from common import CLI, CLIENT_OVERRIDE, run_scenario
from personal_rehearsal import wait_for


def exercise(s):
    maker = s.cli("maker", "wallet", "create", "--unencrypted")
    holder = s.cli("holder", "wallet", "create", "--unencrypted")
    validator = s.cli("validator", "wallet", "create", "--unencrypted")
    hot = s.cli("validator/default", "wallet", "show")
    for account, amount in ((maker, "1.5"), (holder, "0.011"), (validator, "0.01")):
        s.cli("operator", "transfer", amount, "--to", account["address"])
    registration = s.cli("maker", "subnet", "create", "DUST", "--tempo", "8", "--lot-grains", "1000", "--yes")
    uid = registration["registration"]["netuid"]
    ref = ["--netuid", str(uid), "--hotkey", hot["address"]]
    asset = list(b"DUST")
    owner, trader, target = [s.chain.account(row["address"]) for row in (maker, holder, hot)]
    s.cli("validator", "subnet", "register", "--netuid", str(uid), "--yes")
    for role in ("holder", "validator"):
        key = s.home / "wallets" / "accounts" / role / "hotkeys" / "default" / "wallet.key"
        key.rename(s.directory / (role + "-offline.key"))
    s.cli("maker", "sudo", "start", "--netuid", str(uid), "--yes")
    wait_for(lambda: s.chain.query({"Holding": dict(asset=asset, account=owner)})["balance"],
             lambda balance: balance >= 51_000_000, "funded maker alpha")
    rejected = []

    def order(side, quantity, price):
        key = s.home / "wallets/accounts/maker/wallet.key"
        call = {side: dict(asset=asset, quantity=quantity, price=price)}
        tx = s.chain.send(key, {"Paid": {"fee": "Native", "call": {"Market": call}}})
        assert tx["finalized"] and tx["receipt"]["error"] is None

    def state(block=None):
        if block is None:
            block = s.chain.head()[1]
        result = {}
        for role, account in (("trader", trader), ("hotkey", target)):
            rec = s.chain.query({"Account": {"account": account}}, block)
            result[role] = dict(free=rec["free"], nonce=rec["nonce"])
        result["alphaStaked"] = s.chain.query(
            {"SubnetPosition": dict(asset=asset, holder=trader, validator=target)}, block)["stake"]
        return result

    def fail(wallet, side, *args, message=None):
        def signer():
            account = trader if wallet == "holder" else owner
            return s.chain.query({"Account": {"account": account}})
        before = state()
        signer_before = signer()
        try:
            s.cli(wallet, "stake", side, *ref, *args)
        except RuntimeError as error:
            detail = str(error)
            if message:
                assert message in detail, detail
        else:
            raise AssertionError("unexpectedly accepted " + " ".join((side, *args)))
        assert state() == before and signer() == signer_before
        rejected.append(dict(role=wallet, side=side, args=args, reason=detail[-300:]))

    def cancel(side):
        env = {k: v for k, v in os.environ.items() if not k.startswith("SILT")}
        env.update(SILTCLI_CONFIG=str(s.directory / "cli-config.json"), SILTCLI_HOME=str(s.home / "wallets"),
                   SILT_RPC=s.chain.endpoint, SILT_GENESIS=s.chain.genesis, SILT_WALLET_BIN=str(s.chain.wallet))
        transcript = io.StringIO()
        with pexpect.spawn(str(CLIENT_OVERRIDE or CLI), ["stake", side], encoding="utf8", env=env,
                           cwd=str(s.directory), timeout=30) as terminal:
            terminal.logfile_read = transcript
            for prompt, reply in ((r"Stake on a subnet or the chain \[subnet\]:", ""),
                                  (r"Subnet ID:", str(uid)), (r"Amount:", "all"),
                                  (r"Hotkey:", hot["address"]), (r"Wallet \[[^]]+\]:", "holder"),
                                  (r"\[y/N\]", "")):
                terminal.expect(prompt)
                terminal.sendline(reply)
            terminal.expect("Transaction cancelled.")
            terminal.expect(pexpect.EOF)
        assert terminal.exitstatus == 0
        receipt = transcript.getvalue().replace("\r", "")
        if side == "add":
            assert "Exit fee reserve" in receipt, receipt
        return receipt

    def snapshots(tx):
        parent = s.chain.call("chain_getHeader", tx["block"])["parentHash"]
        return {"block": tx["block"], "height": tx["height"], "before": state(parent),
                "after": state(tx["block"]), "fee": tx["receipt"]["fee"]}

    order("PassiveSell", 1000, 1000)
    fail("holder", "add", "--amount", "0.01", "--yes", message="insufficient funded orders")
    fail("maker", "add", "--amount", "0.000001", "--yes", message="insufficient funded orders")
    order("PassiveSell", 50_000_000, 1000)
    order("PassiveBuy", 20_000_000, 500)
    s.cli("maker", "subnet", "stake", "DUST", hot["address"], "0.000002")
    fail("maker", "remove", "--amount", "0.000002", "--yes", message="insufficient funded orders")
    for amount in ("0", "-0.1", "NaN", "0.0000000001"):
        fail("holder", "add", "--amount", amount, "--yes")
    fail("holder", "add", "--amount", "0.001", "--all", "--yes")
    fail("holder", "add", "--amount", "0.001", "--max-price", "999", "--yes", message="insufficient funded orders")
    pending = state()
    preview = s.cli("holder", "stake", "add", *ref, "--all", "--dry-run")
    assert preview["state"] == "preview" and state() == pending
    assert preview["exit_reserve_grains"] == preview["fee_grains"]
    for flag in ("--amount", "--amount-silt"):
        alias = s.cli("holder", "stake", "add", *ref, flag, "all", "--dry-run")
        assert alias["exit_reserve_grains"] == preview["exit_reserve_grains"]
        assert alias["total_grains"] == preview["total_grains"]
    cancellation = {"add": cancel("add")}
    assert state() == pending
    add = snapshots(s.cli("holder", "stake", "add", *ref, "--all", "--yes"))
    assert add["after"]["hotkey"] == add["before"]["hotkey"] == dict(free=0, nonce=0)
    assert add["after"]["trader"]["nonce"] == add["before"]["trader"]["nonce"] + 1
    assert add["before"]["trader"]["free"] - add["after"]["trader"]["free"] == add["after"]["alphaStaked"] + add["fee"]
    assert add["after"]["trader"]["free"] == add["fee"] == 1_000_000, add
    assert add["after"]["alphaStaked"] == 9_000_000, add
    print("EXIT FEE AVAILABLE", add, flush=True)
    pending = state()
    cancellation["remove"] = cancel("remove")
    assert state() == pending
    sale = s.cli("holder", "stake", "remove", *ref, "--amount", "all", "--dry-run")
    assert sale["state"] == "preview"
    removed = snapshots(s.cli("holder", "stake", "remove", *ref, "--amount-alpha", "all", "--yes"))
    assert removed["after"]["alphaStaked"] == 0
    assert removed["after"]["trader"]["free"] - removed["before"]["trader"]["free"] == removed["before"]["alphaStaked"] // 2 - removed["fee"]
    assert removed["after"]["hotkey"] == removed["before"]["hotkey"]
    s.cli("operator", "transfer", "0.004", "--to", holder["address"])
    rounded = snapshots(s.cli("holder", "stake", "add", *ref, "--amount", "0.000001501", "--yes"))
    assert rounded["after"]["alphaStaked"] == 1000, rounded
    assert rounded["before"]["trader"]["free"] - rounded["after"]["trader"]["free"] == rounded["fee"] + 1000
    fail("holder", "remove", "--amount", "0.000000999", "--yes", message="whole number")
    fail("holder", "remove", "--all", "--min-price", "501", "--yes", message="insufficient funded orders")
    gift = {"Transfer": dict(id=asset, to=trader, amount=1001)}
    gift_tx = s.chain.send(s.home / "wallets/accounts/maker/wallet.key",
                           {"Paid": {"fee": "Native", "call": {"Subnet": gift}}})
    assert gift_tx["receipt"]["error"] is None
    in_kind = s.cli("holder", "subnet", "stake", "DUST", hot["address"], "0.000001001")
    dusty = state(in_kind["block"])
    assert dusty["alphaStaked"] == 2001, dusty
    dry = s.cli("holder", "stake", "remove", *ref, "--all", "--dry-run")
    assert dry["remaining_alpha"] == "0.000000001 DUST", dry
    assert state() == dusty
    sale = s.cli("holder", "stake", "remove", *ref, "--amount-alpha", "all", "--yes")
    tx = snapshots(sale)
    assert tx["after"]["alphaStaked"] == 1, tx
    report = sale["trade"]
    assert report["position_grains"] == 1 and report["free_silt_grains"] == tx["after"]["trader"]["free"]
    assert report["in_kind_exit"] == dry["in_kind_exit"]
    fail("holder", "remove", "--all", "--yes", message=report["in_kind_exit"])
    before_liquid = s.chain.query({"Holding": dict(asset=asset, account=trader)})["balance"]
    recovery = s.cli("holder", *shlex.split(dry["in_kind_exit"])[1:])
    balance = s.chain.query({"Holding": dict(asset=asset, account=trader)}, recovery["block"])["balance"]
    assert balance == before_liquid + 1 and state(recovery["block"])["alphaStaked"] == 0
    dust_result = dict(preview=dry, sale=tx, inKindExit=report["in_kind_exit"], recovered=1, block=recovery["block"])
    s.note("stakeEdges", dict(validatorHotkeyOffline=True, traderHotkeyOffline=True, netuid=uid, buyAll=add, sellAll=removed, roundedBuy=rounded,
                              rejections=rejected, terminalCancel=cancellation, fractionalExit=dust_result))


if __name__ == "__main__":
    run_scenario("stake-book-edges", exercise)
