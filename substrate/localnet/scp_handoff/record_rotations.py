"""Replay successive quorum changes from the founding profile and a returning SDK database."""

import argparse
import gzip
import hashlib
import json
import subprocess
from pathlib import Path

from record_release import check, unpack_header


def record(run, wallet, output):
    def read(name):
        return json.loads((run / (name + ".json")).read_bytes())

    anchor = run / "anchor.json"
    generations = read("rotation-generations")
    execution = read("independent-execution")
    last = generations[-1]
    check(len(last["candidates"]) == len(last["certificates"]), "candidate count differs from certificate count")
    blocks = last["previousCheckpoints"] + [
        dict(header=c["header"], certificate=cert)
        for c, cert in zip(last["candidates"], last["certificates"])
    ]
    history = [dict(header=unpack_header(b["header"])[0], certificate=b["certificate"]) for b in blocks]
    tip = blocks[-1]["certificate"]["slot"]

    def stream(rows):
        return b"".join(json.dumps(row, separators=(",", ":")).encode() + b"\n" for row in rows)

    def verify(rows):
        return subprocess.run([wallet, "verify-scp-history", anchor, str(tip)], input=stream(rows),
                              capture_output=True, timeout=30)

    result = verify(history)
    result.check_returncode()
    proof = json.loads(result.stdout)
    returning = execution["returningFollower"]
    check(proof["block"] == returning["replayed"][-1]["hash"] == read("result")["finalized"],
          "returning node and native wallet disagree")
    schedule = read("anchor")
    changes = []
    while "successor" in schedule:
        schedule = schedule["successor"]
        height = schedule["startHeight"]
        departing_index = height - 400002
        incomplete = list(history)
        incomplete[departing_index] = dict(header=history[departing_index]["header"])
        check(verify(incomplete).returncode != 0, "missing departing certificate was accepted")
        changes.append(dict(height=height, validators=len(schedule["publicKeys"]), threshold=schedule["threshold"]))
    check(len(changes) == len(generations) >= 2, "missing repeated live key changes")
    check(all(g["isolatedSignersStalled"] for g in generations), "isolated signer made progress")
    check(len(returning["replayed"]) == len(history), "outage did not span all changes")
    prefix = f"verified-v{read('result')['wasmVersion']}-"
    files = {"rotation-anchor.json": anchor.read_bytes(),
             "rotation-history.ndjson.gz": gzip.compress(stream(history), mtime=0)}
    output.mkdir(parents=True, exist_ok=True)
    for name, data in files.items():
        (output / (prefix + name)).write_bytes(data)
    report = dict(changes=changes, wallet=proof, missingDepartingCertificatesRejected=len(changes),
                  outage=returning, production=execution["blocks"],
                  filesSha256={prefix + n: hashlib.sha256(data).hexdigest() for n, data in files.items()})
    (output / (prefix + "quorum-rotations.json")).write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("run", "wallet", "output"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    record(args.run, args.wallet, args.output)
