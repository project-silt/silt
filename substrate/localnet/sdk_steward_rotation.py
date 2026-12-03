"""Rotate release stewards and enact their first upgrade on a disposable Docker Silt network."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import tempfile
import time
from types import SimpleNamespace

import sdk_live_upgrade as live
from sdk_market_soak import public
from sdk_market_soak_node import launch, stop
from release_stewards import snapshot
from sdk_wallet import Chain, local, normalize_hash, require
from silt_cli_status import Scale

# FRAME Twox128("SiltTransactions") ++ Twox128(storage name).
PALLET = "0xb2e33f60c174ac12e7b4c0ddbb3d5f58"
STEWARDS = PALLET + "df6093e99e94ed19ba6450c359f2a461"
PENDING = PALLET + "fd2e31b2fc91ca7b9c1379f0c932b504"
CONSENTS = PALLET + "1aadb7b73b65f5dde2ed55d6f7d8cc5e"
NOTICE = 6
SUBSIDY = 250_000_000


def roster(chain, block):
    data = Scale(chain.call("state_getStorage", STEWARDS, block))
    members = [data.take(32).hex() for _ in range(3)]
    result = dict(members=members, notice=data.number(4), generation=data.number(8), nonce=data.number(8))
    data.finish()
    require(members == sorted(set(members)) and result["notice"] == NOTICE, "unexpected steward state")
    return result


def roster_bytes(members):
    return [list(bytes.fromhex(key)) for key in sorted(members)]


def request(chain, change):
    _, block = chain.head()
    state = roster(chain, block)
    version = chain.call("state_getRuntimeVersion", block)["specVersion"]
    return dict(genesis=chain.genesis, intent=dict(spec_version=version, generation=state["generation"],
                                                  nonce=state["nonce"], change=change))


def signed(wallet, req, keys):
    votes = [local(wallet, "steward-sign", key, data=req)["proof"] for key in keys]
    return local(wallet, "steward-assemble", data={**req, "proofs": votes})


def validity(chain, wire, block):
    # SCALE tagged-queue query: TransactionSource::External, extrinsic, reference hash.
    return chain.call("state_call", "TaggedTransactionQueue_validate_transaction",
                      "0x02" + wire.removeprefix("0x") + block.removeprefix("0x"), block)


def rejected(chain, signed_tx, checks, name, *, retryable=False):
    height, block = chain.head()
    result = validity(chain, signed_tx["extrinsic"], block)
    require(result.startswith("0x01"), f"{name} unexpectedly admissible at {height}")
    if retryable:
        require(result == "0x010100", f"{name} must be temporarily ineligible and retryable")
    try:
        chain.call("author_submitExtrinsic", signed_tx["extrinsic"])
    except ValueError as error:
        # A networking/formatting/unknown-method failure would not prove rejection by the pool.
        message = str(error).lower()
        require(any(term in message for term in ("invalid transaction", "unknown transaction",
                                                  "unable to lookup", "temporarily banned",
                                                  "transaction validity", "transaction is not valid")),
                f"{name} did not get a transaction admission rejection: {error}")
    else:
        raise ValueError(f"{name} unexpectedly admitted by the transaction pool")
    checks[name] = dict(height=height, block=block, taggedQueueResult=result,
                        submittedHash=signed_tx["extrinsic_hash"], poolRejected=True)


def included(chain, signed_tx, receipts, name, *, relay=None):
    height, _ = chain.head()
    wire = signed_tx["extrinsic"]
    expected = signed_tx["extrinsic_hash"]
    if relay:
        live.wait_height(relay.endpoint, height)
    require((relay or chain).call("author_submitExtrinsic", wire) == expected, "extrinsic hash mismatch")
    deadline = time.monotonic() + 75
    while time.monotonic() < deadline:
        tip, _ = chain.head()
        for n in range(height + 1, tip + 1):
            block = chain.call("chain_getBlockHash", n)
            body = chain.call("chain_getBlock", block)["block"]
            if wire in body["extrinsics"]:
                require(body["extrinsics"].count(wire) == 1, "duplicate extrinsic inclusion")
                receipts[name] = dict(height=n, block=block, extrinsic=expected,
                                      submittedTo="prunedObserver" if relay else "validator")
                print(f"{name} finalized at {n}", flush=True)
                return n, block
        height = tip
        time.sleep(0.4)
    raise TimeoutError(f"{name} did not finalize")


def check_state(chain, block, members, generation, nonce, pending):
    state = roster(chain, block)
    require(state == dict(members=sorted(members), notice=NOTICE, generation=generation, nonce=nonce),
            "steward membership, generation or nonce mismatch")
    require((chain.call("state_getStorage", PENDING, block) is not None) == pending,
            "incorrect pending steward proposal")


def check_pending(chain, block, approved_height, expected_hash):
    # StewardProposal is (Intent, approved_at: u32). Hash only the original SCALE intent bytes.
    raw = bytes.fromhex(chain.call("state_getStorage", PENDING, block)[2:])
    require(len(raw) > 4 and int.from_bytes(raw[-4:], "little") == approved_height
            and "0x" + hashlib.blake2b(raw[:-4], digest_size=32).hexdigest() == expected_hash,
            "stored proposal differs from the exact co-signed intent")


def economic_history(chain, start, end, validator):
    who = list(bytes.fromhex(validator))
    observed = []
    for n in range(start, end + 1):
        block = chain.call("chain_getBlockHash", n)
        header = chain.call("chain_getHeader", block)
        funds = chain.query({"Account": {"account": who}}, block)
        supply = chain.query("Supply", block)
        require(funds["stake"]["bonded"] == 150_000_000, "validator bond changed")
        if observed:
            prev = observed[-1]
            require(header["parentHash"] == prev["block"] and supply["pow"] == prev["powIssued"]
                    and supply["pos"] == prev["posIssued"] + SUBSIDY and supply["burned"] == prev["burned"]
                    and funds["free"] == prev["free"] + SUBSIDY, "unexpected balance, subsidy or ancestry")
        observed.append(dict(height=n, block=block, stateRoot=header["stateRoot"], powIssued=supply["pow"],
                             posIssued=supply["pos"], burned=supply["burned"], free=funds["free"],
                             bonded=funds["stake"]["bonded"], stewards=roster(chain, block),
                             pendingProposal=chain.call("state_getStorage", PENDING, block),
                             consentMask=chain.call("state_getStorage", CONSENTS, block)))
    return observed


def exercise(chain, peer, meta, keys, original, replacement, a):
    wallet = str(a.wallet)
    proposer, incoming = original[:2], replacement[1:]
    changes = {}
    reject = {}
    tx = {}
    start, before = chain.head()
    check_state(chain, before, original, 0, 0, False)
    require(live.status(chain.endpoint, before) == {"version": 26, "plan": None, "applied": None},
            "genesis must not preauthorize the successor")

    def rotation():
        earliest = chain.head()[0] + 12
        return earliest, request(chain, {"Rotate": {"members": roster_bytes(replacement), "earliest_height": earliest}})

    def co_sign(req, signers):
        return signed(wallet, req, [keys[member] for member in signers])

    def consent(req, member):
        return local(wallet, "steward-accept", keys[member], data=req)

    # First proposal exercises a full pause-and-cancel path. All incoming holders
    # can prove possession, yet execution must still wait for the public notice.
    early, first = rotation()
    first_tx = co_sign(first, proposer)
    first_execute = local(wallet, "steward-execute-rotation", first_tx["proposal_hash"])
    approval, approved = included(chain, first_tx, tx, "approveThenCancel")
    check_state(chain, approved, original, 0, 1, True)
    check_pending(chain, approved, approval, first_tx["proposal_hash"])
    for i, key in enumerate(incoming):
        h, _ = included(chain, consent(first, key), tx, f"firstConsent{i+1}")
    require(approval + NOTICE <= early and h + 1 < early, "missing early consent window")
    rejected(chain, first_execute, reject, "earlyRotationDespiteAllConsents", retryable=True)
    cancel = request(chain, {"Cancel": {"proposal_hash": first_tx["proposal_hash"]}})
    _, cancelled = included(chain, co_sign(cancel, original[1:]), tx, "cancelFirstRotation")
    check_state(chain, cancelled, original, 0, 2, False)
    rejected(chain, first_tx, reject, "replayCancelledApproval")

    # A distinct replacement proposal must collect each incoming key's own consent again.
    at, rotate = rotation()
    rotation_tx = co_sign(rotate, proposer)
    execute = local(wallet, "steward-execute-rotation", rotation_tx["proposal_hash"])
    require(execute["extrinsic_hash"] != first_execute["extrinsic_hash"], "rotation execution not proposal-bound")
    rejected(chain, co_sign(rotate, [original[0], incoming[0]]), reject, "oneIncumbentAndOneOutsider")
    approved_at, approved = included(chain, rotation_tx, tx, "approveEffectiveRotation")
    check_state(chain, approved, original, 0, 3, True)
    check_pending(chain, approved, approved_at, rotation_tx["proposal_hash"])
    require(approved_at + NOTICE <= at, "shortened rotation notice")
    consent_tx = consent(rotate, incoming[0])
    included(chain, consent_tx, tx, "secondProposalFirstConsent")
    rejected(chain, consent_tx, reject, "duplicateIncomingConsent")
    live.wait_height(chain.endpoint, at)
    rejected(chain, execute, reject, "missingConsentAfterNotice", retryable=True)
    included(chain, consent(rotate, incoming[1]), tx, "secondProposalFinalConsent")
    rejected(chain, first_execute, reject, "cancelledRotationCannotExecuteReplacement")
    # The validator already saw these exact bytes when one incoming consent
    # was missing. Relay only through the observer after the last consent.
    n, rotated = included(chain, execute, tx, "activateRotation", relay=peer)
    require(n >= at, "early rotation")
    check_state(chain, rotated, replacement, 1, 3, False)
    check_state(chain, chain.call("chain_getBlockHash", n - 1), original, 0, 3, True)
    rejected(chain, rotation_tx, reject, "replayAfterRotation")

    # The successor is first proposed after rotating. No genesis commitment exists.
    run = ("run", "--rm", "--pull=never", "--network", "none", meta["image"])
    wasm = live.docker(*run, "cat", live.RELEASE, binary=True)
    code_hash = "0x" + hashlib.blake2b(wasm, digest_size=32).hexdigest()
    earliest = chain.head()[0] + 12
    release = request(chain, {"Upgrade": {"code_hash": code_hash, "spec_version": 27, "earliest_height": earliest}})
    rejected(chain, co_sign(release, original[1:]), reject, "twoRetiredSigners")
    release_tx = co_sign(release, incoming)
    h, staged = included(chain, release_tx, tx, "newSignersApproveUpgrade")
    require(h + NOTICE <= earliest, "shortened upgrade notice")
    check_state(chain, staged, replacement, 1, 4, True)
    check_pending(chain, staged, h, release_tx["proposal_hash"])
    require(live.status(chain.endpoint, staged)["plan"] ==
            dict(codeHash=code_hash, version=27, earliestHeight=earliest), "wrong authorized runtime")
    wire = live.docker(*run, "silt-sdk-node", "encode-upgrade", "--runtime-wasm", live.RELEASE)
    wire_hash = "0x" + hashlib.blake2b(bytes.fromhex(wire[2:]), digest_size=32).hexdigest()
    rejected(chain, dict(extrinsic=wire, extrinsic_hash=wire_hash), reject, "earlyApprovedWasm", retryable=True)
    # Queues validate for the next produced block. Check the exact boundary
    # independently of the timing of our RPC submission and block production.
    live.wait_height(chain.endpoint, earliest - 1)
    for offset, expected in ((-2, "0x01"), (-1, "0x00")):
        block = chain.call("chain_getBlockHash", earliest + offset)
        require(validity(chain, wire, block).startswith(expected), "wrong runtime approval boundary")
    activation = live.enact(SimpleNamespace(rpc=chain.endpoint, genesis=chain.genesis, image=meta["image"]))
    end = activation["activationHeight"] + 1
    check_state(chain, chain.call("chain_getBlockHash", end), replacement, 1, 4, False)
    rejected(chain, release_tx, reject, "replayApprovalOnV27")
    changes.update(cancelled=first_tx["proposal_hash"], executedRotation=rotation_tx["proposal_hash"],
                   installedRuntime=release_tx["proposal_hash"])
    return dict(initialHeight=start, finalHeight=end, originalMembers=original,
                rotatedMembers=replacement, proposalHashes=changes, receipts=tx, negativeControls=reject,
                effectiveRotationEarliest=at, upgradeEarliest=earliest,
                upgradeBoundary={"lastIneligibleParent":earliest-2, "firstAdmissibleParent":earliest-1},
                activation=activation)


def run(a, key_dir):
    keys = {}
    for i in range(5):
        key = key_dir / f"steward-{i}.key"
        identity = local(str(a.wallet), "keygen", key)
        keys[normalize_hash(identity["account"])[2:]] = key
    require(len(keys) == 5, "key generation returned repeated accounts")
    first, second, third, fourth, fifth = list(keys)
    old, new = [first, second, third], [first, fourth, fifth]
    home = a.home / "chain"
    observer_dir, connection = a.home / "observer", a.home / "observer.json"
    started = False
    observer = None
    try:
        launch(home, a.image, a.wallet, False,
               release_stewards=dict(members=roster_bytes(old), notice_blocks=NOTICE))
        started = True
        meta = json.loads((home / "connection.json").read_text())
        observer = live.start_observer(SimpleNamespace(
            rpc=meta["endpoint"], genesis=meta["genesis"], image=meta["image"], network=meta["network"],
            author=meta["container"], anchor=meta["anchor"], spec=home / "chain.json", data=observer_dir, pruning="256"))
        public(connection, observer)
        chain = Chain(str(a.wallet), meta["endpoint"], meta["genesis"])
        peer = Chain(str(a.wallet), observer["rpc"], meta["genesis"])
        result = exercise(chain, peer, meta, keys, old, new, a)
        live.wait_height(peer.endpoint, result["finalHeight"])
        view = snapshot(peer)
        require(view["spec_version"] == 27 and view["generation"] == 1 and view["nonce"] == 4
                and [m["account"] for m in view["members"]] == sorted(new)
                and view["proposal"] is None and view["accepted_mask"] == 0,
                "operator-facing finalized snapshot differs after the release")
        hashes = {}
        for label, node in (("archive", chain), ("pruned", peer)):
            rows = economic_history(node, result["initialHeight"], result["finalHeight"], meta["validator"])
            for stage in result["activation"]["checkpoints"]:
                block = node.call("chain_getBlockHash", stage["height"])
                require(stage["block"] == block and stage["wasmSha256"] == live.code_sha(node.endpoint, block),
                        "peer carries different runtime history")
            hashes[label] = hashlib.sha256(json.dumps(rows, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
        require(hashes["archive"] == hashes["pruned"], "independent storage or balance history differs")
        files = {
            "node": "/usr/local/bin/silt-sdk-node", "v26LocalWasm": live.SOURCE,
            "v27LocalWasm": live.RELEASE, "v26ProductionNoticeWasm": "/usr/local/share/silt/production-notice-v26.wasm",
        }
        artifact_lines = live.docker("run", "--rm", "--pull=never", "--network", "none", meta["image"],
                                     "sha256sum", *files.values()).splitlines()
        digests = {line.split()[1]: line.split()[0] for line in artifact_lines}
        release = {name: digests[path] for name, path in files.items()}
        release["hostWallet"] = hashlib.sha256(a.wallet.read_bytes()).hexdigest()
        result.update(genesis=meta["genesis"], noticeBlocksForLocalTest=NOTICE, operatorSnapshot=view,
                      peerHistorySha256=hashes, artifactSha256=release, image=meta["image"],
                      firstBalance=rows[0], lastBalance=rows[-1])
        return result
    finally:
        try:
            if observer:
                live.stop_observer(connection, observer_dir)
        finally:
            if started:
                stop(home)
                (home / "operator.key").unlink()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--home", required=True, type=Path, help="fresh private directory for disposable test keys and nodes")
    parser.add_argument("--image", required=True)
    parser.add_argument("--wallet", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    args.home = args.home.resolve()
    args.wallet = args.wallet.resolve(strict=True)
    require(not args.output.exists() and args.output.parent.is_dir(), "select a fresh output")
    args.home.mkdir(mode=0o700, parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="stewards-", dir=args.home) as private:
        result = run(args, Path(private))
    public(args.output, result)
    print(json.dumps(result["peerHistorySha256"]), flush=True)
