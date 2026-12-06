"""Verify the last founding header, its scheduled successor and refusal controls."""

import argparse
from copy import deepcopy
import json
from pathlib import Path
import subprocess


def check(wallet, anchor, parent, first, second, old_cert, new_cert):
    height = int(second["number"], 16)
    first_claim = dict(parent=parent, header=first, certificate=old_cert)
    claim = dict(
        parent=first, header=second, certificate=new_cert, handoffCertificate=old_cert
    )

    def invoke(n, payload, accept):
        p = subprocess.run(
            [wallet, "verify-scp-header", anchor, str(n)],
            input=json.dumps(payload).encode(),
            capture_output=True,
            timeout=15,
        )
        if accept and not p.returncode:
            return json.loads(p.stdout)
        if not accept and p.returncode:
            return p.stderr.decode().strip()
        raise AssertionError(
            p.stderr.decode() if accept else "accepted invalid transition"
        )

    after = invoke(height, claim, True)
    before = invoke(height - 1, first_claim, True)
    missing = deepcopy(claim)
    missing.pop("handoffCertificate")
    altered = deepcopy(claim)
    altered["parent"]["extrinsicsRoot"] = "0x" + "77" * 32
    refused = dict(
        missingFoundingProof=invoke(height, missing, False),
        successorProofForFounder=invoke(
            height, dict(claim, handoffCertificate=new_cert), False
        ),
        oldAuthorityForNewHeight=invoke(
            height, dict(claim, certificate=old_cert), False
        ),
        replacementFoundingHeader=invoke(height, altered, False),
        prematureSwitch=invoke(
            height - 1, dict(first_claim, handoffCertificate=old_cert), False
        ),
    )
    return dict(founder=before, successor=after, refused=refused, passed=True)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("wallet", type=Path)
    p.add_argument("fixtures", type=Path)
    p.add_argument("output", type=Path)
    args = p.parse_args()

    def read(name):
        return json.loads((args.fixtures / name).read_bytes())

    f = read("runtime-payout.json")
    result = check(
        args.wallet,
        args.fixtures / "schedule.json",
        f["parent"],
        f["header"],
        read("runtime-successor.json")["header"],
        read("old-certificate.json"),
        read("new-certificate.json"),
    )
    args.output.write_text(
        json.dumps(dict(scope=f["scope"], **result), indent=2) + "\n"
    )
    print(json.dumps(result["successor"]))
