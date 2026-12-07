"""Verify named custody, staking and reward reporting through the operator CLI."""
import json
import hashlib
from pathlib import Path
import secrets

from common import run_scenario


def exercise(s):
    """Use fresh encrypted wallets and independently check chain state at the returned blocks."""
    password = secrets.token_urlsafe(32)
    if not s.localnet:
        assert s.cli("operator", "config", "get") == {}
        assert s.cli("operator", "config", "set", "network", "local") == {"network": "local"}
        assert s.cli("operator", "config", "get", "network") == "local"
        assert s.cli("operator", "config", "unset", "network") == {}
    raw = s.cli("archived", "wallet", "create", "--unencrypted")
    holder = s.cli("holder", "wallet", "create", password=password)
    wallets = s.home / "wallets"
    assert s.cli("holder", "wallet", "show") == holder
    assert holder in s.cli("holder", "wallet") and raw in s.cli("operator", "wallet", "list")
    assert "holder" in s.text("holder", "wallet")
    key = wallets / "accounts/holder/wallet.key"
    assert key.stat().st_mode & 0o077 == 0 and key.read_bytes().startswith(b"SILTML31")
    protected = s.cli("archived", "wallet", "encrypt-backup", password=password)
    assert protected["account"] == raw["account"]
    backup = wallets / "accounts/archived/wallet.encrypted-backup"
    assert s.cli("archived", "wallet", "verify-backup", backup, password=password)["account"] == raw["account"]
    if s.localnet:
        name = "exported backup.key"
        output = s.invoke("archived", ["wallet", "encrypt-backup", "--output", name], machine=False, password=password)
        target = wallets / name
        data = target.read_bytes()
        assert str(target) in output and len(data) == 116 and data.startswith(b"SILTML31")
        host_copy = s.directory / "saved copy.key"
        host_copy.write_bytes(data)
        for value in (name, Path("/wallets") / name, host_copy):
            assert s.cli("archived", "wallet", "verify-backup", value, password=password)["account"] == raw["account"]
        assert target.read_bytes() == host_copy.read_bytes() == data
        (wallets / "external").symlink_to("/tmp", target_is_directory=True)
        for value, error in (("/tmp/ephemeral.key", "write Docker wallet backups"), ("../escape.key", "without '..'"),
                             ("external/escape.key", "outside the persistent wallet vault")):
            try:
                s.cli("archived", "wallet", "encrypt-backup", "--output", value, password=password)
            except RuntimeError as failed:
                assert error in str(failed)
            else:
                raise AssertionError("backup escaped its persistent vault")
        s.note("persistentBackup", {"bytes":len(data), "sha256":hashlib.sha256(data).hexdigest(), "escapedPathsRejected":3})
    assert s.cli("holder", "wallet", "verify-backup", password=password)["account"] == holder["account"]
    try:
        s.cli("holder", "wallet", "verify-backup", password=password + "-wrong")
    except RuntimeError as error:
        assert "password" in str(error).lower()
    else:
        raise AssertionError("wrong password accepted")
    members = sorted(list(bytes.fromhex(r["account"])) for r in (s.operator, holder, raw))
    request = {"genesis": s.chain.genesis, "intent": {"spec_version":34,"generation":1,"nonce":7,
               "change":{"Rotate":{"members":members,"earliest_height":200}}}}
    request_file = (s.directory if s.localnet else wallets) / "proposal.json"
    request_file.write_text(json.dumps(request))
    approval = s.cli("holder","wallet","approve-release", request_file, password=password)
    acceptance = s.cli("holder","wallet","accept-steward", request_file, password=password)
    assert approval["account"] == acceptance["account"] == holder["account"] and approval["proof"]
    assert approval["intent"] == request["intent"] and approval["proposal_hash"] == acceptance["proposal_hash"]
    assert acceptance["extrinsic"].startswith("0x")
    s.note("encryptedBackupAndStewardProposal", {"wrongPasswordRejected":True,"proposal":approval["proposal_hash"]})
    genesis = s.chain.genesis
    assert s.cli("operator","status")["genesis"] == genesis and s.cli("operator","election")["anchor"]
    assert any(row["address"] == s.operator["address"] for row in s.cli("operator","validators")["validators"])
    def funds(wallet, block):
        account = list(bytes.fromhex(wallet["account"]))
        return s.chain.query({"Account":{"account":account}}, block)
    payment = ("wallet", "transfer", "--dest", "holder", "--amount", "0.8")
    if not s.localnet:
        assert s.cli("operator", "addresses", "list") == {}
        assert s.cli("operator", "addresses", "add", "receiver", holder["address"]) == {"receiver": holder["address"]}
        assert s.cli("operator", "addresses", "show", "receiver") == holder["address"]
        payment = ("wallet", "transfer", "--dest", "receiver", "--amount", "0.8")
    before = s.cli("holder", "wallet", "balance")
    quote = s.cli("operator", *payment, "--dry-run")
    assert quote["recipient"] == holder["address"] and quote["total_grains"] == 800_000_000 + quote["fee_grains"]
    assert s.cli("holder", "wallet", "balance")["freeGrains"] == before["freeGrains"]
    sent = s.cli("operator", *payment, "--yes")
    assert sent["finalized"] and funds(holder,sent["block"])["free"] == 800_000_000
    if not s.localnet:
        assert s.cli("operator", "addresses", "remove", "receiver") == {}
    # Keep the live test signer first in the election while rotating an unelected candidate.
    founder = s.cli("operator","stake","bond","--amount","0.35","--yes")
    candidate = s.cli("operator","transfer","0.25","--to",raw["address"])
    assert funds(raw,candidate["block"])["free"] == 250_000_000
    quote = s.cli("operator", "stake", "add", "--amount", "0.01", "--validator", s.operator["address"], "--dry-run")
    assert quote["operation"] == "Add stake" and quote["amount_grains"] == 10_000_000
    bonded = s.cli("archived","bond","0.15")
    assert funds(raw,bonded["block"])["stake"]["bonded"] == 150_000_000
    rotated = s.cli("archived","rotate-session")
    stake = funds(raw,rotated["block"])["stake"]
    assert rotated["requestedSigningKey"] in [bytes(value).hex() for value in (stake["next_key"],stake["signing_key"]) if value]
    assert "elected" in s.text("operator","validators").lower()
    for words, delta in ((("nominate","0.2",s.operator["address"]),200_000_000),
                         (("stake","add","--amount","0.05","--validator",s.operator["address"],"--yes"),50_000_000),
                         (("unstake","0.02"),-20_000_000),(("unbond","0.01"),-10_000_000),
                         (("stake","remove","--amount","0.02","--yes"),-20_000_000)):
        receipt = s.cli("holder",*words,password=password)
        parent = s.chain.call("chain_getHeader",receipt["block"])["parentHash"]
        def principal(block):
            return (funds(holder, block)["stake"]["nomination"] or [0])[0]
        assert receipt["finalized"] and principal(receipt["block"]) - principal(parent) == delta
    assert s.cli("holder","stake")["nominatedGrains"] == 200_000_000
    assert s.cli("holder","stake","list")["targets"] == [s.operator["address"]]
    for words, expected in ((("set-payee","staked"),"Staked"),(("stake","set-payee","free","--yes"),"Free")):
        receipt = s.cli("holder",*words,password=password)
        assert s.chain.query({"StakePayee":{"account":list(bytes.fromhex(holder["account"]))}}, receipt["block"]) == expected
    end = s.chain.head()[0]
    window = ["--from-block",str(end - 3),"--to-block",str(end)]
    earnings = s.cli("holder","rewards",*window)
    assert earnings == s.cli("holder","stake","rewards",*window)
    assert earnings["throughHash"] == s.chain.call("chain_getBlockHash",end)
    if s.localnet:
        # The historical scenario separately covers a successful withdrawal from a matured queue.
        for words in (("withdraw",),("stake","withdraw","--yes")):
            try:
                s.cli("holder",*words,password=password)
            except RuntimeError as error:
                assert "nothing withdrawable" in str(error)
            else:
                raise AssertionError("unexpected withdrawal from an empty queue")
        for group in ("subnet","subnets"):
            assert s.cli("operator",group,"list")["subnets"] == []
    s.note("finalizedStakeAndRotation", {"founderBondBlock":founder["block"],"rotationBlock":rotated["block"],
                                        "positionChecked":200_000_000,"rewardsThrough":end})


if __name__ == "__main__":
    run_scenario("accounts",exercise)
