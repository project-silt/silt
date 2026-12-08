"""Replay a finalized slot's actual envelopes at different arrival times on the two peers."""

import argparse
import json
import os
import subprocess
import time
from pathlib import Path

from bonded_native_peer import Link, ballot_id


def replay(signer, anchor, height, tip, envelopes, target, delayed, include):
    ids = sorted(envelopes)
    with subprocess.Popen(
        [signer, "-test.run=^TestSDKPrivateBondHost$"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        env={**os.environ, "SILT_V43_SIGNER": "1"},
    ) as proc:

        def step(message):
            proc.stdin.write(json.dumps(message, separators=(",", ":")) + "\n")
            proc.stdin.flush()
            line = proc.stdout.readline()
            return json.loads(line) if line else None

        # Verification-only replay. It must never sign a second reward list for a settled slot.
        assert (
            step(
                {
                    "Anchor": anchor,
                    "Height": height,
                    "Value": tip[2:],
                    "Seeds": {},
                    "GraceMS": 500,
                }
            )
            == "ready"
        )
        early = [envelopes[i] for i in ids if not delayed or i != target]
        assert step({"Deliver": early}) is not None
        time.sleep(0.75)
        if delayed:
            assert step({"Deliver": [envelopes[target]]}) is not None
        result = step({"CloseWindow": [i for i in ids if include or i != target]})
        proc.stdin.close()
        code = proc.wait(timeout=10)
        if result is None:
            reason = proc.stderr.read().strip()
            assert code != 0 and reason in (
                "omitted timely final vote",
                "late vote in window",
            ), reason
            return reason
        assert code == 0 and result["Window"] == {}
        return "accepted"


def run(args):
    root = args.work
    prior = json.loads((root / "result.json").read_text())
    first, final = prior["rows"]
    link = Link(first["head"], args.peer)
    envelopes = {}
    # Fetch the other machine's 50 previously transmitted final votes for this slot.
    for _ in range(final["peerReads"]):
        kind, batch = link.pull()
        if kind == "ballots":
            for env in batch:
                msg = ballot_id(env)
                if msg["slot"] == final["height"] and msg["phase"] == "externalize":
                    envelopes[msg["sender"]] = env
    assert len(envelopes) == 50
    # Send that public half back to its source over the existing native channel.
    link.sent = args.local_batches
    link.send("cutoff-replay", list(envelopes.values()))
    end = time.monotonic() + 90
    while time.monotonic() < end:
        packet = link.pull()
        if packet:
            kind, other = packet
            assert kind == "cutoff-replay"
            for env in other:
                msg = ballot_id(env)
                assert msg["sender"] not in envelopes
                envelopes[msg["sender"]] = env
            break
        time.sleep(0.1)
    assert len(envelopes) == 100
    keys = json.loads((root / args.keys).read_text())
    anchor = {
        "genesis": keys["genesis"],
        "terminal": first["head"][2:],
        "threshold": 67,
        "publicKeys": keys["publicKeys"],
    }
    outcomes = {
        str(count): replay(
            args.signer,
            anchor,
            final["height"],
            final["head"],
            envelopes,
            prior["lateAccount"],
            args.delayed,
            count == 100,
        )
        for count in (99, 100)
    }
    expected = (
        {"99": "accepted", "100": "late vote in window"}
        if args.delayed
        else {"99": "omitted timely final vote", "100": "accepted"}
    )
    assert outcomes == expected
    (root / "cutoff-result.json").write_text(
        json.dumps(
            {
                "replayHeight": final["height"],
                "authenticatedFinalVotes": len(envelopes),
                "graceMilliseconds": 500,
                "targetDelayed": args.delayed,
                "localBondedAccounts": len(keys["seeds"]),
                "decisions": outcomes,
                "signedApprovals": 0,
            },
            indent=2,
        )
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--work", required=True, type=Path)
    p.add_argument("--keys", required=True)
    p.add_argument("--peer", required=True)
    p.add_argument("--local-batches", required=True, type=int)
    p.add_argument("--signer", required=True)
    p.add_argument("--delayed", action="store_true")
    run(p.parse_args())
