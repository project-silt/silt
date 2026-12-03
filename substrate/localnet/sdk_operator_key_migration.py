"""Migrate a funded sr25519 subnet owner, linked validator and staker to ML-DSA on fresh v31."""
import argparse
from contextlib import contextmanager, nullcontext
from decimal import Decimal
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile

from sdk_funded_localnet import launch_funded_localnet
from sdk_graded_work import ROOT, wait_for
from sdk_docker import docker
from sdk_wallet import local, require
from silt_subtensor import subnet_graph
from silt_nominations import elected_exposures

ASSET = list(b"MOVE")
UNIT = 10**9


@contextmanager
def docker_wallet(home, image):
    # The signer runs with no network. Its only host mount is this new test directory.
    name = "silt-rehearsal-wallet-" + secrets.token_hex(6)
    docker("run", "--pull=never", "-d", "--rm", "--network", "none", "--name", name,
           "--mount", f"type=bind,src={home},dst={home}", image, "sleep", "infinity")
    try:
        path = home / "silt-wallet"
        path.write_text(f'#!/bin/sh\nexec docker exec -i {name} silt-wallet "$@"\n')
        path.chmod(0o700)
        yield path
    finally:
        docker("stop", "--time", "1", name)


def exercise(chain, funder, meta, home, password):
    proofs = {}
    wallets = home / "wallets"
    private = {}
    public = {}
    for name, legacy in (("old", True), ("oldhot", True), ("new", False), ("newhot", False), ("third", False)):
        folder = wallets / "accounts" / name
        folder.mkdir(mode=0o700)
        path = folder / "wallet.key"
        if legacy:
            identity = local(chain.wallet, "import-sr25519", path,
                             data=dict(uri="0x" + secrets.token_hex(32), password=password))
        else:
            identity = local(chain.wallet, "keygen-encrypted", path, data=dict(password=password))
        identity.setdefault("scheme", "ML-DSA-65")
        (folder / "account.json").write_text(json.dumps(dict(identity, name=name)))
        private[name], public[name] = path, identity
    require(len({v["account"] for v in public.values()}) == len(public), "test identities must differ")

    def address(who):
        return public[who]["address"]

    def account(who):
        return list(bytes.fromhex(public[who]["account"]))

    @contextmanager
    def password_fd():
        read, write = os.pipe()
        os.write(write, password.encode() + b"\n")
        os.close(write)
        try:
            yield read
        finally:
            os.close(read)

    def cli(who, *args, reject=None):
        cmd = [sys.executable, str(ROOT / "substrate/clients/siltcli"), "--json", "--account", who,
               "--rpc", chain.endpoint, "--genesis", chain.genesis, "--wallet-bin", chain.wallet,
               "--home", str(wallets), *map(str, args)]
        with password_fd() as fd:
            result = subprocess.run(cmd, capture_output=True, text=True, pass_fds=(fd,),
                                    env={**os.environ, "SILT_WALLET_PASSWORD_FD": str(fd)}, timeout=180)
        if reject is not None:
            require(result.returncode and reject in result.stderr, "expected rejection: " + result.stderr)
            return
        require(result.returncode == 0, result.stderr)
        return json.loads(result.stdout)

    def remember(label, result):
        block = result["block"]
        require(result.get("finalized") and result["receipt"]["error"] is None
                and chain.call("chain_getBlockHash", result["height"]) == block, label + " must finalize")
        print(f"{label} finalized at {result['height']}", flush=True)
        proofs[label] = dict(block=block, height=result["height"], tx=result["tx_id"])
        return result

    def query(name, block=None, **fields):
        return chain.query({name: dict(asset=ASSET, **fields)}, block)

    def free(who, block=None):
        return chain.query({"Account": {"account": account(who)}}, block)["free"]

    def alpha(who, block=None):
        return query("Holding", block, account=account(who))["balance"]

    def paid(who, family, variant, **fields):
        action = {"Paid": dict(fee="Native", call={family: {variant: fields}})}
        # Give the normal wallet path one short-lived descriptor per signature.
        with password_fd() as fd:
            old = os.environ.get("SILT_WALLET_PASSWORD_FD")
            try:
                os.environ["SILT_WALLET_PASSWORD_FD"] = str(fd)
                return chain.send(private[who], action)
            finally:
                if old is None:
                    os.environ.pop("SILT_WALLET_PASSWORD_FD", None)
                else:
                    os.environ["SILT_WALLET_PASSWORD_FD"] = old

    for name in public:
        amount = 1_580_000_000 if name == "old" else 55_000_000
        chain.send(wallets / "accounts/operator/wallet.key", {"Transfer": dict(to=account(name), amount=amount)})
    remember("register", cli("old", "subnet", "create", "MOVE", "--mode", "Yuma", "--tempo", "12",
                             "--permits", "1", "--max-burn", "1", "--lot-grains", "1000"))
    remember("legacyColdLinksWorkKey", cli("old", "subnet", "prepare-hotkey", "MOVE", address("oldhot")))
    remember("legacyWorkerEnrolls", cli("oldhot", "subnet", "claim-uid", "MOVE", "--coldkey", address("old")))
    cli("old", "nominate", "0.05", meta["validators"][0].address)

    def row():
        height, block = chain.head()
        rows = subnet_graph(chain, 1, height, block)["neurons"]
        return rows[0] if rows else None

    original = wait_for(row, lambda r: r and r["own_pool_grains"] and r["validator_permit"], "funded subnet UID")
    require(original["hotkey_type"] == original["coldkey_type"] == "Bittensor sr25519",
            "legacy custody and work keys must both be labeled classical")
    stable = original["staking_address"]
    stable_id = chain.account(stable)

    def position(who, block=None):
        return query("SubnetPosition", block, holder=account(who), validator=stable_id)

    remember("fundOtherStaker", cli("old", "subnet", "transfer-alpha", "MOVE", "0.05", "--to", address("third")))
    remember("otherStakerDelegates", cli("third", "subnet", "stake", "MOVE", stable, "0.05"))
    remember("legacyDelegates", cli("old", "subnet", "stake", "MOVE", stable, "0.05"))
    remember("legacyPlacesAsk", paid("old", "Market", "Place", asset=ASSET, side="Sell", quantity=10_000, price=100))
    book = query("Book")
    ask = book["asks"][0]
    require(ask["owner"] == account("old"), "escrow belongs to old custody")
    before_staker = position("third")
    remember("offerThenRevoke", cli("old", "subnet", "offer-custody", "MOVE", "--to", address("new")))
    remember("revoke", cli("old", "subnet", "cancel-custody", "MOVE"))
    require(cli("new", "subnet", "custody-offer", "MOVE") is None, "revocation left a live offer")
    remember("offerOwner", cli("old", "subnet", "offer-custody", "MOVE", "--to", address("new")))
    offer = cli("new", "subnet", "custody-offer", "MOVE")
    require(offer["from"] == account("old") and offer["to"] == account("new"), "mismatched role handover")
    cli("third", "subnet", "accept-custody", "MOVE", "--from", address("old"), reject="no matching handover")
    remember("acceptOwner", cli("new", "subnet", "accept-custody", "MOVE", "--from", address("old")))
    require(query("Subnet")["subnet"]["owner"] == account("new") and query("Netuid") == 1, "wrong new owner")
    remember("offerValidator", cli("old", "subnet", "offer-custody", "MOVE", "--operator", stable, "--to", address("new")))
    remember("acceptValidator", cli("new", "subnet", "accept-custody", "MOVE", "--operator", stable, "--from", address("old")))
    require(row() is None, "old hotkey must be removed from discovery")
    cli("oldhot", "subnet", "serve-axon", "MOVE", "--ip", "192.0.2.5", "--port", "8091", reject="axon hotkey is not registered")
    remember("authorizeNewWorkKey", cli("new", "subnet", "prepare-hotkey", "MOVE", address("newhot"), "--operator", stable))
    remember("activateNewWorkKey", cli("newhot", "subnet", "claim-uid", "MOVE", "--coldkey", address("new")))
    current = row()
    require(current and current["staking_address"] == stable and current["uid"] == original["uid"]
            and current["custody_address"] == address("new") and current["hotkey"] == address("newhot"),
            "UID or active authority changed unexpectedly")
    require(current["hotkey_type"] == current["coldkey_type"] == "Silt account",
            "retired Bittensor addresses must disappear from the active directory")
    after_staker = position("third")
    require(int(after_staker["shares"]) > 0 and after_staker["shares"] == before_staker["shares"] and after_staker["stake"] >= before_staker["stake"],
            "third-party stake must retain its shares")
    remember("newWorkKeyGrades", cli("newhot", "subnet", "weights", "MOVE", f'{current["uid"]}=1'))
    remember("oldCancelsAsk", paid("old", "Market", "Cancel", asset=ASSET, id=ask["id"]))
    require(query("Book")["asks"] == [] and query("Book")["bids"] == [], "expected empty book")
    remember("oldRedeemsAlpha", cli("old", "subnet", "withdraw", "MOVE", stable, "all"))
    returned = wait_for(lambda: position("old"), lambda p: int(p["shares"]) == 0, "redeemed legacy stake")
    amount = alpha("old")
    require(amount > 0, "expected accrued and redeemed alpha to transfer")
    sent = remember("moveAllFreeAlpha", cli("old", "subnet", "transfer-alpha", "MOVE",
                                            format(Decimal(amount)/UNIT, "f"), "--to", address("new")))
    require(alpha("old", sent["block"]) == 0 and alpha("new", sent["block"]) >= amount, "alpha transfer mismatch")
    remember("newRestakes", cli("new", "subnet", "stake", "MOVE", stable, "0.05"))
    before_native = free("new")
    cli("old", "unstake", "0.05")
    def no_old_backing():
        height, block = chain.head()
        books = elected_exposures(chain, block)
        return height if books and all(public["old"]["account"] not in owners for owners in books.values()) else None

    exit_height = wait_for(no_old_backing, bool, "old nomination left the elected exposures")
    wait_for(lambda: chain.head()[0], lambda height: height >= exit_height + 2, "previous certificate rewards")
    old_free = free("old")
    fee = chain.query("Supply")["fee"]
    cli("old", "transfer", format(Decimal(old_free-fee)/UNIT, "f"), "--to", address("new"))
    new_nomination = cli("new", "nominate", "0.05", meta["validators"][0].address)
    final = new_nomination["block"]
    def native_nomination(who):
        return chain.query({"Account": {"account": account(who)}}, final)["stake"]["nomination"]
    require(free("old", final) == 0 and native_nomination("old") is None
            and native_nomination("new")[0] == 50_000_000, "final native balance or nomination differs")
    require(free("new") > before_native and position("new")["stake"] > 0, "new account lost migration proceeds")
    require(query("CustodyOffer", role="SubnetOwner") is None, "accepted offer remains live")
    return dict(genesis=chain.genesis, specVersion=31, image=meta["image"], transactions=proofs,
                operator=dict(netuid=1, uid=current["uid"], stable=stable, oldHotkeyRevoked=True),
                alphaMovedGrains=amount, legacyPositionAfterExit=returned, legacyFreeAtSweep=old_free,
                otherStakerSharesBefore=before_staker["shares"], otherStakerSharesAfter=after_staker["shares"],
                otherStakerStakeBefore=before_staker["stake"], otherStakerStakeAfter=after_staker["stake"],
                alphaExitBookEmpty=True, passwordProtectedReplacement=True, legacyFreeAfterSweep=free("old", final),
                newNominatedSiltGrains=native_nomination("new")[0], finalBlock=final)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="silt-sdk:key-migration-v31")
    parser.add_argument("--wallet", type=Path, help="native v31 silt-wallet, if installed")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    require(not args.output.exists(), "choose a fresh evidence path")
    with tempfile.TemporaryDirectory(prefix="silt-operator-migration-") as temp:
        directory = Path(temp).resolve()
        image = docker("image", "inspect", "--format", "{{.Id}}", args.image)
        with (nullcontext(args.wallet.resolve()) if args.wallet else docker_wallet(directory, image)) as wallet:
            home = directory / "chain"
            with launch_funded_localnet(home, image, wallet, expected_version=31) as (chain, owner, meta):
                result = exercise(chain, owner, meta, home, secrets.token_urlsafe(32))
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print("Verified both role handovers, signing, cross-account assets, stake and an empty-book exit.")
