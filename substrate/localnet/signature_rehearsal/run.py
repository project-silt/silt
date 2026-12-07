"""Local-only v30 signature rehearsal, using a pinned v30 checkout for its harness and genesis."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

PIN = "0a8b0f72cd43d688cbe62e23f54d7598d3ffaf54"
SOURCE_WASM = "fe4388ba35f7158147a44e4eb4e26759e424460946e6325bb5506a6c11886e9b"
REHEARSAL_WASM = "34637db34507febecef1464d18f6017e3d66029e4e29cb09ae9af29c2c7111e1"
TEST_VERSION = 30087
SESSION_KEY = "/silt/rehearsal-session.key"
SPENDING_KEY = "/silt/rehearsal-spending.key"
SCHEMES = {
    1952: (65, 3309, 18, b"silt-ml-dsa-65-account-v9\0"),
    2592: (87, 4627, 19, b"silt-local-rehearsal/ML-DSA-87/account/v1"),
}


def check(ok, msg):
    if not ok:
        raise ValueError(msg)


def der(tag, content):
    size = len(content)
    if size < 128:
        length = bytes([size])
    else:
        number = size.to_bytes((size.bit_length() + 7) // 8, "big")
        length = bytes([128 + len(number)]) + number
    return bytes([tag]) + length + content


def certificate(node, chain, height, temp):
    block = node.rpc("chain_getBlockHash", height)
    return verify_checkpoint(chain, height, block, node.rpc("chain_getBlock", block), temp)


def verify_checkpoint(chain, height, block, body, temp):
    from sdk_wallet import extrinsic_bytes
    from silt_cli_status import consensus

    parent = body["block"]["header"]["parentHash"]
    committee = consensus(chain, parent)
    proof, = [p for engine, p in body["justifications"] if extrinsic_bytes(engine) == b"SILT"]
    return verify_checkpoint_proof(chain.genesis, height, block, parent, proof, committee, temp)


def verify_checkpoint_proof(genesis, height, block, parent, proof, committee, temp):
    from silt_cli_status import Scale

    reader = Scale(proof)
    view = bytes(reader.take(8))
    proposal = bytes(reader.take(32 + 32 + 8 + 32))
    instance = bytes.fromhex(genesis[2:] + parent[2:]) + height.to_bytes(8, "little")
    check(proposal == instance + bytes.fromhex(block[2:]), "certificate does not identify this block")
    (temp / "message").write_bytes(instance + view + proposal)
    result = {}
    for phase in ("prepare", "commit"):
        votes = {}
        for _ in range(reader.length(64)):
            public = bytes(reader.take(reader.length(2592)))
            sig = bytes(reader.take(reader.length(4627)))
            suite, size, oid, domain = SCHEMES[len(public)]
            check(len(sig) == size, "signature size disagrees with its suite")
            signer = hashlib.sha384(domain + public).digest()[:32].hex()
            check(signer in committee["committee"] and signer not in votes, "unexpected or duplicate signer")
            # SubjectPublicKeyInfo for id-ml-dsa-65 or id-ml-dsa-87 (RFC 9881).
            algo = der(0x30, der(6, bytes.fromhex("6086480165030403") + bytes([oid])))
            key = der(0x30, algo + der(3, b"\0" + public))
            (temp / "key.der").write_bytes(key)
            (temp / "signature").write_bytes(sig)
            subprocess.run(["openssl", "pkeyutl", "-verify", "-rawin", "-pubin",
                            "-inkey", "key.der", "-keyform", "DER", "-in", "message", "-sigfile", "signature",
                            "-pkeyopt", "context-string:silt-checkpoint-v2/" + phase], cwd=temp,
                           stdout=subprocess.DEVNULL, check=True)
            votes[signer] = suite
        check(len(votes) >= committee["minSigners"] and 3 * len(votes) > 2 * len(committee["committee"])
              and sum(committee["committee"][s] for s in votes) >= committee["minSigningStakeGrains"],
              "insufficient distinct elected signatures or backing")
        result[phase] = votes
    reader.finish()
    return dict(height=height, block=block, signedParent=parent, **result)


def exercise(args, home):
    from sdk_docker import REWARD, SEED, common_hash, parallel, wait
    from sdk_funded_localnet import launch_funded_localnet
    from sdk_wallet import extrinsic_bytes, MAX_BLOCK_ITEM_BYTES
    from silt_cli_status import consensus
    import sdk_live_upgrade as release

    target = release.docker("image", "inspect", "--format", "{{.Id}}", args.target_image)
    test_node = ("run", "--rm", "--pull=never", "--network", "none", target)
    wasm = release.docker(*test_node, "cat", release.RELEASE, binary=True)
    digest = hashlib.sha256(wasm).hexdigest()
    check(digest == REHEARSAL_WASM, "unrecognized experimental Wasm")
    runtime_hash = "0x" + hashlib.blake2b(wasm, digest_size=32).hexdigest()
    upgrade = release.docker(*test_node, "silt-sdk-node", "encode-upgrade", "--runtime-wasm", release.RELEASE)
    schedule = dict(code_hash=runtime_hash, spec_version=TEST_VERSION, earliest_height=48)
    with launch_funded_localnet(home / "chain", target, args.wallet, expected_version=30,
                                genesis_image=args.source_image, scheduled_upgrade=schedule) as (chain, _, meta):
        valis, ob = meta["validators"], meta["observer"]
        nodes = [*valis, ob]
        check(release.code_sha(chain.endpoint, chain.genesis) == SOURCE_WASM, "unrecognized launch Wasm")

        def funds(key, block):
            return chain.query({"Account": {"account": list(bytes.fromhex(key))}}, block)

        def sign(peer, path, key, action):
            nonce = funds(key, chain.head()[1])["nonce"]
            return json.loads(peer.inside("silt-wallet", "sign", path, stdin=json.dumps(
                dict(genesis=chain.genesis, nonce=nonce, action=action))))

        def submit(wire, peer=None):
            h, parent = chain.head()
            if peer is None:
                chain.submit(wire)
            else:
                accepted = peer.rpc("author_submitExtrinsic", wire["extrinsic"])
                check(accepted == wire["extrinsic_hash"], "peer accepted different signed bytes")
            receipt = chain.wait(wire, h, parent=parent)
            check(receipt["receipt"] and receipt["receipt"]["error"] is None, "transaction failed")
            return {"block": receipt["block"], "height": receipt["height"], "txId": receipt["tx_id"]}

        def transfer(to, amount):
            return {"Transfer": {"to": list(bytes.fromhex(to)), "amount": amount}}

        account = json.loads(valis[0].inside("silt-wallet", "rehearsal-keygen87", SPENDING_KEY))["account"]
        recipient = "71" * 32
        params = {n.account: json.loads(n.inside("silt-wallet", "rehearsal-keygen87", SESSION_KEY))["account"]
                  for n in valis}
        launch_wire = sign(valis[0], SEED, valis[0].account, transfer(account, 50_000_000))
        before_wire_id = launch_wire["extrinsic_hash"]
        before = submit(launch_wire)
        check(funds(account, before["block"])["free"] == 50_000_000, "new spend must be funded before test")
        payment = sign(valis[0], SPENDING_KEY, account, transfer(recipient, 10_000_000))
        try:
            chain.submit(payment)
        except (RuntimeError, ValueError) as exc:
            check("invalid transaction" in str(exc).lower(), "unexpected pre-upgrade response: " + str(exc))
        else:
            raise ValueError("v30 accepted a rehearsal-only signature")
        print("Original v30 transfer finalized. Its funded recipient's ML-DSA-87 spend was rejected.", flush=True)
        wait("scheduled upgrade window", lambda: chain.head()[0] >= 48)
        submitted = chain.call("author_submitExtrinsic", upgrade)
        record = wait("authorized test Wasm", lambda: release.status(chain.endpoint, chain.head()[1])["applied"])
        installed = record["height"]
        check(record["newVersion"] == TEST_VERSION and record["codeHash"] == runtime_hash, "wrong code enacted")
        # The observer temporarily caches rejected hashes. A different live peer
        # can accept the identical transaction as soon as the new Wasm is active.
        wait("peer running the upgraded runtime",
             lambda: valis[0].rpc("state_getRuntimeVersion")["specVersion"] == TEST_VERSION)
        after = submit(payment, valis[0])
        check(funds(recipient, after["block"])["free"] == 10_000_000, "recipient balance mismatch")

        def rotate(n):
            nonce = funds(n.account, chain.head()[1])["nonce"]
            pop = json.loads(n.inside("silt-wallet", "rehearsal-rotation", SESSION_KEY,
                                      stdin=json.dumps(dict(genesis=chain.genesis, stash=n.account, nonce=nonce))))
            check(bytes(pop["key"]).hex() == params[n.account], "rotation refers to unexpected key")
            action = {"Paid": {"fee": "Native", "call": {"Stake": {"Rotate": pop}}}}
            return submit(n.sign(action, nonce))

        rotations = parallel(valis, rotate)
        expected = set(params.values())
        def elected():
            height, block = chain.head()
            return (height, block) if set(consensus(chain, block)["committee"]) == expected else None
        rotated, anchor = wait("next session elected the four new keys", elected, 240)
        print(f"All rotation proofs finalized. New session keys elected at block {rotated}.", flush=True)

        def restart(n):
            previous = n.command
            def updated(mining_until=None):
                command = previous(mining_until)
                command[command.index("--validator-key") + 1] = SESSION_KEY
                return command
            n.command = updated
            n.restart()
        parallel(valis, restart)
        end = rotated + 6
        wait("all nodes finalized with the four new signer keys", lambda: min(parallel(nodes, lambda n: n.final())) >= end, 300)
        last = common_hash(nodes, end)
        check(last, "peers disagree")
        print(f"ML-DSA-87 finality reached block {end}. Starting a fresh archive observer.", flush=True)
        cold = meta["startArchiveObserver"]()
        wait("empty DB replayed the change", lambda: cold.final() >= end, 300)
        openssl_files = home / "openssl"
        openssl_files.mkdir()
        samples = sorted({before["height"], installed, after["height"], rotated, rotated + 1, end})
        certs = []
        for height in samples:
            c = certificate(cold, chain, height, openssl_files)
            schemes = set(c["prepare"].values()) | set(c["commit"].values())
            check(schemes == ({87} if height > rotated else {65}), "wrong scheme for the electorate")
            block = c["block"]
            check(block == chain.call("chain_getBlockHash", height)
                  and cold.rpc("chain_getHeader", block)["stateRoot"] == chain.call("chain_getHeader", block)["stateRoot"],
                  "cold archive disagrees with original network")
            certs.append(c)
        # Pin every parent, both supply counters, and the number of transfer / upgrade inclusions.
        seen = dict(launchTransfer=0, successorTransfer=0, upgrade=0)
        prev = chain.call("chain_getBlockHash", before["height"] - 1)
        pow_end = meta["launch"]["finalMiningHeight"]
        for h in range(before["height"], end + 1):
            block = cold.rpc("chain_getBlockHash", h)
            body = cold.rpc("chain_getBlock", block)["block"]
            check(body["header"]["parentHash"] == prev, "replay ancestry mismatch")
            ids = ["0x" + hashlib.blake2b(extrinsic_bytes(ext, limit=MAX_BLOCK_ITEM_BYTES), digest_size=32).hexdigest()
                   for ext in body["extrinsics"]]
            for label, tx in (("launchTransfer", before), ("successorTransfer", after)):
                if h == tx["height"]:
                    check(tx["block"] == block, "signed payment was reorganized")
            seen["launchTransfer"] += ids.count(before_wire_id)
            seen["successorTransfer"] += ids.count(payment["extrinsic_hash"])
            seen["upgrade"] += ids.count(submitted)
            supply = chain.query("Supply", block)
            check(supply["pos"] == REWARD*(h-pow_end) and supply["pow"] == REWARD*pow_end, "subsidy mismatch")
            prev = block
        check(all(v == 1 for v in seen.values()), "duplicate or missing transaction")
        return dict(scope="Disposable local Docker experiment on the pinned v30 baseline. The alternative suite is confined to the patched test image.",
                    oldSuite="FIPS 204 ML-DSA-65", successorSuite="FIPS 204 ML-DSA-87", sourceImage=meta["genesisImage"],
                    targetImage=target, sourceWasmSha256=SOURCE_WASM, testWasmSha256=digest, genesis=chain.genesis,
                    cutover=record, rotationReceipts=rotations, validatorKeyRotation=params,
                    sessionBoundary=rotated, launchPayment=before, identicalSuccessorPaymentRejectedBeforeUpgrade=True,
                    successorPayment=after, expectedRecipientGrains=10_000_000, checkedInclusions=seen,
                    firstCheckedSubsidy=before["height"], lastCheckedSubsidy=end, agreeingNodes=6, finalizedHash=last,
                    independentVerifier=subprocess.check_output(["openssl", "version"],text=True).strip(),
                    coldArchiveCertificates=certs)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, required=True, help="checkout of the frozen v30 baseline")
    parser.add_argument("--source-image", default="silt-sdk:equal-votes-v30")
    parser.add_argument("--target-image", default="silt-sdk:isolated-signature-rehearsal")
    parser.add_argument("--wallet", type=Path, required=True, help="native v30 silt-wallet")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    root = args.baseline.resolve()
    check(subprocess.check_output(["git","-C",root,"rev-parse","HEAD"],text=True).strip() == PIN, "wrong baseline")
    sys.path[:0] = [str(root/"substrate/localnet"), str(root/"substrate/clients")]
    args.wallet = args.wallet.resolve()
    with tempfile.TemporaryDirectory() as tmp:
        report = exercise(args, Path(tmp))
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    print(f"Passed through block {report['lastCheckedSubsidy']}; all six nodes agreed.", flush=True)
