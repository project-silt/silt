"""Drive owner registration and manual activation through the public terminal on a fresh chain."""
import os
import time

import pexpect

from common import CLI, CLIENT_OVERRIDE, Scenario
from personal_rehearsal import wait_for
from subnet_output import text_receipt_block


def confirm_in_terminal(s, words, wallet, yes):
    env = {k: v for k, v in os.environ.items() if not k.startswith("SILT")}
    env.update(SILTCLI_HOME=str(s.home / "wallets"), SILT_RPC=s.chain.endpoint,
               SILT_GENESIS=s.chain.genesis, SILT_WALLET_BIN=str(s.chain.wallet),
               SILTCLI_CONFIG=str(s.directory / "cli-config.json"), NO_COLOR="1")
    with pexpect.spawn(str(CLIENT_OVERRIDE or CLI), words, encoding="utf-8", env=env,
                       cwd=str(s.directory), timeout=120) as terminal:
        terminal.expect(r"(?i)wallet \[[^\]]+\]:\s*")
        terminal.sendline(wallet)
        terminal.expect(r"(?i)\[y/n\](?:\s*\(n\))?[:? ]*")
        preview = terminal.before
        terminal.sendline("y" if yes else "")
        terminal.expect(pexpect.EOF)
        output = terminal.before.strip().replace("\r\n", "\n")
    assert terminal.exitstatus == 0, output
    if yes:
        # Check that the transaction in the printed receipt really is in this block.
        receipt = output.index("Finalized at block ")
        block = text_receipt_block(s.chain, output[receipt:])
        s.report["commands"].append(dict(command=" ".join(words[:2]), format="text", block=block, finalized=True))
    else:
        assert "cancel" in output.lower(), output
        block = None
    return preview, output, block


def check_participants(s, uid, asset):
    """Register separate miner and validator wallets, then publish and withdraw the miner's endpoint."""
    records = {}
    for expected_uid, role in enumerate(("miner", "validator"), 1):
        cold = s.cli(role, "wallet", "create", "--unencrypted")
        hot = s.cli(f"{role}/default", "wallet", "show")
        cold_key = list(bytes.fromhex(cold["account"]))
        hot_key = list(bytes.fromhex(hot["account"]))
        s.cli("operator", "transfer", "0.1", "--to", cold["address"])
        before = s.chain.query({"Account": {"account": cold_key}})
        # The operator who controls the coldkey can enroll the public hotkey on a separate machine.
        key = s.home / "wallets" / "accounts" / role / "hotkeys" / "default" / "wallet.key"
        offline = s.directory / (role + "-offline.key")
        key.rename(offline)
        try:
            registered = s.cli(role, "subnet", "register", "--netuid", str(uid), "-H", hot["address"], "--yes")
        finally:
            offline.rename(key)
        at = registered["block"]
        after = s.chain.query({"Account": {"account": cold_key}}, at)
        hot_funds = s.chain.query({"Account": {"account": hot_key}}, at)
        assert hot_funds["nonce"] == 0 and hot_funds["free"] == 0
        neurons = s.chain.query({"Neurons": {"asset": asset}}, at)
        row = next(n for n in neurons if n["hotkey"] == hot_key)
        assert row["uid"] == expected_uid and row["coldkey"] == cold_key
        assert after["nonce"] == before["nonce"] + 1
        fee = registered["receipt"]["fee"]
        assert before["free"] - after["free"] == fee  # Open admission on this particular subnet.
        records[role] = dict(uid=expected_uid, coldkey=cold["address"], hotkey=hot["address"],
                             fee=fee, admissionDebit=0, registration=at, height=registered["height"],
                             hotkeyOfflineAtRegistration=True)
    miner = records["miner"]
    s.cli("operator", "transfer", "0.02", "--to", miner["hotkey"])
    advert = s.cli("miner", "axon", "set", "--netuid", str(uid), "-H", "default",
                   "--ip", "192.0.2.24", "--port", "8091", "--yes")
    def miner_row(at):
        return next(n for n in s.chain.query({"Neurons": {"asset": asset}}, at) if n["uid"] == 1)
    endpoint = miner_row(advert["block"])["axon"]
    assert endpoint is not None and endpoint[0] == advert["height"] and endpoint[1]["port"] == 8091
    if s.report["spec"] >= 36:
        serving = s.chain.query({"Serving": {"asset": asset, "hotkey": s.chain.account(miner["hotkey"])}}, advert["block"])
        due = advert["height"] + serving["rate_limit"]
        wait_for(lambda: s.chain.head()[0], lambda height: height >= due, "axon serving interval")
    reset = s.cli("miner", "axon", "reset", "--netuid", str(uid), "-H", "default", "--yes")
    cleared = miner_row(reset["block"])["axon"]
    assert cleared[1]["ip"] == [0] * 16 and cleared[1]["port"] == 1 and cleared[1]["protocol"] == 4
    miner.update(endpoint=endpoint, setBlock=advert["block"], resetBlock=reset["block"], afterReset=cleared)
    s.note("participants", records)
    return records


