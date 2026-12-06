"""Check active and scheduled owner parameters through the public CLI on a disposable chain."""
from common import run_scenario
from personal_rehearsal import wait_for


def verify_read_only_limits(s, wallet, netuid, group):
    ref = ["--netuid", str(netuid)]
    for name in ("max_weights_limit", "weights_rate_limit"):
        row = s.cli(wallet, group, "get", *ref, "--name", name)
        assert row["owner_settable"] is False and name in row["parameters"], row
        try:
            s.cli(wallet, group, "set", *ref, "--name", name, "--value", "7", "--yes")
        except RuntimeError as error:
            assert f"owner-unsettable hyperparameter '{name}'" in str(error), error
        else:
            raise AssertionError((group, name, "owner-settable"))


def exercise(s):
    assert s.report["spec"] >= 35
    chain = s.chain
    owner = s.cli("owner", "wallet", "create", "--unencrypted")
    member = s.cli("member", "wallet", "create", "--unencrypted")
    s.cli("operator", "transfer", "1.1", "--to", owner["address"])
    s.cli("operator", "transfer", "0.01", "--to", member["address"])
    created = s.cli("owner", "tx", "register-subnet", "HPARAM", "--tempo", "8", "--max-burn", "1", "--yes")
    base = {"asset": list(b"HPARAM")}
    uid = chain.query({"Netuid": base}, created["block"])
    assert uid is not None
    ref = ["--netuid", str(uid)]
    member_hot = s.cli("member/default", "wallet", "show")
    joined = s.cli("member", "tx", "burned-register", *ref, "-H", member_hot["address"], "--yes")
    members = chain.query({"Neurons": base}, joined["block"])
    assert len(members) == 2 and members[1]["hotkey"] == chain.account(member_hot["address"])
    start = s.cli("owner", "tx", "start-call", *ref, "--yes")
    first = chain.query({"SubnetStartSchedule": {"netuid": uid}}, start["block"])
    assert first["first_emission_block"] == start["height"] + 1
    for action in ("token-symbols", "token_symbols"):
        assert s.cli("member", "query", action) == {"0": "SILT", str(uid): "HPARAM"}
    for action in ("subnet-start-schedule", "subnet_start_schedule"):
        scheduled = s.cli("member", "query", action, *ref)
        assert scheduled == {"netuid": uid, "registered_at": created["height"], "earliest_start_block": created["height"],
                             "start_call_delay": 0, "current_block": scheduled["current_block"]}
        assert scheduled["current_block"] >= start["height"]
    all_params = s.cli("member", "hparams", "get", *ref)
    verify_read_only_limits(s, "owner", uid, "hparams")
    expected = {"weights_version": 0, "min_allowed_weights": 0, "commit_reveal_period": 0,
                "tempo": 8, "commit_reveal_weights_enabled": False}
    for key, value in expected.items():
        assert all_params["parameters"][key] == value, (key, all_params)
    if s.report["spec"] >= 36:
        assert all_params["parameters"]["serving_rate_limit"] == 50
    assert not all_params["pending"]
    words = ["sudo", "set", *ref, "--name", "weights_version", "--value", "6", "--yes"]
    try:
        s.cli("member", *words)
    except RuntimeError as error:
        assert "owner" in str(error).lower(), error
    else:
        raise AssertionError("non-owner set an owner parameter")
    assert not s.cli("member", "sudo", "get", *ref)["pending"]

    def raw(name, block=None):
        if name == "weights_version":
            state = chain.query({"WeightsVersion": base}, block)
            return state["minimum"], (state["pending"] or [None])[0]
        if name == "min_allowed_weights":
            state = chain.query({"GradePolicy": base}, block)
            waiting = state["pending"][0][name] if state["pending"] else None
            return state["active"][name], waiting
        state = chain.query({"WeightCommitments": dict(base, validator=[0]*32)}, block)["policy"]
        return state["period"], (state["pending"] or [None])[0]

    changes = []
    for alias, name, value in [("sudo", "weights_version", 6), ("hparams", "min_allowed_weights", 1),
                               ("sudo", "commit_reveal_period", 2)]:
        old, pending = raw(name)
        assert pending is None and old != value
        tx = s.cli("owner", alias, "set", *ref, "--name", name, "--value", str(value), "--yes")
        assert raw(name, tx["block"]) == (old, value)
        read = s.cli("member", alias, "get", *ref, "--name", name)
        if raw(name, read["block"])[1] is not None:
            assert read["parameters"] == {name: old} and read["pending"] == {name: value}, read
        wait_for(lambda: raw(name), lambda result: result == (value, None), "owner parameter effective at next epoch")
        active = s.cli("member", "sudo", "get", *ref, "--name", name)
        assert active["parameters"] == {name: value} and active["pending"] == {}, active
        changes.append(dict(name=name, before=old, approved=value, included=tx["block"], height=tx["height"],
                            effectiveBy=active["block"], effectiveHeight=active["height"]))
    now = s.cli("member", "hparams", "get", *ref)
    assert now["parameters"]["commit_reveal_weights_enabled"] is True and now["pending"] == {}
    for change in changes:
        assert now["parameters"][change["name"]] == change["approved"]
    s.note("ownerAliases", dict(netuid=uid, created=created["block"], started=start["block"], member=joined["block"]))
    s.note("hyperparameters", dict(initial=all_params["parameters"], unchangedByForeignColdkey=True, changes=changes,
                                   final=now["parameters"]))


if __name__ == "__main__":
    run_scenario("owner-hyperparameters", exercise)
