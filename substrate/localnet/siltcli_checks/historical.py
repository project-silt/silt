"""Test classical account migration and queued withdrawals on a pre-instant-exit chain."""
import json
import os
import secrets
import subprocess

from common import CLI, run_scenario
from personal_rehearsal import wait_for


def terminal_import(s, address, phrase, password):
    import pexpect
    # Docker owns the terminal; each secret is entered only after its hidden-input prompt.
    env = {k: v for k, v in os.environ.items() if not k.startswith("SILT")}
    env.update(s.launcher_env, SILT_LOCALNET_HOME=str(s.home))
    child = pexpect.spawn(str(CLI), ["localnet", "--account", "imported", "legacy-wallet",
                          "import-bittensor", "--expect-address", address, "--json"],
                          env=env, cwd=str(s.directory), encoding="utf-8", timeout=90)
    try:
        for index, (prompt, answer) in enumerate((("Bittensor mnemonic or secret URI: ", phrase),
                               ("Wallet encryption password: ", password),
                               ("Confirm wallet encryption password: ", password))):
            # Ignore terminal history in any failure message: it can contain key material.
            if child.expect_exact([prompt, pexpect.EOF, pexpect.TIMEOUT]) != 0:
                detail = child.before.strip()[-700:] if index == 0 else "hidden input already supplied"
                raise RuntimeError(f"historical Docker import stopped before prompt {index + 1}: {detail}")
            child.sendline(answer)
        if child.expect([pexpect.EOF, pexpect.TIMEOUT]) != 0:
            raise RuntimeError("historical Docker import timed out")
        lines = child.before.splitlines()
        start = next((i for i, line in enumerate(lines) if line == "{"), None)
        public = "\n".join(lines[start:]) if start is not None else None
    finally:
        child.close(force=True)
    if child.exitstatus != 0 or not public:
        raise RuntimeError("historical Docker import did not return the expected account")
    s.report["commands"].append({"command": "localnet legacy-wallet import-bittensor", "format": "json"})
    return json.loads(public)


def historical_container(s):
    # The upstream worker supplies bittensor-wallet. The v31 signer supports both
    # encrypted classical keys and v28 transactions. Build using already-local ingredients.
    recipe = """FROM silt-sdk:key-migration-v31-reviewed AS signer
FROM silt-bittensor-worker:10.3.0
COPY --from=signer /usr/local/bin/silt-wallet /usr/local/bin/silt-wallet
RUN mkdir -p /opt/silt/substrate/clients && ln -s /opt/silt/substrate/clients/siltcli /usr/local/bin/siltcli
ENTRYPOINT []
"""
    context = s.directory / "build"
    context.mkdir()
    image = subprocess.check_output(["docker", "build", "--quiet", "--network", "none", "-f", "-", context],
                                    text=True, input=recipe).strip().splitlines()[-1]
    s.launcher_env["SILT_LOCALNET_HISTORICAL_WALLET_IMAGE"] = image


def exercise(s):
    """Require a classical-codec --wallet-bin, an sr25519-capable Python wallet, and a historical v28 image."""
    from bittensor_wallet import Keypair, Wallet
    assert s.report["spec"] == 28
    password = secrets.token_urlsafe(30)
    directory = s.home / "wallets" / "bittensor"
    bt = Wallet(name="rehearsal",hotkey="work",path=str(directory))
    hot = Keypair.create_from_mnemonic(Keypair.generate_mnemonic())
    bt.set_hotkey(hot, encrypt=False)
    phrase = Keypair.generate_mnemonic()
    imported_address = Keypair.create_from_mnemonic(phrase).ss58_address
    if s.localnet:
        historical_container(s)
        restored = terminal_import(s, imported_address, phrase, password)
    else:
        restored = s.cli("imported","legacy-wallet","import-bittensor","--expect-address",imported_address,
                         input_text=phrase+"\n",password=password)
    linked = s.cli("linked","legacy-wallet","link-bittensor","--wallet-name","rehearsal","--wallet-hotkey","work",
                   "--wallet-path",directory,"--expect-address",hot.ss58_address)
    assert linked["scheme"] == restored["scheme"] == "sr25519"
    assert linked["bittensor_address"] == hot.ss58_address and restored["bittensor_address"] == imported_address
    assert not (s.home / "wallets/accounts/linked/wallet.key").exists()
    for name, who in (("imported",restored),("linked",linked)):
        assert s.cli(name,"wallet","show")["address"] == who["address"]
        s.cli("operator","transfer","0.2","--to","bittensor:"+who["bittensor_address"])
        receipt = s.cli(name,"transfer","0.01","--to",s.operator["address"],password=password)
        assert receipt["finalized"] and bytes(receipt["receipt"]["account"]).hex() == who["account"]
    s.note("classicalSignatures", {"distinctAccounts":restored["account"] != linked["account"],"linkedKeyStaysInKeystore":True})
    for name, withdraw in (("imported",("withdraw",)),("linked",("stake","withdraw","--yes"))):
        s.cli(name,"nominate","0.08",s.operator["address"], password=password)
        result = s.cli(name,"unbond","0.08",password=password)
        assert result["immediate"] is False
        wait_for(lambda: s.cli(name,"stake","list"),lambda row:row["withdrawableGrains"] == 80_000_000,
                 "mature historical nomination")
        paid = s.cli(name,*withdraw,password=password)
        assert paid["withdrawn_grains"] == 80_000_000 and paid["finalized"]
        assert s.cli(name,"stake")["unlocking"] == []
        s.note(" ".join(withdraw),{"amount":paid["withdrawn_grains"],"block":paid["block"]})


if __name__ == "__main__":
    run_scenario("historical",exercise)
