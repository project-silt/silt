"""Exercise five participant roles on one private v44 subnet."""

import hashlib
import time


def exercise(asset, uid, founder, participants, keys, genesis, wallet, query, transact, step, tip):
    miner, miner_hot, validator, validator_hot, staker, operator = participants[:6]
    def raw(who):
        return list(bytes.fromhex(who))

    def epoch():
        return query({"SubnetEpoch": {"asset": asset}})

    def until(fn):
        for _ in range(16):
            value = fn()
            if value:
                return value
            step()
        raise ValueError("subnet role rehearsal did not reach the expected state")

    def holding(who, at=None):
        return query({"Holding": {"asset": asset, "account": raw(who)}}, at)["balance"]

    def position(who, hot, at=None):
        return query({"SubnetPosition": {"asset": asset, "holder": raw(who), "validator": raw(hot)}}, at)

    members = query({"Neurons": {"asset": asset}})
    joined = {bytes(n["coldkey"]).hex() for n in members}
    for owner, hot in ((miner, miner_hot), (validator, validator_hot)):
        if owner in joined:
            continue
        transact(owner, {"Subnet": {"BurnedRegister": dict(netuid=uid, hotkey=raw(hot), version=1, max_burn=0)}})
    stake = 10_000_000
    until(lambda: holding(founder) >= 2 * stake)
    for who in (validator, staker):
        if int(position(who, validator_hot)["deposited"]) >= stake:
            continue
        transact(founder, {"Subnet": {"Transfer": dict(id=asset, to=raw(who), amount=stake)}})
        transact(who, {"Delegation": {"Stake": dict(asset=asset, validator=raw(validator_hot), amount=stake)}})
    until(lambda: epoch()["members"][2]["permitted"])
    challenge = hashlib.sha256(bytes.fromhex(genesis[2:])).hexdigest()
    request = dict(genesis=genesis, netuid=uid, validator=validator_hot, miner=miner_hot,
                   challenge=challenge, expires=int(time.time()) + 120, job_sha256=challenge, result_sha256=None)
    result = hashlib.sha256(bytes(asset) + bytes.fromhex(challenge)).hexdigest()
    for who, message in ((validator_hot, request), (miner_hot, dict(request, result_sha256=result))):
        proof = wallet("work-sign", keys[who], data={"message": message})
        wallet("work-verify", data=dict(message=message, proof=proof))
    # With the owner's large bootstrap stake, both permitted graders must back
    # the miner for its scores to clear this subnet's stake-weighted consensus.
    transact(founder, {"Epoch": {"SetWeights": dict(asset=asset, weights=[[1, 65535]])}})
    transact(validator_hot, {"Epoch": {"SetWeights": dict(asset=asset, weights=[[1, 65535]])}})
    graded = epoch()["members"][2]["updated"]
    assert graded == tip()[0]
    last = until(lambda: (lambda row: row if row and row["through"] > graded else None)(epoch()["last"]))
    members = query({"Neurons": {"asset": asset}})
    payouts = {bytes(who).hex():(income,dividend) for who,income,dividend in last["payouts"]}
    mining = payouts[bytes(members[1]["account"]).hex()][0]
    dividend = payouts[bytes(members[2]["account"]).hex()][1]
    staked = position(staker, validator_hot)
    assert last["owner_reward"] > 0 and mining > 0 and dividend > 0
    assert staked["stake"] > stake and int(staked["earned"]) > 0
    height, block, paid = tip()
    assert paid[operator] > 0
    return dict(scope="private v44 SDK, synthetic graded work, amounts in grains",
                genesis=genesis, asset=bytes(asset).decode(), netuid=uid, height=height, block=block,
                owner=dict(account=founder, epochReward=last["owner_reward"]),
                miner=dict(account=miner, hotkey=miner_hot, miningReward=mining),
                validator=dict(account=validator, hotkey=validator_hot, gradedAt=graded, grossDividend=dividend),
                staker=dict(account=staker, deposited=stake, position=staked),
                nodeOperator=dict(account=operator, voteHeight=height-3, siltPayout=paid[operator]))
