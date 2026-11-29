"""Prepare a nonce-bound grant request or wallet action from verified parallel work."""

import argparse
import hashlib
import json
import sys
from pathlib import Path

from sdk_wallet import Chain, local, require


def digest_file(path):
    h = hashlib.sha384()
    with Path(path).open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return list(h.digest())


def public_rules(subnet, rules):
    policy = subnet["rules"]["policy"]
    if isinstance(policy, dict) and "Review" in policy:
        require(
            rules is not None, "reviewed work requires the local published rules file"
        )
        with Path(rules).open("rb") as f:
            public = f.read(8193)
        require(
            list(public) == policy["Review"]["rules"],
            "local rules differ from the published subnet policy",
        )
        return policy["Review"]
    require(
        rules is None, "an objective subnet publishes its checker directly on chain"
    )
    return None


def submit(work, who, brief=None, artifact=None, integer=None):
    index = next((i for i, item in enumerate(work["jobs"]) if item[0] == who), None)
    require(
        index is not None and work["outputs"][index] is None,
        "worker has no available assignment",
    )
    assignment = work["jobs"][index][1]
    if "Review" in assignment:
        require(
            brief and artifact and integer is None,
            "supply the assigned brief and result bytes",
        )
        require(
            assignment["Review"]["brief"] == digest_file(brief),
            "local brief differs from assigned brief",
        )
        return {"Artifact": digest_file(artifact)}
    require(brief is None and artifact is None, "objective result must be an integer")
    if "Dot" in assignment:
        item = assignment["Dot"]
        expected = sum(a * b for a, b in zip(item["left"], item["right"]))
        require(
            integer in (None, expected),
            "result differs from the public dot-product checker",
        )
        integer = expected
    require(
        type(integer) is int and -(2**127) <= integer < 2**127,
        "expected signed 128-bit result",
    )
    return {"Integer": integer}


def scores(work, inputs, directory, address):
    require(
        isinstance(inputs, list) and len(inputs) == len(work["jobs"]),
        "supply one score per assigned worker",
    )
    by_account = {}
    for item in inputs:
        require(
            set(item) == {"worker", "brief", "artifact", "score"},
            "unexpected ballot fields",
        )
        who = bytes(address(item["worker"]))
        require(who not in by_account, "duplicate worker score")
        by_account[who] = item
    result = []
    for (who, job), output in zip(work["jobs"], work["outputs"]):
        require(
            bytes(who) in by_account and "Review" in job, "incorrect reviewer roster"
        )
        item = by_account[bytes(who)]
        score = item["score"]
        require(
            type(score) is int and 0 <= score <= 65535,
            "score must be an unsigned 16-bit integer",
        )
        require(
            job["Review"]["brief"] == digest_file(directory / item["brief"]),
            "review brief differs from assigned brief",
        )
        if output is None:
            require(
                item["artifact"] is None and score == 0,
                "missing output needs a null artifact and zero score",
            )
            result.append([None, 0])
        else:
            require(
                isinstance(item["artifact"], str),
                "submitted work requires its artifact bytes",
            )
            artifact = digest_file(directory / item["artifact"])
            require(
                output == {"Artifact": artifact},
                "reviewed artifact differs from submitted bytes",
            )
            result.append([artifact, score])
    return result


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--rpc", default="http://127.0.0.1:9944")
    p.add_argument("--wallet", default="silt-wallet")
    p.add_argument("--genesis", required=True)
    p.add_argument("--key", required=True)
    p.add_argument("--ticker", required=True)
    p.add_argument("--rules", type=Path)
    cmds = p.add_subparsers(dest="command", required=True)
    a = cmds.add_parser("submit")
    a.add_argument("--brief", type=Path)
    a.add_argument("--artifact", type=Path)
    a.add_argument("--integer", type=int)
    a = cmds.add_parser("vote")
    a.add_argument("--scores", type=Path, required=True)
    args = p.parse_args()
    c = Chain(args.wallet, args.rpc, args.genesis)
    who = list(bytes.fromhex(local(c.wallet, "address", args.key)["account"]))
    h, block = c.head()
    asset = list(args.ticker.encode("ascii"))
    state = c.query({"Subnet": {"asset": asset}}, block)
    work = state["round"]
    require(work, "no active round")
    review = public_rules(state["subnet"], args.rules)
    terms = {
        "id": asset,
        "round": work["id"],
        "version": work["version"],
        "terms": work["terms"],
    }
    if args.command == "submit":
        end = work["submit_until"]
        out = submit(work, who, args.brief, args.artifact, args.integer)
        call = {"Subnet": {"SubmitRound": {**terms, "output": out}}}
    else:
        require(
            review
            and who in review["reviewers"]
            and all(row[0] != who for row in work["ballots"]),
            "not an eligible unvoted reviewer",
        )
        require(
            h >= work["submit_until"]
            or all(out is not None for out in work["outputs"]),
            "submissions can still change",
        )
        end = work["review_until"]
        row = scores(
            work, json.loads(args.scores.read_bytes()), args.scores.parent, c.account
        )
        call = {"Subnet": {"VoteRound": {**terms, "scores": row}}}
    require(h < end, "too late to include the prepared call")
    nonce = c.query({"Account": {"account": who}}, block)["nonce"]
    print(
        json.dumps(
            {
                "genesis": c.genesis,
                "at": block,
                "account": who,
                "nonce": nonce,
                "call": call,
                "call_hash": local(c.wallet, "hash-call", data=call),
                "expires": end,
            },
            indent=2,
        )
    )


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError) as error:
        sys.exit(str(error))
