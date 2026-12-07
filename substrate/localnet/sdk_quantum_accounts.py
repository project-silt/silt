"""Exercise historical and fresh account policies on two isolated five-node Docker networks."""
import argparse
import json
from pathlib import Path
import secrets
import tempfile

from sdk_docker import common_hash, wait
from sdk_funded_localnet import launch_funded_localnet
from sdk_live_upgrade import code_sha
from sdk_operator_key_migration import docker_wallet
from sdk_wallet import local, require


def exercise(home, policy, image, wallet, legacy_wallet, key, classic, password):
    pq_only = policy == 32
    spec_name = "silt-pq" if pq_only else "silt-sdk"
    network = home / f"network-{policy}"
    with launch_funded_localnet(network, image, wallet, expected_version=policy) as (chain, holder, meta):
        version = chain.call("state_getRuntimeVersion", chain.genesis)
        require(version["specName"] == spec_name, "unexpected chain signing policy")
        beneficiary = list(bytes.fromhex(holder["account"]))
        ledger = list(bytes.fromhex(classic["account"]))
        funded_grains = 100_000_000
        payment = 5_000_000
        # Fund an explicitly known historical ledger ID using a low-level test
        # transaction. An SS58 address alone does not establish a receiving key.
        funding = chain.send(network / "wallets/accounts/operator/wallet.key",
                             {"Transfer": {"to": ledger, "amount": funded_grains}})
        require(funding["receipt"] and funding["receipt"]["error"] is None, "ML-DSA funding failed")
        original = chain.query({"Account": {"account": ledger}}, funding["block"])
        require(original["free"] == funded_grains and original["nonce"] == 0, "unexpected funded test state")
        payload = dict(genesis=chain.genesis, nonce=0, action={"Transfer": {"to": beneficiary, "amount": payment}},
                       wallet_password=password)
        signed = local(legacy_wallet, "sign", key, data=payload)
        require(signed["account"] == classic["account"], "incorrect historical signer")
        height, block = chain.head()
        accepted = None
        if pq_only:
            try:
                chain.submit(signed)
            except ValueError as err:
                rejection = str(err)
                require(any(word in rejection.lower() for word in ("bad proof", "badproof", "bad signature")),
                        "classical transaction rejected for an unexpected reason: " + rejection)
            else:
                raise AssertionError("quantum-only chain admitted a legacy transaction")
        else:
            chain.submit(signed)
            accepted = chain.wait(signed, height, parent=block)
            require(accepted["receipt"] and accepted["receipt"]["error"] is None, "historical payment failed")
            rejection = None

        peers = [*meta["validators"], meta["observer"]]
        end = max(height + 2, (accepted or funding)["height"])
        wait("five nodes finalizing after the policy check", lambda: min(p.final() for p in peers) >= end)
        final = common_hash(peers, end)
        require(final, "nodes disagree after account policy check")
        after = chain.query({"Account": {"account": ledger}}, final)
        observed = 0
        for number in range(funding["height"], end + 1):
            at = chain.call("chain_getBlockHash", number)
            observed += chain.call("chain_getBlock", at)["block"]["extrinsics"].count(signed["extrinsic"])
        expected_debit = 0 if pq_only else payment + accepted["receipt"]["fee"]
        require(after["free"] == funded_grains - expected_debit and after["nonce"] == int(not pq_only)
                and observed == int(not pq_only), "unexpected nonce, fee, or payment inclusion")
        return dict(runtime=dict(specName=spec_name, specVersion=policy), operatorImage=meta["image"],
                    wasmSha256=code_sha(chain.endpoint, chain.genesis),
                    launch=meta["launch"], fundingBlock=funding["block"], mlDsaPaymentFinalized=True,
                    fundedLegacyLedger=classic["account"], legacySpendHash=signed["extrinsic_hash"],
                    legacyOpeningGrains=funded_grains, legacyClosingGrains=after["free"],
                    legacyClosingNonce=after["nonce"], legacySpendInclusions=observed,
                    legacySpendRejection=rejection, finalHeight=end, agreedFinalHash=final)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="silt-sdk:quantum-accounts-v32")
    parser.add_argument("--historical-image", default="silt-sdk:key-migration-v31-reviewed")
    parser.add_argument("--wallet", required=True, type=Path, help="native wallet for public queries and ML-DSA payments")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-quantum-accounts-") as scratch:
        home = Path(scratch).resolve()
        with docker_wallet(home, args.historical_image) as historical:
            key = home / "historical-account.key"
            password = secrets.token_hex(20)
            classic = local(historical, "import-sr25519", key,
                            data=dict(uri="0x" + secrets.token_hex(32), password=password))
            results = [exercise(home, v, image, args.wallet.resolve(), historical, key, classic, password)
                       for v, image in ((31, args.historical_image), (32, args.image))]
    args.output.write_text(json.dumps(dict(scope="Disposable five-node Docker localnets, one host.", cases=results),
                                      indent=2) + "\n")