def check_validator_rewards(s, uid):
    """Use the owner-selected eight-block subnet to trace a validator's grade into a miner reward."""
    symbol = "SECOND"
    asset = list(symbol.encode())
    def epoch(block=None):
        return s.chain.query({"SubnetEpoch": {"asset": asset}}, block)
    launcher = s
    if not CLIENT_OVERRIDE and not s.localnet:
        launcher = Scenario(s.directory, s.home, s.chain, s.operator, s.meta, s.report, localnet=True)
    for role in ("miner", "validator"):
        s.cli(role, "subnet", "register", "--netuid", str(uid), "--yes")
    launcher.cli("owner", "wallet", "new-hotkey", "-H", "terminal-rehearsal", "--unencrypted")
    before = launcher.cli("owner", "sudo", "check-start", "--netuid", str(uid))
    assert before["first_emission_block"] is None
    start = launcher.cli("owner", "sudo", "start", "--netuid", str(uid), "--yes")
    if s.report["spec"] == 35:
        served = launcher.cli("miner", "axon", "set", "--netuid", str(uid), "--ip", "192.0.2.89", "--port", "8181", "--yes")
        reset = launcher.cli("miner", "axon", "reset", "--netuid", str(uid), "--yes")
        assert served["height"] < reset["height"]
    owner = s.cli("owner", "wallet", "show")
    validator = s.cli("validator/default", "wallet", "show")
    miner = s.cli("miner/default", "wallet", "show")
    s.cli("operator", "transfer", "0.03", "--to", validator["address"])
    owner_key = s.chain.account(owner["address"])
    def holding():
        return s.chain.query({"Holding": {"asset": asset, "account": owner_key}})["balance"]
    wait_for(holding, lambda quantity: quantity >= 10_000_000, "owner's first liquid alpha on SECOND")
    graph = s.cli("owner", "subnet", "show", "--netuid", str(uid), "--keys")
    miner_row = next(n for n in graph["neurons"] if n["hotkey"] == miner["address"])
    validator_row = next(n for n in graph["neurons"] if n["hotkey"] == validator["address"])
    assert graph["neurons"][0]["uid"] == 0 and graph["neurons"][0]["validator_permit"]
    pool = validator_row["staking_address"]
    assert pool != validator["address"] and validator_row["uid"] == 2 and miner_row["uid"] == 1
    stake = s.cli("owner", "subnet", "stake", symbol, pool, "0.01")
    position = s.chain.query({"SubnetPosition": dict(asset=asset, holder=owner_key,
                                                      validator=s.chain.account(pool))}, stake["block"])
    assert position["stake"] >= 10_000_000
    def permitted():
        height, block = s.chain.head()
        return height, block, epoch(block)["members"][2]["permitted"]
    permit = wait_for(permitted, lambda t: t[2], "validator permit after delegation")
    weight = launcher.cli("validator", "weights", "set", "--netuid", str(uid), "--uids", "1", "--weights", "1", "--yes")
    assert epoch(weight["block"])["members"][2]["weights"] == [[1, 65535]]
    recipient = s.chain.account(miner_row["staking_address"])
    def settlement():
        height, block = s.chain.head()
        receipt = epoch(block)["last"]
        if receipt and receipt["through"] > weight["height"]:
            for who, mined, _ in receipt["payouts"]:
                if who == recipient:
                    return {"height": height, "block": block, "receipt": receipt, "minerReward": mined}
        return {}
    reward = wait_for(settlement, lambda t: t.get("minerReward", 0) > 0, "positive miner reward after grade")
    paid_block = reward["block"]
    while True:
        parent = s.chain.call("chain_getHeader", paid_block)["parentHash"]
        prior = epoch(parent)["last"]
        if not prior or prior["through"] != reward["receipt"]["through"]:
            break
        paid_block = parent
    miner_position = {"SubnetPosition": dict(asset=asset, validator=recipient,
                                               holder=s.chain.account(miner_row["custody_address"]))}
    before = s.chain.query(miner_position, parent)
    after = s.chain.query(miner_position, paid_block)
    assert int(after["deposited"]) - int(before["deposited"]) == reward["minerReward"]
    assert after["stake"] > before["stake"]
    reward.update(paymentBlock=paid_block, minerStakeBefore=before["stake"], minerStakeAfter=after["stake"])
    s.note("shortEpochValidator", dict(netuid=uid, symbol=symbol, tempo=8, start=start["height"],
           stakeBlock=stake["block"], stakedGrains=position["stake"], permitHeight=permit[0], permitBlock=permit[1],
           validatorUid=2, minerUid=1, weights=[[1, 65535]], weightBlock=weight["block"], reward=reward))


