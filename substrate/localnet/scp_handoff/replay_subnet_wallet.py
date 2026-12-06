"""Recheck the private subnet payout using a native wallet and an independently supplied anchor."""

import argparse
import gzip
import hashlib
import json
from pathlib import Path
import subprocess


def replay(wallet, anchor, evidence, *, stream_history=False):
    with gzip.open(evidence, "rb") as stream:
        data = stream.read(16 * 1024 * 1024 + 1)
    if len(data) > 16 * 1024 * 1024:
        raise ValueError("private receipt exceeds 16 MiB")
    record = json.loads(data)
    trust = json.loads(anchor.read_bytes())
    if record["trust"] != trust:
        raise ValueError("supplied anchor differs from the chain under review")
    finality = record["finality"]
    height = int(finality["header"]["number"], 16)

    def verify(args, data):
        return json.loads(
            subprocess.run(
                [wallet, *map(str, args)],
                input=json.dumps(data).encode(),
                capture_output=True,
                check=True,
                timeout=15,
            ).stdout
        )

    verify(["verify-scp-anchor", anchor], record["genesisProof"])
    question, answer = record["workRequest"], record["workResponse"]
    miner = verify(["work-verify"], answer)["account"]
    validator = verify(["work-verify"], question)["account"]
    fields = question["message"]
    if (
        fields["genesis"].removeprefix("0x") != trust["genesis"]
        or fields["miner"] != miner
        or fields["validator"] != validator
    ):
        raise ValueError("work does not match the expected chain or participants")
    job, result = bytes.fromhex(record["challengeJob"]), bytes.fromhex(record["result"])
    digest = hashlib.sha256(result).hexdigest()
    if (
        hashlib.sha256(job).hexdigest() != fields["job_sha256"]
        or hashlib.sha256(b"SCPT\x00" + job).digest() != result
        or answer["message"] != dict(fields, result_sha256=digest)
    ):
        raise ValueError("signed response does not match the scored private job")
    payouts = {}
    for role in ("owner", "miner", "validator"):
        witness = record["witnesses"][role]
        args = [
            "verify-scp-payout",
            anchor,
            height,
            record["asset"],
            witness["cold"],
            witness["operator"],
        ]
        payouts[role] = verify(
            args, dict(finality, before=witness["before"], after=witness["after"])
        )
    if (
        payouts["owner"]["ownerReward"] <= 0
        or payouts["miner"]["mining"] <= 0
        or payouts["validator"]["grossDividend"] <= 0
    ):
        raise ValueError("missing role-specific payout")
    result = dict(
        height=height,
        payout={role: result["credited"] for role, result in payouts.items()},
        hash=payouts["miner"]["block"],
    )
    if stream_history:
        rows = [
            dict(header=h)
            for h in [*finality["ancestry"], finality["parent"], finality["header"]]
        ]
        if "handoffCertificate" in finality:
            boundary = finality["handoffCertificate"]["slot"]
            departing = next(
                row for row in rows if int(row["header"]["number"], 16) == boundary
            )
            departing["certificate"] = finality["handoffCertificate"]
        rows[-1]["certificate"] = finality["certificate"]

        def stream(records, succeeds=True):
            data = b"".join(json.dumps(record).encode() + b"\n" for record in records)
            run = subprocess.run(
                [wallet, "verify-scp-history", anchor, str(height)],
                input=data,
                capture_output=True,
                timeout=15,
            )
            if succeeds:
                run.check_returncode()
                return json.loads(run.stdout)
            if run.returncode == 0:
                raise ValueError("wallet accepted incomplete or inconsistent history")

        checked = stream(rows)
        if checked["block"] != result["hash"] or checked["headersChecked"] != len(rows):
            raise ValueError("streaming verification disagrees with the payout proof")
        stream(rows[:-1], succeeds=False)
        stream([*rows, rows[-1]], succeeds=False)
        stream(
            [
                dict(
                    rows[0], header=dict(rows[0]["header"], parentHash="0x" + "00" * 32)
                ),
                *rows[1:],
            ],
            succeeds=False,
        )
        if "handoffCertificate" in finality:
            del departing["certificate"]
            stream(rows, succeeds=False)
        result["streamedHeaders"] = len(rows)
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for arg in ("wallet", "anchor", "proof"):
        p.add_argument(arg, type=Path)
    p.add_argument(
        "--stream-history",
        action="store_true",
        help="also verify each header from the terminal and test incomplete streams",
    )
    args = p.parse_args()
    print(
        json.dumps(
            replay(
                args.wallet, args.anchor, args.proof, stream_history=args.stream_history
            )
        )
    )
