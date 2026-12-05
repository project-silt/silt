"""Install the reward destination candidate on a disposable running founding chain."""
import argparse
import hashlib
import json
from pathlib import Path
import tempfile

import sdk_live_upgrade as release
from sdk_docker import REWARD, common_hash, require, wait
from sdk_equal_votes import credit
from sdk_funded_localnet import launch_funded_localnet
from sdk_wallet import local


def exercise(home, source, target, wallet):
    target = release.docker("image", "inspect", "--format", "{{.Id}}", target)
    run = ("run", "--rm", "--pull=never", "--network", "none", target)
    wasm = release.docker(*run, "cat", release.RELEASE, binary=True)
    digest = hashlib.sha256(wasm).hexdigest()
    code_hash = "0x" + hashlib.blake2b(wasm, digest_size=32).hexdigest()
    wire = release.docker(*run, "silt-sdk-node", "encode-upgrade", "--runtime-wasm", release.RELEASE)
    encoded = bytes.fromhex(wire[2:])
    require(len(wasm) <= 3 * 1024 * 1024 and encoded.endswith(wasm), "unexpected upgrade bytes")
    tx_hash = "0x" + hashlib.blake2b(encoded, digest_size=32).hexdigest()
    schedule = dict(code_hash=code_hash, spec_version=34, earliest_height=48)
    with launch_funded_localnet(home, source, wallet, expected_version=33, scheduled_upgrade=schedule) as ctx:
        chain, holder, meta = ctx
        nodes = [*meta["validators"], meta["observer"]]
        owner = holder["account"]
        acc = list(bytes.fromhex(owner))
        key = home / "wallets/accounts/operator/wallet.key"
        get = lambda block: chain.query({"Account": {"account": acc}}, block)
        payee = lambda block: chain.query({"StakePayee": {"account": acc}}, block)
        source_sha = release.code_sha(chain.endpoint, chain.genesis)
        require(source_sha == "80f62e066ccf3bf2b46de079f4d5c158e2a2d975fa6bfb80dc2339087e674dbc",
                "expected the signed founding runtime")
        nominee = list(bytes.fromhex(nodes[0].account))
        principal = 150_000_000
        initial = chain.send(key, {"Nominate": {"amount": principal, "targets": [nominee]}})
        require(initial["receipt"]["error"] is None, "pre-upgrade nomination failed")
        wait("disposable upgrade window and existing nominator reward", lambda:
             chain.head()[0] >= 48 and credit(chain, owner, chain.head()[1]) > 0)
        require(chain.call("author_submitExtrinsic", wire) == tx_hash, "upgrade hash mismatch")
        applied = wait("approved code installed", lambda: release.status(chain.endpoint, chain.head()[1])["applied"])
        h = applied["height"]
        at = chain.call("chain_getBlockHash", h)
        parent = chain.call("chain_getHeader", at)["parentHash"]
        version = lambda block: chain.call("state_getRuntimeVersion", block)["specVersion"]
        require(version(parent) == 33 and version(at) == 34 and release.code_sha(chain.endpoint, at) == digest,
                "stored code or upgrade height mismatch")
        before, after = get(parent), get(at)
        expected = [principal, [nominee]]
        require(before["stake"]["nomination"] == expected == after["stake"]["nomination"]
                and before["nonce"] == after["nonce"] and after["free"]-before["free"] == credit(chain, owner, at)
                and payee(at) == "Free", "existing funded position changed during upgrade")

        def set_payee(destination):
            height, block = chain.head()
            action = {"Paid": {"fee": "Native", "call": {"Stake": {"SetPayee": {"destination": destination}}}}}
            signed = local(wallet, "sign", key, data={"genesis": chain.genesis, "nonce": get(block)["nonce"], "action": action})
            chain.submit(signed)
            receipt = chain.wait(signed, height, parent=block)
            require(receipt["receipt"]["error"] is None and payee(receipt["block"]) == destination, "setting not applied")
            return receipt["height"]

        def payout(destination, earliest):
            height, block = chain.head()
            amount = credit(chain, owner, block)
            if height <= earliest or amount == 0:
                return None
            old, new = get(chain.call("chain_getHeader", block)["parentHash"]), get(block)
            added_free = new["free"] - old["free"]
            added_stake = new["stake"]["nomination"][0] - old["stake"]["nomination"][0]
            require((added_free, added_stake) == ((amount, 0) if destination == "Free" else (0, amount)),
                    "payout did not reach its selected destination")
            require(new["stake"]["nomination"][1] == [nominee], "nomination targets changed")
            return dict(height=height, earnedGrains=amount, freeIncrease=added_free, stakeIncrease=added_stake)

        staked_at = set_payee("Staked")
        staked = wait("on-chain compounding", lambda: payout("Staked", staked_at))
        free_at = set_payee("Free")
        liquid = wait("back to free payouts", lambda: payout("Free", free_at))
        tip = liquid["height"]
        final = wait("all five founding hosts agree on post-upgrade block", lambda: common_hash(nodes, tip))
        for i in range(h - 1, tip + 1):
            block = chain.call("chain_getBlockHash", i)
            supply = chain.query("Supply", block)
            require(supply["pow"] == 32 * REWARD and supply["pos"] == (i - 32) * REWARD, "scheduled issuance mismatch")
        return dict(scope="Four founding-host validators and one observer. A disposable genesis preauthorized only the candidate hash; production steward signatures and notice are separate.",
                    sourceRuntimeSha256=source_sha, targetRuntimeSha256=digest, targetBlake2=code_hash, bytes=len(wasm),
                    genesis=chain.genesis, upgradeHeight=h, upgradeExtrinsic=tx_hash, existingNominationGrains=principal,
                    defaultAfterUpgrade=payee(at), stakedSettingHeight=staked_at, compounded=staked, freeSettingHeight=free_at,
                    freeCredit=liquid, allFiveAgreedAt=tip, finalBlock=final, issuanceCheckedFrom=h-1, issuanceCheckedThrough=tip)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-image", required=True)
    parser.add_argument("--candidate-image", required=True)
    parser.add_argument("--wallet", type=Path, required=True, help="local silt-wallet with reward destination wire support")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-reward-destination-") as tmp:
        receipt = exercise(Path(tmp) / "chain", args.source_image, args.candidate_image, args.wallet.resolve())
    args.output.write_text(json.dumps(receipt, indent=2) + "\n")