def check_owner_start(s):
    chain = s.chain
    s.report["runtimeCodeHash"] = chain.call("state_getStorageHash", "0x3a636f6465", chain.genesis)
    wallet = s.cli("owner", "wallet", "create", "--unencrypted")
    cold = list(bytes.fromhex(wallet["account"]))
    funding = s.cli("operator", "transfer", "3.2", "--to-account", "owner")

    def last(block=None):
        return chain.query({"LastSubnetRegistration": {"owner": cold}}, block)

    def account(block=None):
        return chain.query({"Account": {"account": cold}}, block)

    def by_nonce(nonce, block=None):
        return chain.query({"SubnetRegistrationReceipt": {"owner": cold, "nonce": nonce}}, block)

    def hash_at(height):
        return chain.call("chain_getBlockHash", height)

    def facts(height):
        block = hash_at(height)
        schedule = chain.query({"SubnetStartSchedule": {"netuid": uid}}, block)
        subnet = chain.query({"Subnet": {"asset": asset}}, block)["subnet"]
        holding = chain.query({"Holding": {"asset": asset, "account": cold}}, block)
        assert schedule["settled_emission"] == subnet["issued"]
        return dict(height=height, hash=block, firstEmissionBlock=schedule["first_emission_block"],
                    pending=schedule["pending_emission"], gross=schedule["gross_emission"],
                    settled=subnet["issued"], lapsed=schedule["lapsed_emission"], ownerLiquid=holding["balance"])

    assert cold != list(bytes.fromhex(s.operator["account"]))
    assert last(funding["block"]) is None
    balance = account(funding["block"])
    quote = s.cli("owner", "subnet", "create-cost")
    assert quote["open"] and quote["burn_grains"] > 0 and balance["free"] > quote["burn_grains"]
    create = ["subnet", "create"]
    preview, _, _ = confirm_in_terminal(s, create, "owner", False)
    assert "Alpha ticker (e.g." not in preview
    assert last() is None and account()["nonce"] == balance["nonce"]
    _, output, registered_hash = confirm_in_terminal(s, create, "owner", True)
    registration = last(registered_hash)
    uid = registration["netuid"]
    height = registration["registered_at"]
    asset = registration["asset"]
    hot = registration["hotkey"]
    assert hot != cold and registered_hash == hash_at(height)
    assert by_nonce(balance["nonce"], registered_hash) == registration
    assert last(hash_at(height - 1)) is None
    assert f"netuid {uid}" in output and "lookup failed" not in output.lower()
    identity = {"asset": asset}
    created = chain.query({"Subnet": identity}, registered_hash)["subnet"]
    assert created["owner"] == cold and created["registration_burn"] == quote["burn_grains"]
    assert account(registered_hash)["nonce"] == balance["nonce"] + 1
    net_debit = balance["free"] - account(registered_hash)["free"]
    assert net_debit > quote["burn_grains"]
    roster = chain.query({"Neurons": identity}, registered_hash)
    assert len(roster) == 1 and roster[0]["uid"] == 0
    assert roster[0]["hotkey"] == hot and roster[0]["coldkey"] == cold

    # Silt subnets are permanent and registrations can follow each other immediately.
    second_nonce = account()["nonce"]
    second_hot = s.cli("owner", "wallet", "new-hotkey", "-H", "second", "--unencrypted")
    quote2 = s.cli("owner", "subnet", "create-cost")
    assert quote2["open"] and quote2["burn_grains"] > quote["burn_grains"]
    _, output2, second_hash = confirm_in_terminal(s, [*create, "SECOND", "--tempo", "8", "-H", "second"], "owner", True)
    next_registration = by_nonce(second_nonce, second_hash)
    assert next_registration == last(second_hash)
    assert by_nonce(balance["nonce"], second_hash) == registration
    assert next_registration["netuid"] == uid + 1
    assert next_registration["asset"] == list(b"SECOND") and next_registration["asset"] != asset
    assert next_registration["hotkey"] == list(bytes.fromhex(second_hot["account"]))
    burn2 = chain.query({"Subnet": {"asset": next_registration["asset"]}}, second_hash)["subnet"]["registration_burn"]
    assert quote["burn_grains"] < burn2 <= quote2["burn_grains"]
    assert f"netuid {uid + 1}" in output2

    current = facts(height)
    assert (current["pending"], current["gross"], current["settled"], current["firstEmissionBlock"]) == (0, 0, 0, None)
    status = s.cli("owner", "sudo", "check-start", "--netuid", str(uid))
    assert status["netuid"] == uid and status["registered_at"] == height
    assert status["earliest_start_block"] == height + status["start_call_delay"]
    owner_nonce = account()["nonce"]
    start = ["sudo", "start", "--netuid", str(uid)]
    confirm_in_terminal(s, start, "owner", False)
    cancelled = facts(chain.head()[0])
    assert (cancelled["pending"], cancelled["gross"], cancelled["settled"], cancelled["firstEmissionBlock"]) == (0, 0, 0, None)
    assert account()["nonce"] == owner_nonce
    _, _, started_hash = confirm_in_terminal(s, start, "owner", True)
    start_height = int(chain.call("chain_getHeader", started_hash)["number"], 16)
    wait_for(lambda: chain.head()[0], lambda n: n >= start_height + 2, "two finalized emission blocks")
    before_start, at_start, first, second = (facts(n) for n in range(start_height - 1, start_height + 3))
    assert before_start["firstEmissionBlock"] is None and before_start["gross"] == 0
    assert at_start["firstEmissionBlock"] == start_height + 1 and at_start["gross"] == at_start["pending"] == 0
    assert first["gross"] == first["pending"] == 250_000_000
    assert second["gross"] == 2 * first["gross"] and second["pending"] == second["gross"]
    assert first["ownerLiquid"] == first["settled"] == 0
    print(f"Registered {uid} at {height}, activated at {start_height}, first earned "
          f"{first['gross']} at {first['height']} (settled {first['settled']}).", flush=True)
    check_participants(s, uid, asset)
    check_validator_rewards(s, next_registration["netuid"])

    # Derive the first distribution from actual storage. Epoch position can vary by netuid.
    deadline = time.monotonic() + 25 * 60
    while time.monotonic() < deadline:
        latest, block = chain.head()
        epoch = chain.query({"SubnetEpoch": identity}, block)
        if epoch["last"] is not None and epoch["last"]["issued"] > 0:
            break
        time.sleep(2)
    else:
        raise RuntimeError(f"no distribution by finalized height {latest}")
    # Binary search the transition so a later observed epoch cannot mask the first.
    left, right = start_height, latest
    while left + 1 < right:
        mid = (left + right) // 2
        settled = chain.query({"SubnetEpoch": identity}, hash_at(mid))["last"]
        if settled and settled["issued"] > 0:
            right = mid
        else:
            left = mid
    payout = chain.query({"SubnetEpoch": identity}, hash_at(right))["last"]
    first_settlement = facts(right)
    assert first_settlement["settled"] == payout["issued"] > 0
    assert first_settlement["gross"] == first_settlement["pending"] + payout["issued"] + first_settlement["lapsed"]
    assert first_settlement["ownerLiquid"] >= payout["owner_reward"] > 0
    s.note("ownerRegistration", dict(netuid=uid, symbol=bytes(asset).decode(), owner=wallet["address"],
           uidZeroHotkey=bytes(hot).hex(), quotedBurn=quote["burn_grains"], actualDebit=net_debit,
           cancelledCreateNonceUnchanged=True, cancelledStartNonceUnchanged=True, schedule=status,
           secondRegistration=dict(netuid=uid+1, height=next_registration["registered_at"],
                                   hash=second_hash, burn=burn2, firstReceiptRetained=True),
           registration=current, beforeStart=before_start, activation=at_start, firstEmission=first,
           secondEmission=second, firstSettlement=first_settlement, payout=payout))
