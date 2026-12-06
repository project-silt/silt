"""Durable publication of a verified Stocktensor epoch to a private Silt chain."""
from contextlib import closing
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import sqlite3
import time

from sdk_wallet import MAX_BLOCK_ITEM_BYTES, RpcReplyLost, extrinsic_bytes, local, require
from silt_weight_commits import manual_weight_call, reveal_fields, weight_hash
from stocktensor_pq import verify_archive


def encoded(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)


def enrollment(chain, scope, block):
    base = {"asset": scope["asset"]}
    require(chain.query({"Netuid": base}, block) == scope["netuid"], "subnet number changed")
    roster = {n["uid"]: n for n in chain.query({"Neurons": base}, block) if n.get("hotkey")}
    members = chain.query({"MechanismEpoch": {**base, "mechanism": 0}}, block)["members"]
    identity = {}
    for role, uid in (("miner", scope["minerUid"]), ("validator", scope["graderUid"])):
        row = roster.get(uid)
        require(row and bytes(row["hotkey"]).hex() == scope[role], "Stocktensor work key changed")
        require(role != "validator" or members[uid]["permitted"], "validator no longer has its permit")
        identity[role] = [row["account"], members[uid]["registered"]]
    return identity


def find_spent(chain, tx, snapshot):
    """When the nonce has advanced, find the exact transaction on this finalized ancestry."""
    height, block = snapshot
    signed = tx["signed"]
    nonce = chain.query({"Account": {"account": tx["actor"]}}, block)["nonce"]
    require(nonce >= signed["nonce"], "signer nonce moved backwards")
    if nonce == signed["nonce"]:
        return None
    wire = extrinsic_bytes(signed["extrinsic"])
    require("0x" + hashlib.blake2b(wire, digest_size=32).hexdigest() == signed["extrinsic_hash"],
            "journaled transaction hash mismatch")
    while height > tx["height"]:
        body = chain.call("chain_getBlock", block)
        require(body and int(body["block"]["header"]["number"], 16) == height,
                "finalized block is unavailable for publication recovery")
        if any(extrinsic_bytes(x, limit=MAX_BLOCK_ITEM_BYTES) == wire for x in body["block"]["extrinsics"]):
            receipt = chain.query({"Receipt": {"tx": list(bytes.fromhex(signed["tx_id"]))}}, block)
            return checked_receipt(tx, dict(height=height, block=block, extrinsic_hash=signed["extrinsic_hash"],
                                            receipt=receipt))
        height, block = height-1, body["block"]["header"]["parentHash"]
    require(block == tx["block"], "signed checkpoint is outside finalized history")
    # A different transaction consumed the nonce. A later attempt must have its own recorded envelope.
    return {"displaced": True}


def checked_receipt(tx, found):
    receipt = found.get("receipt")
    require(receipt is not None and receipt["account"] == tx["actor"] and receipt["nonce"] == tx["signed"]["nonce"]
            and found["extrinsic_hash"] == tx["signed"]["extrinsic_hash"], "unexpected finalized grade receipt")
    return {**{k: found[k] for k in ("height", "block", "extrinsic_hash")}, "error": receipt["error"]}


def stage(chain, key, state, phase, action, save, checkpoint):
    attempt = state["attempts"][-1]
    tx = attempt.get(phase)
    if tx is None:
        preview = chain.prepare(key, action)
        signed = local(chain.wallet, "sign", key,
                       data=dict(genesis=chain.genesis, nonce=preview["nonce"], action=action))
        require(signed["account"].removeprefix("0x") == bytes(preview["account"]).hex()
                and signed["nonce"] == preview["nonce"], "wrong publication signer or nonce")
        tx = dict(signed=signed, actor=preview["account"], height=preview["height"], block=preview["block"])
        attempt[phase] = tx
        save()
        checkpoint(phase + "-prepared")
    if "result" in tx:
        return tx["result"]
    result = find_spent(chain, tx, chain.head())
    if result is None:
        try:
            chain.submit(tx["signed"])
        except RpcReplyLost:
            # Reenter through finalized history. The node may have received these
            # exact bytes, or the request may have disappeared before admission.
            checkpoint(phase + "-submission-uncertain")
            raise
        except (ValueError, RuntimeError) as exc:
            if "already imported" not in str(exc).lower() and "already in the pool" not in str(exc).lower():
                result = find_spent(chain, tx, chain.head())
                if result is None:
                    raise
        checkpoint(phase + "-submitted")
        if result is None:
            result = checked_receipt(tx, chain.wait(tx["signed"], tx["height"], True, tx["block"]))
    checkpoint(phase + "-finalized")
    tx["result"] = result
    save()
    return result


