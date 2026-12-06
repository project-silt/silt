"""Exercise the durable host publisher across real process deaths on the private launcher."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import signal
import sqlite3
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE.parents[1] / "clients"))
from sdk_wallet import Chain, MAX_BLOCK_ITEM_BYTES, extrinsic_bytes, require
from stocktensor_grade_delivery import deliver_grade


def child(config, stop):
    conf = json.loads(Path(config).read_bytes())
    require(conf["endpoint"].startswith("https://127.0.0.1:"), "use a loopback private launch")
    work = json.loads(Path(conf["work"]).read_bytes())
    chain = Chain(conf["wallet"], conf["endpoint"], work["scope"]["genesis"])
    def checkpoint(point):
        if point == stop:
            os.kill(os.getpid(), signal.SIGKILL)
    result = deliver_grade(chain, Path(conf["key"]), work, conf["directory"],
                           verifier_image=conf["image"], checkpoint=checkpoint)
    print(json.dumps(result))


def run_child(config, stop):
    return subprocess.run([sys.executable, "-B", __file__, str(config), stop], capture_output=True,
                          text=True, timeout=210)


def state(directory):
    with closing(sqlite3.connect(directory / "grade-delivery.sqlite")) as db:
        row, = db.execute("SELECT state FROM publications").fetchall()
    return json.loads(row[0])


def crash_delivery(chain, key, work, directory):
    directory.mkdir(mode=0o700)
    work_file, config = directory / "work.json", directory / "private-config.json"
    work_file.write_text(json.dumps(work))
    config.write_text(json.dumps(dict(directory=str(directory), key=str(key), wallet=str(chain.wallet),
                             image=work["workerImage"], endpoint=chain.endpoint, work=str(work_file))))
    before, block = chain.head()
    actor = list(bytes.fromhex(work["scope"]["validator"]))
    before_nonce = chain.query({"Account":{"account":actor}}, block)["nonce"]
    evidence = {}
    sent = {}
    for point in ("commit-prepared", "commit-submitted", "commit-finalized", "reveal-prepared", "reveal-submitted",
                  "reveal-finalized", "delivered"):
        for retry in range(4):
            result = run_child(config, point)
            if result.returncode == -signal.SIGKILL or "RpcReplyLost" not in result.stderr or retry == 3:
                break
            # A temporary RPC interruption can happen on any authenticated read.
            # Restart the same publisher from its persistent journal and do not mint a new intent.
            time.sleep(1)
        require(result.returncode == -signal.SIGKILL, f"dispatcher missed {point}: " + result.stderr[-1100:])
        current = state(directory)
        attempt, = current["attempts"]
        hashes = {phase: attempt[phase]["signed"]["extrinsic_hash"] for phase in ("commit","reveal") if phase in attempt}
        require(all(hashes[k] == h for k,h in sent.items()), "signed publication bytes changed on restart")
        sent = hashes
        salt_hash = hashlib.sha256(json.dumps(attempt["fields"], sort_keys=True).encode()).hexdigest()
        evidence[point] = dict(signal="SIGKILL", signed=hashes, preimageSha256=salt_hash)
    require(len({item["preimageSha256"] for item in evidence.values()}) == 1, "commit/reveal preimage changed")
    delivery = state(directory)["delivered"]
    return delivery, dict(crashes=evidence, beforeHeight=before, beforeBlock=block,
                          beforeNonce=before_nonce, originalSignedHashes=sent)


def confirm_delivery(chain, work, directory, delivery, evidence, payout):
    config = directory / "private-config.json"
    with ThreadPoolExecutor(max_workers=3) as pool:
        outputs = list(pool.map(lambda _: run_child(config, "none"), range(3)))
    require(all(p.returncode == 0 and json.loads(p.stdout) == delivery for p in outputs),
            "concurrent post-payout retries changed the acknowledged grade")
    # An alternative copy for the same epoch must fail even when earlier calls succeeded.
    altered = json.loads((directory / "work.json").read_bytes())
    altered["verification"] = "ab" * 32
    bad_file = directory / "bad.json"
    bad_file.write_text(json.dumps(altered))
    bad_config = directory / "bad-config.json"
    bad_config.write_text(json.dumps(dict(json.loads(config.read_bytes()), work=str(bad_file))))
    rejected = run_child(bad_config, "none")
    require(rejected.returncode != 0 and "different forecast bundle" in rejected.stderr,
            "conflicting bundle accepted for a finalized slot")
    final_height, final_block = chain.head()
    key_query = {"Account":{"account": list(bytes.fromhex(work["scope"]["validator"]))}}
    require(chain.query(key_query, final_block)["nonce"] == evidence["beforeNonce"] + 2,
            "grader signed additional finalized transactions during recovery")
    counts = {name:[] for name in ("commit","reveal")}
    height, block = final_height, final_block
    while height > evidence["beforeHeight"]:
        body = chain.call("chain_getBlock", block)["block"]
        require(int(body["header"]["number"], 16) == height, "missing finalized publication history")
        for item in body["extrinsics"]:
            h = "0x" + hashlib.blake2b(extrinsic_bytes(item, limit=MAX_BLOCK_ITEM_BYTES), digest_size=32).hexdigest()
            for name in counts:
                if h == evidence["originalSignedHashes"][name]:
                    counts[name].append(height)
        height, block = height-1, body["header"]["parentHash"]
    require(block == evidence["beforeBlock"] and
            all(heights == [delivery[name]["height"]] for name,heights in counts.items()),
            "signed transactions were not finalized exactly once in the observed ancestry")
    require(payout["gradeUpdated"] == delivery["commit"]["height"] and
            payout["height"] > delivery["reveal"]["height"], "first settlement differs from accepted grade")
    attempt, = state(directory)["attempts"]
    fees = {}
    for name in ("commit", "reveal"):
        at = delivery[name]["block"]
        parent = chain.call("chain_getHeader", at)["parentHash"]
        actor_before = chain.query(key_query, parent)
        actor_after = chain.query(key_query, at)
        tx_id = attempt[name]["signed"]["tx_id"]
        receipt = chain.query({"Receipt":{"tx":list(bytes.fromhex(tx_id))}}, at)
        configured = chain.query("Supply", parent)["fee"]
        require(receipt["error"] is None and receipt["fee"] == configured == actor_before["free"] - actor_after["free"]
                and actor_after["nonce"] == actor_before["nonce"] + 1 and receipt["account"] == key_query["Account"]["account"],
                "native fee, account balance or nonce differs from the signed grade receipt")
        fees[name] = dict(txId=tx_id, height=delivery[name]["height"], parent=parent, block=at,
                          receiptFee=receipt["fee"], configuredFee=configured,
                          freeBefore=actor_before["free"], freeAfter=actor_after["free"])
    return dict(**evidence, fees=fees, recoveredAfterPayout=True, threeConcurrentRetriesReturnedSameReceipts=True,
                conflictingRedeliveryRejected=True, finalNonce=evidence["beforeNonce"] + 2,
                matchedFinalizedBlocks=counts, verifiedThrough=final_height, commitment=delivery["commitment"])


if __name__ == "__main__":
    child(*sys.argv[1:])
