"""Check the owner's terminal prompts and the first issued alpha on a disposable chain."""
import os
import re

import pexpect

from common import CLI, CLIENT_OVERRIDE, run_scenario
from personal_rehearsal import wait_for


def exercise(s):
    if s.report["spec"] >= 35:
        from owner_start import check_owner_start
        return check_owner_start(s)
    asset = {"asset": list(b"OWNER")}
    chain = s.chain
    env = {k: v for k, v in os.environ.items() if not k.startswith("SILT")}
    env.update(SILTCLI_HOME=str(s.home / "wallets"), SILT_RPC=chain.endpoint,
               SILT_GENESIS=chain.genesis, SILT_WALLET_BIN=str(chain.wallet),
               SILTCLI_CONFIG=str(s.directory / "cli-config.json"))

    def terminal(confirm, *options):
        with pexpect.spawn(str(CLIENT_OVERRIDE or CLI), ["subnet", "create", *options], env=env, encoding="utf-8",
                           cwd=str(s.directory), timeout=120) as child:
            child.expect_exact("Wallet [operator]: ")
            child.sendline("")
            child.expect_exact("Alpha ticker (e.g. VECTOR): ")
            child.sendline("OWNER")
            child.expect_exact("Submit this transaction? [y/N] ")
            preview = child.before
            for field in ("Burn quote", "Burn limit", "Network fee", "Total debit", "First issuance"):
                assert field in preview, preview
            child.sendline("y" if confirm else "")
            child.expect(pexpect.EOF)
            output = child.before
        assert child.exitstatus == 0, output
        return preview, output

    quote = s.cli("operator", "subnets", "create-cost")
    assert quote["open"] and quote["burn_grains"] == 10**9
    assert "Registration burn" in s.text("operator", "subnet", "create-cost")
    before = chain.query({"Account": {"account": list(bytes.fromhex(s.operator["account"]))}})
    preview, cancelled = terminal(False)
    assert "360 blocks" in preview and "cancelled" in cancelled
    assert chain.query({"Netuid": asset}) is None
    assert chain.query({"Account": {"account": list(bytes.fromhex(s.operator["account"]))}})["nonce"] == before["nonce"]
    preview, made = terminal(True, "--tempo", "8")
    height = int(re.search(r"Finalized at block (\d+)", made)[1])
    def at(block_height):
        return chain.call("chain_getBlockHash", block_height)
    def net(block):
        return chain.query({"Subnet": asset}, block)["subnet"]
    registered = net(at(height))
    uid = chain.query({"Netuid": asset}, at(height))
    assert registered["born"] == height and registered["issued"] == 0
    assert registered["registration_burn"] == quote["burn_grains"]
    assert registered["owner"] == list(bytes.fromhex(s.operator["account"]))
    assert f"netuid {uid}" in made and f"First epoch due at block {height + 8}" in made
    wait_for(lambda: chain.head()[0], lambda n: n >= height + 8, "empty first epoch")
    assert net(at(height + 8))["issued"] == 0
    empty = chain.query({"SubnetEpoch": asset}, at(height + 8))
    assert empty["through"] == height + 8 and empty["last"]["issued"] == 0
    s.cli("operator", "subnet", "register", "--netuid", str(uid))
    wait_for(lambda: net(chain.head()[1])["issued"], lambda q: q > 0, "first populated epoch payout")
    first = next(n for n in range(height + 9, chain.head()[0] + 1) if net(at(n))["issued"] > 0)
    last = chain.query({"SubnetEpoch": asset}, at(first))["last"]
    assert net(at(first - 1))["issued"] == 0 and last["issued"] == 2 * 10**9
    assert last["owner_reward"] == 360_000_000
    s.note("ownerRegistration", dict(netuid=uid, registrationBlock=height, registrationHash=at(height),
           burnGrains=registered["registration_burn"], issuedAtRegistration=0, emptyEpochBlock=height+8,
           firstIssuanceBlock=first, firstIssuanceHash=at(first), issuedGrains=last["issued"],
           ownerGrains=last["owner_reward"], defaultTempo=360, exercisedTempo=8, cancelledNonceUnchanged=True))


if __name__ == "__main__":
    run_scenario("owners", exercise)
