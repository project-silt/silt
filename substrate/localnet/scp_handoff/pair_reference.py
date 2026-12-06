"""Compare the private v41 payout to the stock local Bittensor owner/miner/validator flow."""

import argparse
import hashlib
import json
from pathlib import Path


def compare(silt_path, upstream_path):
    silt, upstream = (json.loads(p.read_bytes()) for p in (silt_path, upstream_path))
    if upstream["chain"]["specVersion"] != 499 or not upstream["isolatedDockerBridge"]:
        raise ValueError("expected the pinned local Subtensor reference")
    roles = ("owner", "miner", "validator")
    credits = {}
    for role in roles:
        payment = upstream["payouts"][role]
        before, after = payment["before"], payment["after"]
        increase = after["stake"] - before["stake"]
        if after["height"] != before["height"] + 1 or increase <= 0 or increase != payment["creditedAlphaAtomic"]:
            raise ValueError(f"invalid upstream {role} payout")
        credits[role] = dict(height=after["height"], increase=increase, block=after["block"])
    observed = upstream["payouts"]["gradeAtFirstMinerCredit"]
    work = silt["stocktensor"]
    payout = silt["firstWorkDerivedPayout"]
    if (work["weights"] != upstream["participants"]["validator"]["weightsAfterReveal"] or
            work["grade"]["height"] >= payout["height"] or any(payout["payout"][r] <= 0 for r in roles) or
            observed["payoutBlock"] != credits["miner"]["block"]):
        raise ValueError("grade row or payout is inconsistent with the recorded blocks")
    return dict(
        scope="Two disposable networks, independent genesis hashes, three registered roles. Each chain uses its own earning schedule.",
        silt=dict(version=41, genesis=silt["genesis"], work="three recorded Stocktensor forecasts",
                  gradeHeight=silt["gradeHeight"], firstPaymentUnderWorkGrade=payout, weights=work["weights"]),
        bittensor=dict(version=499, btcli=upstream["cli"], genesis=upstream["chain"]["genesis"],
                       work="reference validator submits one weight row", firstObservedCredits=credits,
                       gradeAtFirstMinerCredit=observed),
        sourceSha256={p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in (silt_path, upstream_path)},
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for field in ("silt", "upstream", "output"):
        parser.add_argument(field, type=Path)
    args = parser.parse_args()
    args.output.write_text(json.dumps(compare(args.silt, args.upstream), indent=2) + "\n")
