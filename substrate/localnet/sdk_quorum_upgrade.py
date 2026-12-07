"""Verify a scheduled Wasm release with one of four elected validators offline."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys

SOURCE = "/usr/local/share/silt/pre-upgrade.wasm"
TARGET = "/usr/local/share/silt/runtime.wasm"
RPC = "http://127.0.0.1:9944"
REWARD = 250_000_000


def sha(data):
    return hashlib.sha256(data).hexdigest()


def wasm_hashes():
    before, after = Path(SOURCE).read_bytes(), Path(TARGET).read_bytes()
    return {"sourceSha256": sha(before), "targetSha256": sha(after),
            "codeHash": "0x" + hashlib.blake2b(after, digest_size=32).hexdigest()}


def prepare(image, parameters, tmp):
    from docker_handoff import docker
    # No node starts and no port is exposed while hashing this release.
    digest = json.loads(docker("run", "--rm", "-i", "--network", "none", image,
        "python3", "-", "release", input_text=Path(__file__).read_text()))
    params = json.loads(parameters.read_bytes())
    params["scheduled_upgrade"] = {"code_hash": digest["codeHash"], "spec_version": 24,
                                   "earliest_height": 50}
    out = tmp / "scheduled-parameters.json"
    out.write_text(json.dumps(params) + "\n")
    return out, digest


def tx_hash(encoded):
    return "0x" + hashlib.blake2b(bytes.fromhex(encoded.removeprefix("0x")), digest_size=32).hexdigest()


def guest(args):
    from sdk_wallet import Chain, require
    from sdk_live_upgrade import active_receipt, code_sha, status
    chain = Chain("silt-wallet", RPC, args[1])
    if args[0] == "submit":
        wire = subprocess.check_output(["silt-sdk-node", "encode-upgrade", "--runtime-wasm", TARGET],
                                       text=True).strip()
        tx = tx_hash(wire)
        require(chain.call("author_submitExtrinsic", wire) == tx, "submission hash differs")
        return tx
    if args[0] == "current":
        return status(RPC, chain.head()[1])["applied"]
    if args[0] != "read":
        raise ValueError("unknown action")
    spec = json.load(sys.stdin)
    require(chain.head()[0] >= max(spec["heights"]), "requested unfinalized checkpoint")
    rows = []
    for height in spec["heights"]:
        block = chain.call("chain_getBlockHash", height)
        body = chain.call("chain_getBlock", block)["block"]
        state = status(RPC, block)
        supply = chain.query("Supply", block)
        rewards = []
        positions = []
        for key in spec["accounts"]:
            data = chain.call("state_call", "SiltApi_staking_reward", "0x" + key, block)
            require(len(data) == 18, "unexpected encoded staking reward")
            rewards.append(int.from_bytes(bytes.fromhex(data[2:]), "little"))
            positions.append(chain.query({"Account": {"account": list(bytes.fromhex(key))}}, block))
        row = dict(height=height, block=block, stateRoot=body["header"]["stateRoot"],
                   version=chain.call("state_getRuntimeVersion", block)["specVersion"],
                   status=state, wasmSha256=code_sha(RPC, block),
                   activeReceipt=active_receipt(RPC, block) if state["version"] == 24 else None,
                   upgradeInclusions=sum(tx_hash(x) == spec["tx"] for x in body["extrinsics"]),
                   powIssued=supply["pow"], posIssued=supply["pos"], siltBurned=supply["burned"],
                   signerRewards=rewards, free=[p["free"] for p in positions],
                   selfBonds=[p["stake"]["bonded"] for p in positions])
        require(row["powIssued"] == 32 * REWARD and row["posIssued"] == (height - 32) * REWARD
                and sum(rewards) == REWARD and row["selfBonds"] == [150_000_000] * 4,
                "mining/validator issuance, payment or principal disagrees")
        rows.append(row)
    return rows


def run_case(nodes, observer, hashes, container_copy, stop, wait):
    from docker_handoff import parallel
    from handoff import require
    from sdk_docker import CLIENTS, ROOT
    localnet = "/opt/silt/substrate/localnet"

    peers = [*nodes, observer]
    offline = nodes[-1]
    for peer in peers:
        for filename in ("sdk_quorum_upgrade.py", "sdk_live_upgrade.py"):
            container_copy("cp", ROOT / "substrate/localnet" / filename, peer.name + ":" + localnet + "/" + filename)

    def call(peer, action, data=None):
        return json.loads(peer.inside("env", f"PYTHONPATH={CLIENTS}", "python3",
            localnet + "/sdk_quorum_upgrade.py", action, peer.genesis,
            stdin=json.dumps(data) if data is not None else None, timeout=100))

    def verify_stopped():
        offline.inside("python3", "-c", "from pathlib import Path\nimport socket\n"
            "assert not Path('/silt/node.pid').exists()\n"
            "with socket.socket() as s: assert s.connect_ex(('127.0.0.1',9944)) != 0")

    stop_height = offline.final()
    offline.inside("python3", "-c", stop)
    verify_stopped()
    wait("three validators finalized after shutdown", lambda: observer.final() >= stop_height + 4, 240)
    require(call(observer, "current") is None, "expected an unspent upgrade")
    submitter = nodes[0]
    actor = list(bytes.fromhex(submitter.account))
    recipient = list(bytes.fromhex(nodes[1].account))
    address_query = {"Account": {"account": actor}}
    queued_at = observer.final()
    at = observer.rpc("chain_getBlockHash", queued_at)
    nonce = observer.query(address_query, at)["nonce"]
    prerequisite = submitter.sign({"Transfer": {"to": recipient, "amount": 1_000}}, nonce)
    deferred = submitter.sign({"Transfer": {"to": recipient, "amount": 2_000}}, nonce + 1)
    require(submitter.rpc("author_submitExtrinsic", deferred["extrinsic"]) == deferred["extrinsic_hash"],
            "normal pool admission failed for the future nonce")
    tx = call(submitter, "submit")
    print("One validator offline; normal v23 transfer queued and runtime update submitted.", flush=True)
    applied = wait("three validators finalized runtime update", lambda: call(observer, "current"), 300)
    h = applied["height"]
    print(f"Three validators finalized v24 at block {h}.", flush=True)
    require(applied == dict(height=h, oldVersion=23, newVersion=24, codeHash=hashes["codeHash"]),
            "wrong upgrade record")
    evidence = dict(heights=list(range(h-1, h+5)), accounts=[n.account for n in nodes], tx=tx)
    wait("three validators finalized successor blocks", lambda: observer.final() >= h+4, 240)
    before_return = call(observer, "read", evidence)
    for row in before_return:
        k = row["height"]
        version = 23 if k < h else 24
        expected_plan = dict(codeHash=hashes["codeHash"], version=24, earliestHeight=50)
        require(row["status"] == dict(version=version, plan=expected_plan if k < h else None,
            applied=applied if k >= h else None) and row["version"] == version and
            row["wasmSha256"] == hashes["sourceSha256" if k < h else "targetSha256"] and
            row["upgradeInclusions"] == int(k == h) and row["activeReceipt"] == (applied if k > h else None),
            f"activation boundary differs at {k}")
        require(all(x > 0 for x in row["signerRewards"][:3]) and row["signerRewards"][3] == 0
                and row["siltBurned"] == before_return[0]["siltBurned"], "offline rewards or burn changed")
    for previous, current in zip(before_return, before_return[1:]):
        deltas = [v - old for old, v in zip(previous["free"], current["free"])]
        require(deltas == current["signerRewards"], "credited rewards differ from spendable changes")
    verify_stopped()
    require(all(v == before_return for v in parallel(nodes[:3], lambda node: call(node, "read", evidence))),
            "surviving validators disagree with observer")
    print("Surviving validators and observer agree; returning fourth validator.", flush=True)
    offline.start()
    wait("returning validator finalized both sides", lambda: offline.final() >= h+4, 240)
    require(call(offline, "read", evidence) == before_return, "returning validator disagrees")
    # A returning process may need an election/view before its next commit is included.
    next_height = max(h+5, offline.final()+1)
    restore = None
    for height in range(next_height, next_height + 24):
        wait("finalized after return", lambda: observer.final() >= height, 120)
        stage = evidence | {"heights": [height]}
        row = call(observer, "read", stage)[0]
        if row["signerRewards"][3] > 0:
            restore = row
            break
    require(restore and restore["status"]["applied"] == applied and restore["upgradeInclusions"] == 0,
            "fourth validator did not resume earning at a normally issued block")
    wait("all peers finalized the rejoined validator's reward", lambda: min(parallel(peers, lambda n: n.final())) >= restore["height"], 180)
    require(all(observation == [restore] for observation in parallel(peers, lambda node: call(node, "read", stage))),
            "peers disagree on reward after return")
    # No node receives the prerequisite until after the fourth validator has rejoined.
    # A successful second transfer therefore proves the actual pool preserved the
    # originally submitted, signed v23 extrinsic across the code change.
    first = observer.final()
    before = observer.rpc("chain_getBlockHash", first)
    require(observer.query(address_query, before)["nonce"] == nonce, "deferred tx ran too early")
    require(submitter.rpc("author_submitExtrinsic", prerequisite["extrinsic"]) == prerequisite["extrinsic_hash"],
            "prerequisite submission failed")
    def transfers_done():
        tip = observer.final()
        block = observer.rpc("chain_getBlockHash", tip)
        return tip if observer.query(address_query, block)["nonce"] == nonce + 2 else None
    last = wait("previously queued v23 transfer executed under v24", transfers_done, 150)
    transactions = [prerequisite["extrinsic_hash"], deferred["extrinsic_hash"]]
    found = []
    earnings = [0, 0]
    for k in range(first+1, last+1):
        block = observer.rpc("chain_getBlockHash", k)
        for wire in observer.rpc("chain_getBlock", block)["block"]["extrinsics"]:
            digest = tx_hash(wire)
            if digest in transactions:
                found.append({"hash": digest, "height": k})
        for i, node in enumerate(nodes[:2]):
            amount = observer.rpc("state_call", "SiltApi_staking_reward", "0x"+node.account, block)
            earnings[i] += int.from_bytes(bytes.fromhex(amount[2:]), "little")
    require([item["hash"] for item in found] == transactions, "transfers did not appear once in nonce order")
    final = observer.rpc("chain_getBlockHash", last)
    recipient_query = {"Account": {"account": recipient}}
    amount = 3_000
    fee = observer.query("Supply", before)["fee"]
    require(observer.query(recipient_query, final)["free"] - observer.query(recipient_query, before)["free"]
            == earnings[1] + amount and observer.query(address_query, final)["free"] -
            observer.query(address_query, before)["free"] == earnings[0] - amount - 2 * fee,
            "replayed transfers have incorrect balance changes")
    wait("all nodes finalized deferred transfers", lambda: min(parallel(peers, lambda p: p.final())) >= last, 180)
    require(all(block == final for block in parallel(peers, lambda p: p.rpc("chain_getBlockHash", last))),
            "deferred receipt block forks differ")
    final_supply = observer.query("Supply", final)
    require(final_supply["pos"] == (last - 32) * REWARD and final_supply["pow"] == 32 * REWARD,
            "deferred transfer fees changed gross issuance")
    end = dict(height=last, hash=final, stateRoot=observer.rpc("chain_getHeader", final)["stateRoot"],
               nodes=len(peers))
    deferred_result = dict(queuedOnVersion=23, submittedAfterHeight=queued_at, nonce=nonce+1,
        prerequisiteReleasedAfterHeight=first, executedOnVersion=24, included=found,
        signedV23Submissions=1, transferredGrains=amount, feeGrainsPerTransfer=fee)
    return dict(scope="Four elected validators and one independent full observer on one Docker Engine",
        release=hashes, postTransferFinalized=end, stoppedAfterHeight=stop_height, minimumFinalizedWhileOffline=h+4, activationHeight=h,
        submittedExtrinsic=tx, pendingTransfer=deferred_result, matchingPeers=len(peers),
        upgradeTicketConsumedAt=h, successorExecutionReceiptAt=h+1,
        offlineValidatorIndex=3, restartRewardHeight=restore["height"],
        finalized=[{key: row[key] for key in ("height", "block", "stateRoot", "version", "wasmSha256",
            "upgradeInclusions", "powIssued", "posIssued", "siltBurned", "signerRewards", "free", "selfBonds")}
            for row in before_return + [restore]], onChainReceipt=applied)


if __name__ == "__main__":
    print(json.dumps(wasm_hashes() if sys.argv[1:] == ["release"] else guest(sys.argv[1:])))
