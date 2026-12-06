"""Prove an ordinarily registered Yuma validator needs an elected permit even for a self score."""
import os

from common import run_scenario
from personal_rehearsal import wait_for
from sdk_wallet import local


PUBLISH_COMMISSION = os.getenv("SILT_CHECK_PUBLISH_COMMISSION") == "1"


def exercise(s):
    chain = s.chain
    owner = s.cli("owner", "wallet", "create", "--unencrypted")
    validator = s.cli("validator", "wallet", "create", "--unencrypted")
    hotkey = s.cli("validator/default", "wallet", "show")
    actor = chain.account(hotkey["address"])
    for who, balance in ((owner, "1.1"), (validator, "0.03"), (hotkey, "0.3")):
        s.cli("operator", "transfer", balance, "--to", who["address"])
    nomination = s.cli("validator/default", "stake", "add", "--chain-stake", "--amount", "0.2",
                       "--validator", s.operator["address"], "--reward-destination", "staked", "--yes")
    staking = s.cli("validator/default", "stake", "list")
    assert staking["nominatedGrains"] >= 200_000_000

    asset = list(b"ELECT")
    created = s.cli("owner", "subnet", "create", "ELECT", "--mode", "Yuma", "--tempo", "20",
                    "--permits", "1", "--miner-percent", "0", "--owner-percent", "100", "--yes")
    netuid = str(created["registration"]["netuid"])
    enrollment = s.cli("validator", "subnet", "register", "--netuid", netuid, "--yes")
    uid = enrollment["participant"]["uid"]
    assert uid == 1
    graph = s.cli("validator", "subnet", "show", "--netuid", netuid, "--keys")
    stable = next(n["staking_address"] for n in graph["neurons"] if n["uid"] == uid)
    commission = s.cli("validator", "subnet", "hotkey-commission", "ELECT", stable, "0") if PUBLISH_COMMISSION else None

    def snapshot(at=None):
        block = at or chain.head()[1]
        height = int(chain.call("chain_getHeader", block)["number"], 16)
        epoch = chain.query({"SubnetEpoch": {"asset": asset}}, block)
        member = epoch["members"][uid]
        backing = chain.query({"ScoringStake": {"asset": asset}}, block)
        funds = chain.query({"Account": {"account": actor}}, block)
        return dict(height=height, block=block, permit=member["permitted"], row=member["weights"],
                    updated=member["updated"], effectiveAlpha=backing[uid], signerNonce=funds["nonce"],
                    signerFree=funds["free"], lastThrough=epoch["last"]["through"] if epoch["last"] else None)

    def row():
        return s.cli("validator", "weights", "set", "--netuid", netuid, "--uids", str(uid), "--weights", "1", "--yes")

    def expect_preview_denied():
        before = snapshot()
        try:
            row()
        except RuntimeError as error:
            assert "no validator permit" in str(error), error
        else:
            raise AssertionError("ordinary hotkey submitted a self score before election")
        after = snapshot()
        assert before["signerNonce"] == after["signerNonce"] and before["signerFree"] == after["signerFree"]
        assert not after["permit"] and not after["row"]
        return after

    native_only = expect_preview_denied()
    assert native_only["effectiveAlpha"] == 0
    start = s.cli("owner", "sudo", "start", "--netuid", netuid, "--yes")
    holdings = {"Holding": dict(asset=asset, account=chain.account(owner["address"]))}
    wait_for(lambda: chain.query(holdings)["balance"], lambda amount: amount >= 1_000_000_000, "first owner reward")
    delegation = s.cli("owner", "subnet", "stake", "ELECT", hotkey["address"], "1")
    staked = snapshot(delegation["block"])
    assert staked["effectiveAlpha"] >= 1_000_000_000 and not staked["permit"] and not staked["row"], staked
    expect_preview_denied()

    # Submit the existing public runtime call with a valid signature. The CLI refused it locally above.
    source = s.home / "wallets/accounts/validator/hotkeys/default/wallet.key"
    height, parent = chain.head()
    before = snapshot(parent)
    action = {"Paid": {"fee": "Native", "call": {"Epoch": {"SetWeights": {"asset": asset, "weights": [[uid, 65535]]}}}}}
    signed = local(chain.wallet, "sign", source, data={"genesis": chain.genesis, "nonce": before["signerNonce"], "action": action})
    chain.submit(signed)
    rejected = chain.wait(signed, height, finalized=True, parent=parent)
    error = bytes(rejected["receipt"]["error"]).decode()
    assert "validator has no epoch permit" in error, error
    refused_at = snapshot(rejected["block"])
    assert not refused_at["permit"] and not refused_at["row"]
    assert refused_at["updated"] == before["updated"] and refused_at["effectiveAlpha"] >= 1_000_000_000
    assert refused_at["signerNonce"] == before["signerNonce"] + 1
    prior = snapshot(chain.call("chain_getHeader", rejected["block"])["parentHash"])
    assert rejected["receipt"]["fee"] > 0 and rejected["receipt"]["account"] == actor
    assert rejected["receipt"]["nonce"] == prior["signerNonce"]

    elected = wait_for(snapshot, lambda view: view["permit"], "permit at next subnet settlement")
    assert not elected["row"] and elected["updated"] == before["updated"] and elected["lastThrough"] > staked["lastThrough"]
    # Find the exact state transition even if finality or the host delivered multiple new blocks.
    while True:
        previous = snapshot(chain.call("chain_getHeader", elected["block"])["parentHash"])
        if not previous["permit"]:
            break
        elected = previous
    assert not previous["row"] and previous["effectiveAlpha"] == elected["effectiveAlpha"]
    submitted = row()
    result = snapshot(submitted["block"])
    assert result["permit"] and result["row"] == [[uid, 65535]] and submitted["receipt"]["error"] is None
    s.note("ordinaryValidatorElection", dict(netuid=int(netuid), validatorHotkey=hotkey["address"], uid=uid,
           nomination=nomination["block"], nativeNominated=staking["nominatedGrains"], registration=enrollment["block"],
           commissionPublished=commission["block"] if commission else None, stableOperator=stable,
           activation=start["block"], nativeOnlyRefusal=native_only, fundedWithoutPermit=staked,
           rawSelfRefusal=dict(error=error, extrinsic=signed["extrinsic_hash"], parent=prior,
                               state=refused_at, fee=rejected["receipt"]["fee"]),
           beforeElection=previous, election=elected, afterSelfGrade=result, acceptedExtrinsic=submitted["extrinsic_hash"]))


if __name__ == "__main__":
    run_scenario("ordinary-validator-election", exercise)
