"""Exercise the designated Yuma owner's signing exception before the first epoch."""
from common import run_scenario


def exercise(s):
    assert s.report["spec"] == 36
    owner = s.cli("owner", "wallet", "create", "--unencrypted")
    miner = s.cli("miner", "wallet", "create", "--unencrypted")
    signer = s.cli("owner/default", "wallet", "show")
    second = s.cli("miner/default", "wallet", "show")
    for address, funds in ((owner["address"], "4"), (miner["address"], "0.05"),
                           (signer["address"], "0.05"), (second["address"], "0.05")):
        s.cli("operator", "transfer", funds, "--to", address)
    owner_key = s.chain.account(owner["address"])

    def create(name, mode, maximum):
        result = s.cli("owner", "subnet", "create", name, "--mode", mode, "--max-burn", maximum, "--yes")
        registered = s.chain.query({"LastSubnetRegistration": {"owner": owner_key}}, result["block"])
        asset = registered["asset"]
        netuid = registered["netuid"]
        s.cli("miner", "subnet", "register", "--netuid", str(netuid), "--yes")
        state = s.chain.query({"SubnetEpoch": {"asset": asset}})
        assert len(state["members"]) == 2 and not state["members"][0]["permitted"] and not state["members"][1]["permitted"]
        assert state["last"] is None
        return netuid, asset

    def set_row(wallet, netuid, target):
        return s.cli(wallet, "weights", "set", "--netuid", str(netuid), "--uids", str(target), "--weights", "1", "--yes")

    def denied(wallet, key, netuid, target):
        account = {"Account": {"account": s.chain.account(key["address"])}}
        before = s.chain.query(account)["nonce"]
        try:
            set_row(wallet, netuid, target)
        except RuntimeError as error:
            assert "no validator permit" in str(error), error
        else:
            raise AssertionError("unelected work key was allowed to submit a nonself row")
        after = s.chain.query(account)["nonce"]
        assert before == after
        return {"nonceBefore": before, "nonceAfter": after, "target": target}

    netuid, asset = create("OWNERY", "Yuma", "1")
    null, null_asset = create("OWNERN", "Null", "2")
    null_rejected = denied("owner", signer, null, 1)
    miner_rejected = denied("miner", second, netuid, 0)
    result = set_row("owner", netuid, 1)
    at = result["block"]
    member = s.chain.query({"SubnetEpoch": {"asset": asset}}, at)["members"][0]
    assert not member["permitted"] and member["weights"] == [[1, 65535]] and result["receipt"]["error"] is None
    assert s.chain.query({"SubnetOwnerHotkey": {"netuid": netuid}}, at)["hotkey"] == s.chain.account(signer["address"])
    reassignment = s.cli("owner", "sudo", "set", "--netuid", str(netuid), "--name", "sn_owner_hotkey",
                         "--value", second["address"], "--yes")
    former_rejected = denied("owner", signer, netuid, 1)
    replacement = set_row("miner", netuid, 0)
    new_member = s.chain.query({"SubnetEpoch": {"asset": asset}}, replacement["block"])["members"][1]
    assert not new_member["permitted"] and new_member["weights"] == [[0, 65535]]
    assert s.chain.query({"Subnet": {"asset": null_asset}})["subnet"]["owner"] == owner_key

    def brief(tx):
        return {name: tx[name] for name in ("height", "block", "extrinsic_hash", "receipt")}
    s.note("ownerWeightException", dict(yumaNetuid=netuid, nullNetuid=null, permitBefore=False,
           roleRegisteredAtUid=0, ownerYuma=brief(result), ownerRow=member["weights"],
           normalYumaRejected=miner_rejected, unelectedNullOwnerRejected=null_rejected,
           reassign=brief(reassignment), formerOwnerRejected=former_rejected, replacement=brief(replacement),
           replacementPermit=new_member["permitted"], replacementRow=new_member["weights"]))


if __name__ == "__main__":
    run_scenario("owner-weight-exception", exercise)
