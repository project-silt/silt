"""Illustrative independent subnet worker; emits a fee request, then accepts a local 'submit' instruction."""

import argparse
import json
import os
import re
import sys
import time
from pathlib import Path
from sdk_round import digest_file, public_rules, submit
from sdk_wallet import Chain, local, require


def arithmetic_result(brief):
    match = re.fullmatch(rb"Check if (\d{1,16}) \+ (\d{1,16}) = (\d{1,17})", brief)
    require(match, "example worker expects a bounded arithmetic brief")
    left, right, claim = map(int, match.groups())
    result = left + right
    verdict = "correct" if claim == result else "incorrect"
    return f"{left}+{right}={result} (claim is {verdict})".encode()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--wallet", default="silt-wallet")
    p.add_argument("--rpc", required=True)
    p.add_argument("--genesis", required=True)
    p.add_argument("--key", type=Path, required=True)
    p.add_argument("--ticker", required=True)
    p.add_argument("--sponsor", required=True)
    p.add_argument("--brief", type=Path)
    p.add_argument("--artifact", type=Path)
    p.add_argument("--rules", type=Path)
    args = p.parse_args()
    c = Chain(args.wallet, args.rpc, args.genesis)
    who = list(bytes.fromhex(local(c.wallet, "address", args.key)["account"]))
    asset = list(args.ticker.encode("ascii"))
    h, block = c.head()
    state = c.query({"Subnet": {"asset": asset}}, block)
    work = state["round"]
    require(work, "no active assigned round")
    terms = {
        "id": asset,
        "version": work["version"],
        "round": work["id"],
        "terms": work["terms"],
    }
    start = time.monotonic_ns()
    review = public_rules(state["subnet"], args.rules)
    if review:
        job = next(
            (assignment for worker, assignment in work["jobs"] if worker == who), None
        )
        require(
            job
            and args.brief
            and args.artifact
            and job["Review"]["brief"] == digest_file(args.brief),
            "worker received the wrong brief",
        )
        args.artifact.write_bytes(arithmetic_result(args.brief.read_bytes()))
    output = submit(work, who, args.brief, args.artifact)
    call = {"Subnet": {"SubmitRound": {**terms, "output": output}}}
    nonce = c.query({"Account": {"account": who}}, block)["nonce"]
    request = {
        "genesis": c.genesis,
        "account": who,
        "at": block,
        "height": h,
        "nonce": nonce,
        "call": call,
        "call_hash": local(c.wallet, "hash-call", data=call),
        "expires": work["submit_until"],
        "pid": os.getpid(),
        "started_ns": start,
    }
    print(json.dumps(request), flush=True)
    # The parent can grant or decline fees. The local signer constructed its
    # immutable call itself; stdin does not supply a replacement or signing key.
    require(
        sys.stdin.readline().strip() == "submit", "worker did not authorize submission"
    )
    signed_at = time.monotonic_ns()
    receipt = c.fund_or_use_grant(args.key, request, sponsor=args.sponsor)
    print(
        json.dumps(
            {
                "pid": os.getpid(),
                "started_ns": start,
                "signed_ns": signed_at,
                "finalized_ns": time.monotonic_ns(),
                "record": receipt,
            }
        ),
        flush=True,
    )


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError) as error:
        sys.exit(str(error))
