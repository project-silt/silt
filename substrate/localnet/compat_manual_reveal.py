"""Exercise a manual weight commit with a stock Bittensor hotkey on a localnet."""
import secrets

from personal_rehearsal import wait_for
from sdk_wallet import require


def exercise_commit_reveal(chain, owner_key, transport, netuid, validator_wallet, miner_uid):
    from bittensor.utils.weight_utils import generate_weight_hash

    height, block = chain.head()
    asset = chain.query({"SubnetSymbol": {"netuid": netuid}}, block)
    hotkey = validator_wallet.hotkey.ss58_address
    account = chain.account("bittensor:" + hotkey)
    uid = transport.get_uid_for_hotkey_on_subnet(hotkey, netuid, height)
    require(uid is not None and uid != miner_uid, "test needs distinct validator and miner")

    def queue(block_hash):
        return chain.query({"WeightCommitments": {"asset": asset, "validator": account}}, block_hash)

    def public_row(block_hash):
        member = chain.query({"SubnetEpoch": {"asset": asset}}, block_hash)["members"][uid]
        return {"weights": member["weights"], "updated": member["updated"]}

    def head_queue():
        at, h = chain.head()
        return at, h, queue(h)

    def receipt(record):
        require(record["finalized"], "weight operation must be finalized")
        return {k: record[k] for k in ("height", "block", "tx_id", "extrinsic_hash")}

    require(queue(block)["policy"]["period"] == 0, "direct grading must initially be enabled")
    version = 17
    def version_at_tip():
        _, h = chain.head()
        return chain.query({"WeightsVersion": {"asset": asset}}, h)["minimum"]
    subnet = chain.query({"Subnet": {"asset": asset}}, block)["subnet"]
    minimum = chain.send(owner_key, {"Paid": {"fee":"Native", "call":{"Epoch":{
        "ScheduleWeightsVersion":{"asset":asset, "version":subnet["version"], "minimum":version}
    }}}})
    wait_for(version_at_tip, lambda v: v == version, "owner's minimum scoring software version")
    def wallet_funds():
        _, h = chain.head()
        wallet = chain.query({"Account":{"account":account}},h)
        return wallet["nonce"], wallet["free"]
    funds_before = wallet_funds()
    try:
        transport.set_weights(validator_wallet,netuid,[miner_uid],[1],version_key=0)
    except ValueError as error:
        require("below the subnet minimum" in str(error), "wrong pre-sign refusal")
    else:
        raise AssertionError("obsolete public weights were accepted")
    require(wallet_funds() == funds_before, "outdated validator software spent a nonce or fee")
    public = transport.set_weights(validator_wallet,netuid,[miner_uid],[1],version_key=version).receipt
    subnet = chain.query({"Subnet": {"asset":asset}},public["block"])["subnet"]
    configure = chain.send(owner_key, {"Paid": {"fee": "Native", "call": {"Epoch": {
        "ScheduleCommitReveal": {"asset": asset, "version": subnet["version"], "period": 1}
    }}}})
    active_height, active_block, _ = wait_for(
        head_queue, lambda entry: entry[2]["policy"]["period"] == 1, "manual reveal activation"
    )
    salt = [secrets.randbits(16) for _ in range(8)]
    # Use a distinct public vector so a no-op reveal cannot pass this test.
    # Yuma masks the non-owner validator's self-weight during scoring.
    uids, values = [miner_uid, uid], [65535, 1]
    expected = sorted([target, weight] for target, weight in zip(uids, values))
    digest = generate_weight_hash(address=hotkey, netuid=netuid, uids=uids, values=values,
                                  salt=salt, version_key=version)
    commit = transport.commit_weights(validator_wallet, netuid, salt, uids, values, version_key=version).receipt
    parent = chain.call("chain_getHeader", commit["block"])["parentHash"]
    before, after_commit = public_row(parent), public_row(commit["block"])
    entries = queue(commit["block"])["commits"]
    require(before["weights"] != expected and after_commit["weights"] == before["weights"]
            and after_commit["updated"] == commit["height"]
            and len(entries) == 1, "committing must refresh activity while keeping the score vector hidden")
    entry = entries[0]
    require("0x" + bytes(entry["hash"]).hex() == digest and entry["height"] == commit["height"],
            "on-chain commitment differs from the upstream Bittensor digest or inclusion block")
    target_epoch = entry["epoch"] + 1
    _, _, window = wait_for(head_queue, lambda entry: entry[2]["policy"]["epoch"] >= target_epoch,
                            "weight reveal epoch")
    require(window["policy"]["epoch"] == target_epoch, "missed the short localnet reveal window")
    reveal = transport.reveal_weights(validator_wallet, netuid, uids, values, salt, version_key=version).receipt
    updated = public_row(reveal["block"])
    require(updated == {"weights": expected, "updated": commit["height"]},
            "revealed grade or commit-based activity height mismatch")
    require(not queue(reveal["block"])["commits"], "revealed commitment was not consumed")
    return dict(policy=receipt(configure), enabled=dict(height=active_height, block=active_block),
                minimumVersion=dict(ownerChange=receipt(minimum), minimum=version, oldVersion=0,
                                    obsoleteAttemptChangedBalanceOrNonce=False, acceptedPublicGrade=receipt(public)),
                stockSdkHash=digest, validator=hotkey, netuid=netuid, minerUid=miner_uid,
                uids=uids, values=values, salt=salt, versionKey=version,
                commit=receipt(commit), reveal=receipt(reveal), commitEpoch=entry["epoch"],
                revealEpoch=target_epoch, blocksBetween=reveal["height"] - commit["height"],
                rowAfterCommit=after_commit, rowAfterReveal=updated, outstandingAfterReveal=0)
