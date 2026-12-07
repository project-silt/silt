"""Upgrade stock v30 to ordinary v31, preserving a funded account and an active nominator."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import tempfile

import sdk_live_upgrade as release
from sdk_docker import REWARD, common_hash, docker, parallel, require, wait
from sdk_equal_votes_upgrade import verify_votes
from sdk_funded_localnet import launch_funded_localnet
from sdk_wallet import MAX_BLOCK_ITEM_BYTES, extrinsic_bytes
from silt_cli_status import consensus, certified_phases


def exercise(home, source, target, wallet):
    source, target = [release.docker("image", "inspect", "--format", "{{.Id}}", image) for image in (source, target)]
    run = ("run", "--rm", "--pull=never", "--network", "none")
    wasm = release.docker(*run, target, "cat", release.RELEASE, binary=True)
    code_hash = "0x" + hashlib.blake2b(wasm, digest_size=32).hexdigest()
    code_sha = hashlib.sha256(wasm).hexdigest()
    old_sha = "fe4388ba35f7158147a44e4eb4e26759e424460946e6325bb5506a6c11886e9b"
    wire = release.docker(*run, target, "silt-sdk-node", "encode-upgrade", "--runtime-wasm", release.RELEASE)
    upgrade_id = "0x" + hashlib.blake2b(extrinsic_bytes(wire, limit=MAX_BLOCK_ITEM_BYTES), digest_size=32).hexdigest()
    schedule = dict(code_hash=code_hash, spec_version=31, earliest_height=48)
    keydir = home / "spending"
    keydir.mkdir(mode=0o700)
    mount = f"type=bind,source={keydir},target=/keys"
    user = f"{os.getuid()}:{os.getgid()}"
    holder = json.loads(docker(*run, "--user", user, "--mount", mount, source, "silt-wallet", "keygen", "/keys/holder"))

    def sign(image, payload):
        return json.loads(docker(*run, "-i", "--user", user, "--mount", mount + ",readonly", image,
                                 "silt-wallet", "sign", "/keys/holder", input_text=json.dumps(payload)))

    def account(key):
        return list(bytes.fromhex(key))

    with launch_funded_localnet(home / "nodes", target, wallet, expected_version=30, genesis_image=source,
                                scheduled_upgrade=schedule) as (chain, nominator, meta):
        genesis = chain.genesis
        peers = [*meta["validators"], meta["observer"]]
        vali = peers[0].account
        quiet = holder["account"]
        dest = "a4" * 32
        key = home / "nodes/wallets/accounts/operator/wallet.key"

        def funds(who, block):
            return chain.query({"Account": {"account": account(who)}}, block)

        amount = 400_000_000
        require(release.code_sha(chain.endpoint, genesis) == old_sha and old_sha != code_sha, "incorrect v30 Wasm")
        chain.send(key, {"Transfer": {"to": account(quiet), "amount": 100_000_000}})
        bond = chain.send(key, {"Nominate": {"amount": amount, "targets": [account(vali)]}})

        def vested():
            h, block = chain.head()
            return (h, block) if funds(nominator["account"], block)["stake"]["active_exposure"] == amount else None

        early, anchor = wait("v30 elected exposure includes the nomination", vested, 220)
        committee = consensus(chain, anchor)["committee"]
        positions = {p.account: funds(p.account, anchor)["stake"]["bonded"] for p in meta["validators"]}
        quiet_before = funds(quiet, anchor)
        require(all(v > 0 for v in positions.values()) and quiet_before["free"] == 100_000_000, "missing initial positions")
        payload = dict(genesis=genesis, nonce=quiet_before["nonce"],
                       action={"Transfer": {"to": account(dest), "amount": 25_000_000}})
        legacy = sign(source, payload)
        require(chain.call("state_getRuntimeVersion", anchor)["specVersion"] == 30, "transaction signed too late")
        print(f"v30 elected the nominator at {early}. The stock v30 signer prepared an ordinary payment.", flush=True)

        require(chain.call("author_submitExtrinsic", wire) == upgrade_id, "different upgrade entered the pool")
        applied = wait("v31 upgrade finalized", lambda: release.status(chain.endpoint, chain.head()[1])["applied"], 240)
        h = applied["height"]
        require(applied == dict(height=h, oldVersion=30, newVersion=31, codeHash=code_hash), "incorrect upgrade receipt")
        require(sign(target, payload)["extrinsic"] == legacy["extrinsic"], "existing signed action encodes differently")
        start, parent = chain.head()
        chain.submit(legacy)
        paid = chain.wait(legacy, start, parent=parent)
        require(paid["receipt"] and paid["receipt"]["error"] is None, "v30-signed transaction failed on v31")
        end = paid["height"] + 2
        wait("five peers finalizing under v31", lambda: min(parallel(peers, lambda p: p.final())) >= end, 240)
        cold = meta["startArchiveObserver"]()
        wait("sixth peer replayed v30 and v31", lambda: cold.final() >= end, 300)
        final = common_hash([*peers, cold], end)
        require(final, "nodes disagree on the final checkpoint")
        samples = []
        seen = dict(upgrade=0, payment=0)
        prev = chain.call("chain_getBlockHash", early - 1)
        for height in range(early, end + 1):
            block = cold.rpc("chain_getBlockHash", height)
            obj = cold.rpc("chain_getBlock", block)
            body = obj["block"]
            header = body["header"]
            require(header["parentHash"] == prev and chain.call("chain_getBlockHash", height) == block,
                    "cold replay disagrees with finalized ancestry")
            txs = body["extrinsics"]
            seen["upgrade"] += txs.count(wire)
            seen["payment"] += txs.count(legacy["extrinsic"])
            require((wire in txs) == (height == h) and (legacy["extrinsic"] in txs) == (height == paid["height"]),
                    "unexpected payment or upgrade height")
            version = cold.rpc("state_getRuntimeVersion", block)["specVersion"]
            require(version == (31 if height >= h else 30) and
                    cold.rpc("state_call", "SiltFinalityApi_equal_votes", "0x", block) == "0x01", "wrong runtime or quorum rule")
            state = consensus(chain, prev)
            require(consensus(chain, block)["committee"] == committee and
                    header["stateRoot"] == chain.call("chain_getHeader", block)["stateRoot"], "stake or state root diverged")
            cert, = [proof for eng, proof in obj["justifications"] if extrinsic_bytes(eng) == b"SILT"]
            phases = {who: certified_phases(cert, genesis, prev, height, block, who) for who in state["committee"]}
            for phase in ("prepare", "commit"):
                voters = [who for who, yes in phases.items() if phase in yes]
                verify_votes(voters, state["committee"], True, state["minSigners"], state["minSigningStakeGrains"])
            supply = chain.query("Supply", block)
            terminal = meta["launch"]["finalMiningHeight"]
            require(supply["pow"] == terminal * REWARD and supply["pos"] == (height-terminal)*REWARD, "incorrect issuance")
            nom = funds(nominator["account"], block)["stake"]
            holder_now = funds(quiet, block)
            settled = height >= paid["height"]
            credited = 25_000_000 if settled else 0
            fee = supply["fee"] if settled else 0
            require(nom["nomination"][0] == amount and nom["active_exposure"] == amount and
                    [funds(who, block)["stake"]["bonded"] for who in positions] == list(positions.values()),
                    "pre-upgrade principal changed")
            require(holder_now["free"] == 100_000_000 - credited - fee and
                    holder_now["nonce"] == quiet_before["nonce"] + int(settled) and
                    funds(dest, block)["free"] == credited, "existing free balance, payment, nonce or fee diverged")
            samples.append(dict(height=height, block=block, stateRoot=header["stateRoot"], specVersion=version,
                                ownerFree=holder_now["free"], recipientFree=credited,
                                nonce=holder_now["nonce"], posIssued=supply["pos"]))
            prev = block
        require(seen == dict(upgrade=1, payment=1), "unexpected inclusion counts")
        require(release.code_sha(chain.endpoint, final) == code_sha, "final Wasm digest does not match")
        return dict(scope="Ordinary release upgrade on one Docker host. Four validators, two observers, pinned first election.",
                    sourceImage=source, targetImage=target, genesis=genesis, sourceWasmSha256=old_sha, targetWasmSha256=code_sha,
                    applied=applied, preSignedWhileSpec=30, oldAndNewSignerProducedIdenticalBytes=True,
                    existingAccount=quiet, existingNominationGrains=amount, nominationHeight=bond["height"], selfBonds=positions,
                    paidAt=paid["height"], paymentExtrinsic=legacy["extrinsic_hash"], checkedInclusions=seen,
                    agreeingNodes=6, finalBlock=final, archiveCheckpoints=samples)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-image", default="silt-sdk:equal-votes-v30")
    parser.add_argument("--target-image", default="silt-sdk:key-migration-v31")
    parser.add_argument("--wallet", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-stock-v31-") as tmp:
        result = exercise(Path(tmp), args.source_image, args.target_image, args.wallet.resolve())
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print(f"Normal v31 upgrade passed at {result['applied']['height']}, six nodes agree.")
