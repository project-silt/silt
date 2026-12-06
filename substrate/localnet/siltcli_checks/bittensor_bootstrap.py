"""Audit the first owner credit with all three UIDs enrolled before subnet activation."""
from bittensor_payout import first_increase, position


def snapshot(rpc, read, netuid, actors, height):
    block = rpc("chain_getBlockHash", height)
    roles = {}
    for role, actor in actors.items():
        uid, hot, cold = (actor[key] for key in ("uid", "hot", "cold"))
        assert read("Keys", netuid, uid, at=height) == hot
        assert read("Uids", netuid, hot, at=height) == uid
        roles[role] = dict(uid=uid, hot=hot, cold=cold, weights=read("Weights", netuid, uid, at=height),
                           stake=position(rpc, netuid, hot, cold, block))
    return dict(height=height, block=block, firstEmissionBlock=read("FirstEmissionBlockNumber", netuid, at=height),
                epochConsensus=read("SubnetEpochConsensus", netuid, at=height),
                tempo=read("Tempo", netuid, at=height), permit=read("ValidatorPermit", netuid, at=height), roles=roles)


def first_owner_settlement(rpc, read, netuid, actors, registered, first, finalized_height,
                           preactivation, cli, schedule, states):
    from bittensor_reference import IMAGE, wait_until

    owner = actors["owner"]
    observation = wait_until(lambda: first_increase(rpc, netuid, owner["hot"], owner["cold"], first-1,
                                                    finalized_height()) if finalized_height() >= first else None,
                             bool, "first owner credit after activation", 600)
    before = snapshot(rpc, read, netuid, actors, observation["before"]["height"])
    after = snapshot(rpc, read, netuid, actors, observation["after"]["height"])
    assert after["height"] == before["height"] + 1
    assert rpc("chain_getHeader", after["block"])["parentHash"] == before["block"]
    assert not any(entry["weights"] for state in (before, after) for entry in state["roles"].values())
    deltas = {role: after["roles"][role]["stake"] - before["roles"][role]["stake"] for role in actors}
    assert deltas["owner"] == observation["creditedAlphaAtomic"] > 0
    final = rpc("chain_getFinalizedHead")
    assert int(rpc("chain_getHeader", final)["number"], 16) >= after["height"]
    assert rpc("chain_getBlockHash", after["height"]) == after["block"]
    return dict(scenario="upstream-preactivation-roster-first-owner-credit", image=IMAGE, cli=cli, netuid=netuid,
                genesis=rpc("chain_getBlockHash", 0), runtimeCodeHash=rpc("state_getStorageHash","0x3a636f6465",after["block"]),
                specVersion=rpc("state_getRuntimeVersion", after["block"])["specVersion"],
                registration=registered, start=first-1, firstEarningBlock=first, schedule=schedule,
                enrollment={role: actors[role]["registrationAttempts"] for role in ("miner", "validator")},
                preactivation=preactivation, activationStates=states, immediatelyBefore=before, firstOwnerPayout=after,
                creditedAlphaAtomic=deltas, finalizedHeadObserved=final, noStakeOrWeightTransactionsSubmitted=True)
