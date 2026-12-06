"""Exercise owner, participant and endpoint command aliases on a fresh v36 subnet."""
from common import run_scenario
from hyperparameters import verify_read_only_limits


def exercise(s):
    assert s.report["spec"] >= 36
    chain = s.chain
    owner = s.cli("owner", "wallet", "create", "--unencrypted")
    member = s.cli("member", "wallet", "create", "--unencrypted")
    hot = s.cli("owner/default", "wallet", "show")
    for address, amount in ((owner["address"], "3.1"), (member["address"], "0.02"), (hot["address"], "0.05")):
        s.cli("operator", "transfer", amount, "--to", address)
    for group in ("subnet", "subnets"):
        quote = s.cli("owner", group, "create-cost")
        assert quote["open"] and quote["burn_grains"] == 10**9

    for symbol, maximum, start in (("FIRST", "1", ("hparams", "start")), ("SECOND", "2", ("tx", "start_call"))):
        created = s.cli("owner", "tx", "register_subnet", symbol, "--max-burn", maximum, "--yes")
        base = {"asset": list(symbol.encode())}
        netuid = chain.query({"Netuid": base}, created["block"])
        ref = ["--netuid", str(netuid)]
        unstarted = s.cli("owner", "hparams", "check-start", *ref)
        assert unstarted["registered_at"] == created["height"] and unstarted["first_emission_block"] is None
        started = s.cli("owner", *start, *ref, "--yes")
        schedule = s.cli("member", "sudo", "check-start", *ref)
        assert schedule["first_emission_block"] == started["height"] + 1
    for group in ("subnet", "subnets"):
        admission = s.cli("member", group, "burn-cost", *ref)
        assert admission["netuid"] == netuid and admission["admission"] == "Open" and admission["amount"] == 0
    verify_read_only_limits(s, "owner", netuid, "sudo")
    enrolled = s.cli("member", "tx", "burned_register", *ref, "-H", "default", "--yes")
    roster = chain.query({"Neurons": base}, enrolled["block"])
    assert roster[1]["coldkey"] == chain.account(member["address"])
    designated = s.cli("member", "query", "subnet_owner_hotkey", *ref)["designation"]
    assert designated["hotkey"] == chain.account(hot["address"]) and designated["uid"] == 0

    for group, command in (("tx", "set_subnet_identity"), ("sudo", "set_identity"),
                           ("hparams", "set-identity"), ("hparams", "set_identity")):
        name = group + " " + command
        edit = s.cli("owner", group, command, *ref, "--name", name, "--yes")
        identity = chain.query({"SubnetIdentity": {"netuid": netuid}}, edit["block"])
        assert bytes(identity["subnet_name"]).decode() == name
    for group in ("sudo", "hparams"):
        for command in ("get-identity", "get_identity"):
            assert s.cli("member", group, command, str(netuid))["identity"]["subnet_name"] == name
    assert s.cli("member", "query", "subnet_identity", *ref)["identity"]["subnet_name"] == name

    s.cli("owner", "sudo", "set", *ref, "--name", "serving_rate_limit", "--value", "0", "--yes")
    serving = {"Serving": dict(base, hotkey=chain.account(hot["address"]))}
    certificate = "0x01" + "bd" * 32
    for port, command in enumerate(("serve-axon", "serve_axon", "serve-axon-tls", "serve_axon_tls",
                                    "serve_prometheus", "reset-axon", "reset_axon"), start=8100):
        flags = [] if command.startswith("reset") else ["--ip", "192.0.2.15", "--port", str(port)]
        if "tls" in command:
            flags.extend(["--certificate", certificate])
        tx = s.cli("owner", "tx", command, *ref, "-H", "default", *flags, "--yes")
        state = chain.query(serving, tx["block"])
        endpoint = state["prometheus" if "prometheus" in command else "axon"]
        assert endpoint[0] == tx["height"] and endpoint[1]["port"] == (1 if command.startswith("reset") else port)
        if "tls" in command:
            assert state["certificate"]["public_key"] == [189] * 32
    s.note("ownerCommandAliases", {"netuid": netuid, "registration": created["block"], "activation": started["block"],
                                   "admittedUid": roster[1]["uid"], "finalEndpointReset": tx["block"]})


if __name__ == "__main__":
    run_scenario("owner-aliases", exercise)
