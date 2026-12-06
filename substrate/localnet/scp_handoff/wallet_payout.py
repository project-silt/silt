"""Verify the three FRAME payout positions with an independent native wallet binary."""

import argparse
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import subprocess


def verify(wallet, fixture, anchor, certificate):
    case = json.loads(fixture.read_bytes())
    cert = json.loads(certificate.read_bytes())
    finality = {key: case[key] for key in ("parent", "header")}
    finality["certificate"] = cert

    def run(payload, *args, accepted=True):
        p = subprocess.run(
            [wallet, *map(str, args)],
            input=json.dumps(payload).encode(),
            capture_output=True,
            timeout=15,
        )
        if accepted:
            p.check_returncode()
            return json.loads(p.stdout)
        if p.returncode == 0:
            raise ValueError("wallet accepted an invalid proof")
        return p.stderr.decode().strip()

    head = run(finality, "verify-scp-header", anchor, case["height"])
    assert head["block"] == "0x" + case["candidate"]
    results, negatives = {}, {}
    for role in case["roles"]:
        args = [
            "verify-scp-payout",
            anchor,
            case["height"],
            case["asset"],
            role["cold"],
            role["operator"],
        ]
        proof = dict(finality, before=role["before"], after=role["after"])
        out = run(proof, *args)
        assert all(out[k] == v for k, v in role["expected"].items())
        results[role["role"]] = out
        if role["role"] != "miner":
            continue

        def reject(label, data, argv=args):
            negatives[label] = run(data, *argv, accepted=False)

        reject(
            "wrong target height",
            proof,
            [args[0], anchor, case["height"] + 1, *args[3:]],
        )
        reject("wrong wallet coldkey", proof, [*args[:4], "00" * 32, role["operator"]])
        reject("wrong subnet symbol", proof, [*args[:3], "FAKE", *args[4:]])
        reject("wrong stable operator", proof, [*args[:-1], "00" * 32])
        reject("wrong parent read proof", dict(proof, before=proof["after"]))
        reject("no child trie nodes", dict(proof, after=dict(proof["after"], proof=[])))
        bad = deepcopy(proof)
        leaf = bad["after"]["proof"][0]
        bad["after"]["proof"][0] = leaf[:-2] + f"{int(leaf[-2:], 16) ^ 1:02x}"
        reject("modified authenticated trie witness", bad)
        bad = deepcopy(proof)
        bad["header"]["stateRoot"] = "0x" + "33" * 32
        reject("substituted candidate state root", bad)
        bad = deepcopy(proof)
        bad["parent"]["extrinsicsRoot"] = "0x" + "33" * 32
        reject("substituted terminal header", bad)
        bad = deepcopy(proof)
        bad["certificate"]["envelopes"].pop()
        reject("insufficient final votes", bad)
    assert sum(item["credited"] for item in results.values()) == case["issued"]
    return dict(
        scope=case["scope"],
        trustedGenesis=case["genesis"],
        terminal=case["terminal"],
        certifiedHeader=head,
        distribution=results,
        refused=negatives,
        issued=case["issued"],
        anchorSha256=hashlib.sha256(anchor.read_bytes()).hexdigest(),
        certificateSha256=hashlib.sha256(certificate.read_bytes()).hexdigest(),
        passed=True,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("wallet", "fixture", "anchor", "certificate", "output"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    receipt = verify(args.wallet, args.fixture, args.anchor, args.certificate)
    args.output.write_text(json.dumps(receipt, indent=2) + "\n")
    print(
        json.dumps(
            {
                "passed": True,
                "block": receipt["certifiedHeader"]["block"],
                "refused": len(receipt["refused"]),
            }
        )
    )