def deliver_grade(chain, grader_key, work, directory, *, verifier_image, checkpoint=None):
    """Return the same two finalized receipts whenever this signed epoch is redelivered."""
    for retry in range(4):
        try:
            return _deliver_grade(chain, grader_key, work, directory, verifier_image, checkpoint)
        except (RpcReplyLost, TimeoutError):
            if retry == 3:
                raise
            time.sleep(0.5)


def _deliver_grade(chain, grader_key, work, directory, verifier_image, checkpoint):
    directory = Path(directory)
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    checkpoint = checkpoint or (lambda _: None)
    scope, bundle = work["scope"], work["bundle"]
    validator, netuid, epoch = scope["validator"], scope["netuid"], bundle["epoch"]
    version = bundle.get("scoring_version")
    require(type(version) is int and 0 <= version < 2**64, "invalid Stocktensor bundle scoring_version")
    version_query = {"WeightsVersion": {"asset": scope["asset"]}}
    require(scope["genesis"] == chain.genesis and epoch >= 1 and bundle["validator"] == validator
            and bundle["netuid"] == netuid and local(chain.wallet, "address", grader_key)["account"] == validator,
            "wrong publication chain, subnet or validator")
    require(verifier_image == work["workerImage"] and re.fullmatch(r"sha256:[a-f0-9]{64}", verifier_image),
            "select the operator's pinned Stocktensor verifier image")
    require(work["weights"] == [[scope["minerUid"], 65535]] and
            bundle["weights"] == {scope["miner"]: "1.000000"}, "verified single-miner allocation required")
    slot = encoded([chain.genesis, netuid, validator, epoch])
    fingerprint = hashlib.sha256(encoded([work[k] for k in ("verification","bundle","jobs","weights")]).encode()).hexdigest()
    # RPC addresses and the handoff filename may change. The immutable payload and enrolled slots may not.
    public_scope = {k:scope[k] for k in ("asset","graderUid","minerUid","validator","miner")}
    path = directory / "grade-delivery.sqlite"
    with (directory/"grade-delivery.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        fd = os.open(path, os.O_CREAT | os.O_RDWR, 0o600)
        os.close(fd)
        with closing(sqlite3.connect(path)) as db:
            db.execute("CREATE TABLE IF NOT EXISTS publications (slot TEXT PRIMARY KEY, state TEXT NOT NULL)")
            row = db.execute("SELECT state FROM publications WHERE slot=?", (slot,)).fetchone()
            if row:
                state = json.loads(row[0])
                require(state["fingerprint"] == fingerprint and state["scope"] == public_scope,
                        "different forecast bundle already occupies this validator epoch")
            else:
                require(verify_archive(work, verifier_image) == work["verification"], "unverified Stocktensor archive")
                birth_height, birth_hash = work["finalizedBeforeRound"]
                tip = chain.head()
                require(0 <= birth_height <= tip[0] and chain.call("chain_getBlockHash", birth_height) == birth_hash,
                        "original Stocktensor round checkpoint is outside finalized history")
                state = dict(fingerprint=fingerprint, scope=public_scope, attempts=[],
                             enrollment=enrollment(chain, scope, birth_hash))
            def save():
                with db:
                    db.execute("INSERT INTO publications VALUES (?,?) ON CONFLICT(slot) DO UPDATE SET state=excluded.state",
                               (slot, encoded(state)))
            save()
            if "delivered" in state:
                return state["delivered"]
            capture = state["enrollment"]
            queue_query = {"WeightCommitments": {"asset":scope["asset"], "validator":capture["validator"][0]}}
            while True:
                snapshot = chain.head()
                attempt = state["attempts"][-1] if state["attempts"] else None
                # A prior reveal may already be final, even if the operator subsequently rotated its key.
                if attempt and "reveal" in attempt and "result" not in attempt["reveal"]:
                    known = find_spent(chain, attempt["reveal"], snapshot)
                    if known:
                        checkpoint("reveal-finalized")
                        attempt["reveal"]["result"] = known
                        save()
                reveal = attempt.get("reveal", {}).get("result") if attempt else None
                if reveal and not reveal.get("displaced") and reveal["error"] is None:
                    require(enrollment(chain, scope, reveal["block"]) == capture, "seat changed before finalized grade")
                    members = chain.query({"MechanismEpoch":{"asset":scope["asset"], "mechanism":0}},
                                          reveal["block"])["members"]
                    require(members[scope["graderUid"]]["weights"] == work["weights"], "wrong revealed weights")
                    keys = ("height","block","extrinsic_hash")
                    state["delivered"] = dict(commit={k:attempt["commit"]["result"][k] for k in keys},
                                              reveal={k:reveal[k] for k in keys}, commitment=attempt["hash"])
                    save()
                    checkpoint("delivered")
                    return state["delivered"]
                require(enrollment(chain, scope, snapshot[1]) == capture, "enrollment changed during grade publication")
                q = chain.query(queue_query, snapshot[1])
                require(q["policy"]["period"] and not q["policy"].get("pending"), "manual reveal policy must be stable")
                minimum = chain.query(version_query, snapshot[1])["minimum"]
                require(version >= minimum, f"signed Stocktensor scoring version {version} is below subnet minimum {minimum}")
                if attempt and "commit" not in attempt and attempt["fields"]["version_key"] < minimum:
                    # This legacy intent never acquired a signed envelope and cannot be in the pool.
                    attempt["expired"] = True
                if not attempt or attempt.get("expired"):
                    fields = reveal_fields(bytes.fromhex(validator), [scope["minerUid"]], [65535],
                                           [secrets.randbits(16) for _ in range(16)], version)
                    attempt = dict(fields=fields, hash=weight_hash(netuid, fields).hex())
                    state["attempts"].append(attempt)
                    save()
                if "commit" not in attempt:
                    # The runtime drops expired entries on insertion. Avoid paying to submit to a full live queue.
                    active = sum(c["epoch"] + q["policy"]["period"] >= q["policy"]["epoch"] for c in q["commits"])
                    if active >= 10:
                        time.sleep(0.5)
                        continue
                def action(kind, fields):
                    name, args = manual_weight_call(kind, fields, 0, None)
                    return {"Paid":{"fee":"Native","call":{"Epoch":{name:{"asset":scope["asset"], **args}}}}}
                commit = stage(chain, grader_key, state, "commit",
                               action("Commit", {"commit_hash":list(bytes.fromhex(attempt["hash"]))}), save, checkpoint)
                if commit.get("displaced"):
                    attempt.setdefault("replaced_commits", []).append(attempt.pop("commit"))
                    save()
                    continue
                if commit["error"] is not None:
                    reason = bytes(commit["error"]).decode(errors="replace")
                    if reason == "ten unrevealed weight commitments already exist":
                        attempt.setdefault("failed_commits", []).append(attempt.pop("commit"))
                        save()
                        continue
                    raise ValueError(f"commit failed in a finalized block: {reason}")
                if "reveal_epoch" not in attempt:
                    confirmed = chain.query(queue_query, commit["block"])
                    entry, = [c for c in confirmed["commits"] if bytes(c["hash"]).hex() == attempt["hash"]]
                    attempt["reveal_epoch"] = entry["epoch"] + confirmed["policy"]["period"]
                    save()
                snapshot = chain.head()
                q = chain.query(queue_query, snapshot[1])
                current, target = q["policy"]["epoch"], attempt["reveal_epoch"]
                if current < target:
                    time.sleep(0.4)
                    continue
                if current > target:
                    # Any successful old reveal necessarily precedes this finalized boundary.
                    # Check that ancestry before issuing a new salt or authorizing another nonce.
                    if "reveal" in attempt:
                        known = find_spent(chain, attempt["reveal"], snapshot)
                        if known and not known.get("displaced") and known["error"] is None:
                            checkpoint("reveal-finalized")
                            attempt["reveal"]["result"] = known
                            save()
                            continue
                    attempt["expired"] = True
                    save()
                    continue
                if attempt["fields"]["version_key"] < chain.query(version_query, snapshot[1])["minimum"]:
                    # A legacy commitment can have version zero even when the signed bundle is version one.
                    # Hold it through expiry before replacing it. Each pass reconciles any signed reveal first.
                    time.sleep(0.4)
                    continue
                require(any(bytes(c["hash"]).hex() == attempt["hash"] for c in q["commits"]),
                        "commitment disappeared from its finalized reveal window")
                try:
                    result = stage(chain, grader_key, state, "reveal", action("Reveal", attempt["fields"]), save, checkpoint)
                except (ValueError, RuntimeError):
                    # The next finalized block can raise the minimum or close the
                    # window between our policy read and the wallet or pool check.
                    _, latest = chain.head()
                    if (attempt["fields"]["version_key"] < chain.query(version_query, latest)["minimum"]
                            or chain.query(queue_query, latest)["policy"]["epoch"] > target):
                        continue
                    raise
                if result.get("displaced"):
                    attempt.setdefault("replaced_reveals", []).append(attempt.pop("reveal"))
                    save()
                    continue
                if result["error"] is not None:
                    # A reveal signed in the last block of an epoch may be dispatched in the next.
                    if chain.query(queue_query)["policy"]["epoch"] > target:
                        continue
                    raise ValueError("reveal failed or signer nonce was replaced")
