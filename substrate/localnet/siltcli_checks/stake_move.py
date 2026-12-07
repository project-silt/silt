"""Move self-owned alpha between two enrolled hotkeys through public terminal and scripted flows."""
import io
import os

import pexpect

from common import CLI, CLIENT_OVERRIDE, run_scenario
from personal_rehearsal import wait_for


def exercise(s):
    chain = s.chain
    owner = s.cli("owner", "wallet", "create", "--unencrypted")
    other = s.cli("other", "wallet", "create", "--unencrypted")
    a = s.cli("owner/default", "wallet", "show")
    b = s.cli("other/default", "wallet", "show")
    for account, funding in ((owner, "1.1"), (other, "0.03")):
        s.cli("operator", "transfer", funding, "--to", account["address"])
    asset = list(b"MOVE")
    created = s.cli("owner", "subnet", "create", "MOVE", "--tempo", "8", "--owner-percent", "100",
                    "--miner-percent", "0", "--yes")
    netuid = str(created["registration"]["netuid"])
    s.cli("other", "subnet", "register", "--netuid", netuid, "--yes")
    s.cli("owner", "sudo", "start", "--netuid", netuid, "--yes")
    holder = chain.account(owner["address"])
    alpha = {"Holding": dict(asset=asset, account=holder)}
    wait_for(lambda: chain.query(alpha)["balance"], lambda value: value >= 1_000_000_000, "owner alpha")
    chosen = s.cli("owner", "subnet", "stake", "MOVE", a["address"], "1")
    for name in ("owner", "other"):
        key = s.home / "wallets/accounts" / name / "hotkeys/default/wallet.key"
        key.rename(s.directory / (name + "-offline.key"))
    ref = ["--origin-netuid", netuid, "--origin-hotkey", "owner/default",
           "--dest-netuid", netuid, "--dest-hotkey", "other/default"]

    def snapshot(block=None):
        at = block or chain.head()[1]
        positions = [chain.query({"SubnetPosition": dict(asset=asset, holder=holder, validator=chain.account(k["address"]))}, at) for k in (a,b)]
        funds = chain.query({"Account": {"account": holder}}, at)
        return dict(block=at, origin=positions[0], destination=positions[1], free=funds["free"], nonce=funds["nonce"])
    def unchanged(prev, now):
        for k in ("origin", "destination", "nonce", "free"):
            assert prev[k] == now[k], k
    def move(role, *args):
        return s.cli(role, "stake", "move", *args)
    def deny(role, args, reason):
        before = snapshot()
        try:
            move(role, *args, "--yes")
        except RuntimeError as error:
            assert reason in str(error), error
        else:
            raise AssertionError("invalid stake move accepted")
        unchanged(before,snapshot())
        return reason
    def record(tx):
        at = tx["block"]
        before = snapshot(chain.call("chain_getHeader", at)["parentHash"])
        after = snapshot(at)
        assert tx["receipt"]["error"] is None and tx["receipt"]["account"] == holder
        assert after["nonce"] == before["nonce"] + 1 and before["free"]-after["free"] == tx["receipt"]["fee"]
        assert tx["stake_move"]["origin_grains"] == after["origin"]["stake"]
        assert tx["stake_move"]["destination_grains"] == after["destination"]["stake"]
        return dict(height=tx["height"], block=at, extrinsic=tx["extrinsic_hash"],fee=tx["receipt"]["fee"],
                    before=before, after=after)
    failures = [
        deny("other",[*ref,"--amount-alpha","0.1"],"no redeemable alpha"),
        deny("owner",[*ref,"--amount-alpha","2"],"redeemable amount"),
        deny("owner",["--netuid",netuid,"--origin-hotkey",a["address"],"--dest-hotkey",a["address"],"--all"],"different validator"),
        deny("owner",["--netuid",netuid,"--origin-hotkey",a["address"],"--dest-hotkey",other["address"],"--all"],"destination hotkey is not registered"),
        deny("owner",["--origin-netuid",netuid,"--dest-netuid","99","--origin-hotkey",a["address"],"--dest-hotkey",b["address"],"--all"],"same subnet"),
    ]
    before = snapshot()
    preview = move("owner", *ref, "--amount-alpha", "0.125", "--dry-run")
    assert preview["origin_hotkey"]==a["address"] and preview["dest_hotkey"]==b["address"] and preview["quantity"]=="0.125 MOVE",preview
    env={k:v for k,v in os.environ.items() if not k.startswith("SILT")}
    env.update(SILTCLI_CONFIG=str(s.directory/"cli-config.json"), SILTCLI_HOME=str(s.home/"wallets"),
               SILT_WALLET_BIN=str(chain.wallet), SILT_GENESIS=chain.genesis, SILT_RPC=chain.endpoint)
    transcript=io.StringIO()
    with pexpect.spawn(str(CLIENT_OVERRIDE or CLI), ["stake","move"], encoding="utf8", env=env,
                       cwd=str(s.directory), timeout=45) as tty:
        tty.logfile_read=transcript
        for prompt,value in (("Subnet ID:",netuid),("Current validator:","owner/default"),
                             ("New validator:","other/default"),("Alpha amount:","0.125"),
                             (r"Wallet \[[^]]+\]:","owner"),(r"\[y/N\]","")):
            tty.expect(prompt)
            tty.sendline(value)
        tty.expect("Transaction cancelled.")
        tty.expect(pexpect.EOF)
    assert tty.exitstatus==0
    unchanged(before,snapshot())
    partial=record(move("owner",*ref,"--amount-alpha","0.125","--yes"))
    assert partial["after"]["origin"]["stake"] == 875_000_000 and partial["after"]["destination"]["stake"] == 125_000_000
    assert int(partial["after"]["origin"]["shares"]) < int(partial["before"]["origin"]["shares"])
    assert int(partial["after"]["destination"]["shares"]) > int(partial["before"]["destination"]["shares"])
    rest=record(move("owner",*ref,"--amount","all","--yes"))
    s.note("fullMove",rest)
    assert rest["after"]["origin"]["stake"] == int(rest["after"]["origin"]["shares"]) == 0, rest
    assert rest["after"]["destination"]["stake"] == 1_000_000_000
    s.note("sameSubnetMove",dict(netuid=int(netuid),holdingColdkey=owner["address"],originHotkey=a["address"],destHotkey=b["address"],
                                 originalStake=chosen["block"],hotkeysOffline=True,emptyBook=True,refusals=failures,
                                 preview=preview,terminalCancel=transcript.getvalue().replace("\r",""),partial=partial,all=rest))


if __name__ == "__main__":
    run_scenario("stake-move", exercise)
