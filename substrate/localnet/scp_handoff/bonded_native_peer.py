"""One half of the two-machine private v43 rehearsal. All peer traffic goes through the local SDK."""

import argparse
import hashlib
import json
import os
import subprocess
import time
import urllib.request
import zlib
from pathlib import Path

from bonded_wire import batch, blob, unpack, vector


def rpc(method, *params):
    body = json.dumps(
        {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
    ).encode()
    req = urllib.request.Request(
        "http://127.0.0.1:9944", body, {"Content-Type": "application/json"}
    )
    response = json.load(urllib.request.urlopen(req, timeout=90))
    if "error" in response:
        raise RuntimeError(response["error"]["message"])
    return response["result"]


class Link:
    def __init__(self, candidate, peer):
        self.candidate = candidate
        self.sent = self.received = self.failures = 0
        self.deferred = []
        rpc("silt_privateBallotOpen", peer, candidate)

    def send(self, kind, payload):
        data = zlib.compress(
            json.dumps([kind, payload], separators=(",", ":")).encode(), 1
        )
        if len(data) > 1024 * 1024:
            if kind != "ballots" or len(payload) < 2:
                raise ValueError("private message exceeds SDK batch limit")
            mid = len(payload) // 2
            self.send(kind, payload[:mid])
            self.send(kind, payload[mid:])
            return
        rpc("silt_privateBallotAppend", self.candidate, self.sent, "0x" + data.hex())
        self.sent += 1

    def pull(self):
        try:
            data = rpc("silt_privateBallotPull", self.candidate, self.received)
        except RuntimeError as exc:
            if "peer unavailable" not in str(exc):
                raise
            self.failures += 1
            return None
        if data is not None:
            self.received += 1
            return json.loads(zlib.decompress(bytes.fromhex(data[2:])))
        return None


def balance(account, tip):
    raw = bytes.fromhex(account)
    prefix = "0x0934b225d29c10c315cd2a2b1fea992b8706b3fd1947e099ac3e314b0d215d82"
    value = rpc(
        "state_getStorage",
        prefix + hashlib.blake2b(raw, digest_size=16).hexdigest() + account,
        tip,
    )
    return int.from_bytes(bytes.fromhex(value[2:]), "little") if value else 0


def ballot_id(env):
    return json.loads(unpack(env["statement"]))


def compact_vote(env, ids):
    msg = ballot_id(env)
    topic = msg["topic"]
    return (
        bytes([ids.index(msg["sender"])])
        + topic["C"]["N"].to_bytes(4, "little")
        + topic["HN"].to_bytes(4, "little")
        + blob(unpack(env["signature"]))
    )


def vote(args, cand, keys, late, link):
    tip = cand["hash"]
    h = cand["height"]
    ids = sorted(keys["publicKeys"])
    grace = 18000
    assert rpc("silt_privateScpValidateCandidate", cand["block"]) == tip
    proc = subprocess.Popen(
        [args.signer, "-test.run=^TestSDKPrivateBondHost$"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
        env={**os.environ, "SILT_V43_SIGNER": "1", "GOMAXPROCS": "2"},
    )

    def step(value):
        proc.stdin.write(json.dumps(value, separators=(",", ":")) + "\n")
        proc.stdin.flush()
        line = proc.stdout.readline()
        if not line:
            raise RuntimeError("local signer exited")
        return json.loads(line)

    try:
        assert (
            step(
                {
                    "Anchor": {
                        "genesis": keys["genesis"],
                        "terminal": cand["parent"][2:],
                        "threshold": 67,
                        "publicKeys": keys["publicKeys"],
                    },
                    "Seeds": keys["seeds"],
                    "Height": h,
                    "Value": tip[2:],
                    "GraceMS": grace,
                }
            )
            == "ready"
        )
        final, approvals = {}, {}
        deliver = []
        hold = None
        ready = remote_ready = closed = False
        deadline = time.monotonic() + 300
        all_early = None
        sent_late = False
        while time.monotonic() < deadline:
            for _ in range(8):
                packet = link.pull()
                if packet is None:
                    break
                kind, value = packet
                if kind == "ballots":
                    deliver.extend(value)
                elif kind == "ready":
                    remote_ready = True
                elif kind == "window":
                    approvals.update(value)
                elif kind == "proposal":
                    link.deferred.append(packet)
                    break
                else:
                    raise ValueError("unexpected ballot message")
            for env in deliver:
                statement = ballot_id(env)
                if statement["phase"] == "externalize":
                    final[statement["sender"]] = env
            if not closed:
                outgoing = step({"Deliver": deliver})["Messages"] or []
            else:
                outgoing = []
            deliver = []
            for env in outgoing:
                m = ballot_id(env)
                if m["phase"] == "externalize" and m["sender"] == late:
                    hold = env
                else:
                    deliver.append(env)
            if deliver:
                link.send("ballots", deliver)
            expected = len(ids) - bool(late)
            if len(final) >= expected and all_early is None:
                all_early = time.monotonic()
            if (
                all_early is not None
                and not ready
                and time.monotonic() - all_early > grace / 1000 + 0.5
            ):
                link.send("ready", True)
                ready = True
            if ready and remote_ready and hold and not sent_late:
                link.send("ballots", [hold])
                deliver.append(hold)
                sent_late = True
            if ready and remote_ready and len(final) == len(ids) and not closed:
                timely = [x for x in ids if x != late]
                sigs = step({"CloseWindow": timely})["Window"]
                if not sigs:
                    continue
                closed = True
                link.send("window", sigs)
                approvals.update(sigs)
            # Record the observed partition while both signers are running, before restoration.
            if link.failures and not (args.work / "partition.json").exists():
                (args.work / "partition.json").write_text(
                    json.dumps(
                        {
                            "head": rpc("chain_getFinalizedHead"),
                            "peerRequestFailed": True,
                            "finalVotesSeen": len(final),
                            "localAccounts": len(keys["seeds"]),
                            "threshold": 67,
                        }
                    )
                )
            if closed and len(approvals) == len(ids):
                break
            time.sleep(0.02)
        else:
            raise RuntimeError(
                f"slot {h} timed out: finals={len(final)} approvals={len(approvals)} reads={link.received} link failures={link.failures}"
            )
        votes = [compact_vote(final[x], ids) for x in ids]
        cert = "0x" + vector(votes[:67]).hex()
        if rpc("chain_getFinalizedHead") != tip:
            assert rpc("silt_privateScpImport", cand["block"], cert) == tip
        assert rpc("chain_getFinalizedHead") == tip
        timely_votes = [compact_vote(final[x], ids) for x in timely]
        window = vector(
            [bytes([ids.index(x)]) + blob(unpack(approvals[x])) for x in ids]
        )
        return (
            {
                "height": h,
                "head": tip,
                "authenticatedFinalVotes": len(final),
                "timelyVotes": len(timely),
                "windowApprovals": len(approvals),
                "minimumCertificate": 67,
                "peerReads": link.received,
                "failedPeerReads": link.failures,
            },
            batch(None, vector(timely_votes), window, []),
        )
    finally:
        proc.stdin.close()
        proc.wait(timeout=10)


def run(args):
    root = args.work
    keys = json.loads((root / args.keys).read_text())
    cand = json.loads((root / "candidate.json").read_text())
    assert len(keys["seeds"]) == 50 and len(keys["publicKeys"]) == 100
    target = min(keys["publicKeys"])
    # Both halves start from the identical stopped checkpoint and public parent payout.
    # An agreed slot lets each independently build the same first proposal during the partition.
    parent = cand["parent"]
    while time.time() < args.start_at:
        time.sleep(0.02)
    cand = rpc(
        "silt_privateScpCandidate", parent, (root / "parent-inherent").read_text()
    )
    cand["parent"] = parent
    print(f"proposed {cand['height']} {cand['hash']}", flush=True)
    link = Link(cand["hash"], args.peer)
    row, inherent = vote(args, cand, keys, target, link)
    # Both SDKs imported the first block. Only the proposer chooses the next timestamp.
    # Keep the old cursor until the recipient acknowledges the new proposal.
    if args.propose:
        proposal = rpc("silt_privateScpCandidate", cand["hash"], inherent)
        link.send("proposal", proposal)
        wanted = "ack"
    else:
        wanted = "proposal"
    deadline = time.monotonic() + 100
    while time.monotonic() < deadline:
        packet = link.deferred.pop(0) if link.deferred else link.pull()
        if packet and packet[0] == wanted:
            if wanted == "proposal":
                proposal = packet[1]
                assert (
                    rpc("silt_privateScpValidateCandidate", proposal["block"])
                    == proposal["hash"]
                )
                link.send("ack", proposal["hash"])
            else:
                assert packet[1] == proposal["hash"]
            break
        time.sleep(0.05)
    else:
        raise RuntimeError("native proposal exchange timed out")
    proposal["parent"] = cand["hash"]
    following, pending = vote(args, proposal, keys, None, link)
    del pending
    changes = {
        a: balance(a, following["head"]) - balance(a, row["head"])
        for a in keys["publicKeys"]
    }
    assert changes[target] == 0 and sum(v > 0 for v in changes.values()) == 99
    result = {
        "rows": [row, following],
        "lateAccount": target,
        "latePaymentGrains": changes[target],
        "paidAccounts": sum(v > 0 for v in changes.values()),
        "totalPaidGrains": sum(changes.values()),
        "partition": json.loads((root / "partition.json").read_text()),
    }
    (root / "result.json").write_text(json.dumps(result, indent=2))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--work", type=Path, required=True)
    p.add_argument("--start-at", type=int, required=True)
    p.add_argument("--keys", required=True)
    p.add_argument("--peer", required=True)
    p.add_argument("--signer", required=True)
    p.add_argument("--propose", action="store_true")
    run(p.parse_args())
