"""Re-import v43 SDK blocks using minimum certificates and reconcile every voter balance."""

import argparse
import base64
import hashlib
import json
import secrets
import tarfile
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path

from archive_block import encode_block
from bonded_sdk import blob, vector
from native_handoff import RPC, call, save, wait


def read_compact(data, pos=0):
    width = (1, 2, 4)[data[pos] & 3]
    return int.from_bytes(data[pos : pos + width], "little") >> 2, pos + width


def proof_rows(data, pos=0):
    count, pos = read_compact(data, pos)
    rows = []
    for _ in range(count):
        start = pos
        length, pos = read_compact(data, pos + 9)
        if length != 3309:
            raise ValueError("invalid ML-DSA final signature")
        pos += length
        rows.append(data[start:pos])
    return rows, pos


def sdk(stack, root, bin_dir, *, name=None):
    if name is None:
        name = "silt-v43-audit-" + secrets.token_hex(5)
    call(
        [
            "docker",
            "run",
            "--detach",
            "--rm",
            "--network",
            "none",
            "--name",
            name,
            "-v",
            f"{root}:/lab",
            "-v",
            f"{bin_dir}:/bin43:ro",
            "--entrypoint",
            "/bin43/silt-sdk-node",
            "silt-sdk:private-pq-v37",
            "--base-path",
            "/lab/node",
            "--chain",
            "/lab/raw.json",
            "--private-scp-anchor",
            "/lab/anchor.json",
            "--database",
            "paritydb",
            "--state-pruning",
            "archive",
            "--blocks-pruning",
            "archive",
            "--no-telemetry",
            "--no-mdns",
            "--no-prometheus",
        ]
    )
    stack.callback(call, ["docker", "stop", "-t", "3", name])

    def rpc(method, *params, reject=False):
        reply = json.loads(
            call(
                ["docker", "exec", "-i", name, "python3", "-c", RPC, method],
                input=json.dumps(params),
            )
        )
        if reject:
            if "error" not in reply:
                raise ValueError("invalid proof accepted")
            return reply["error"]["message"]
        if "error" in reply:
            raise RuntimeError(reply["error"]["message"])
        return reply["result"]

    wait(lambda: rpc("system_health"), "audit SDK")
    return rpc


def audit(args):
    receipt = json.loads(args.receipt.read_text())
    genesis = receipt["genesis"]
    target = receipt["target"]
    anchor = json.loads((args.work / "anchor.json").read_text())
    pk = base64.b64decode(anchor["publicKeys"]["founder"])
    founder = hashlib.sha384(b"silt-ml-dsa-65-account-v9\0" + pk).hexdigest()[:64]
    accounts = [
        x[2:]
        for x in json.loads((args.work / "page-accounts/accounts.json").read_text())[
            :99
        ]
    ] + [founder]
    accounts.sort()
    # Twox128("Silt") || Twox128("Free"), followed by Blake2_128Concat(account).
    prefix = "0x0934b225d29c10c315cd2a2b1fea992b8706b3fd1947e099ac3e314b0d215d82"
    keys = {
        a: prefix + hashlib.blake2b(bytes.fromhex(a), digest_size=16).hexdigest() + a
        for a in accounts
    }
    checks = []
    with (
        tempfile.TemporaryDirectory(prefix="silt43-min-cert-") as temporary,
        ExitStack() as stack,
    ):
        root = Path(temporary)
        with tarfile.open(args.work / "public-checkpoint.tgz") as tar:
            tar.extractall(root, filter="data")
        source = sdk(stack, args.work, args.bin)
        replay = sdk(stack, root, args.bin)
        prior_roster = None
        for row in receipt["blocks"]:
            h, tip = row["height"], row["hash"]
            rec = source("chain_getBlock", tip)
            block = rec["block"]
            packet = encode_block(block)
            _, proof = rec["justifications"][0]
            proof = bytes.fromhex(proof[2:]) if isinstance(proof, str) else bytes(proof)
            roster = (
                [founder]
                if row["eligible"] == 1
                else [a for a in accounts if row["targetEligible"] or a != target]
            )
            required = row["threshold"]
            if h != 400001:
                ballots, _ = proof_rows(proof)
                if len(ballots) != row["votes"]:
                    raise ValueError("archived vote count disagrees")
                proof = vector(ballots[:required])
            if row["votes"] == 100:
                short = replay(
                    "silt_privateScpImport",
                    packet,
                    "0x" + vector(ballots[:66]).hex(),
                    reject=True,
                )
                dup = replay(
                    "silt_privateScpImport",
                    packet,
                    "0x" + vector([ballots[0], *ballots[:66]]).hex(),
                    reject=True,
                )
                if (
                    "insufficient final votes" not in short
                    or "invalid final ballot" not in dup
                ):
                    raise ValueError((short, dup))
            parent = block["header"]["parentHash"]
            inherent = bytes.fromhex(block["extrinsics"][0][2:])
            _, offset = read_compact(inherent)
            if h > 400001:
                if inherent[offset : offset + 4] != bytes([5, 2, 10, 0]):
                    raise ValueError("unexpected bonded inherent")
                votes, tail = proof_rows(inherent, offset + 4)
                owners = [prior_roster[v[0]] for v in votes]
                if len(votes) == 100:
                    malformed = blob(
                        inherent[offset : offset + 4]
                        + vector(votes[:-1])
                        + inherent[tail:]
                    )
                    # Wait out slot transitions when checking malformed candidate bodies.
                    for _ in range(30):
                        reason = replay(
                            "silt_privateScpCandidate",
                            parent,
                            "0x" + malformed.hex(),
                            reject=True,
                        )
                        if "waiting for next SCP slot" not in reason:
                            break
                        time.sleep(0.2)
                    if "waiting for next SCP slot" in reason:
                        raise ValueError(reason)
                    # Positive control proves this parent can build with the unmodified window.
                    replay("silt_privateScpCandidate", parent, block["extrinsics"][0])
            if replay("silt_privateScpImport", packet, "0x" + proof.hex()) != tip:
                raise ValueError("minimum-certificate replay diverged")
            if h > 400001 and len(prior_roster) >= 99 and len(block["extrinsics"]) == 1:

                def balances(rpc, at):
                    changes = dict(
                        rpc("state_queryStorageAt", list(keys.values()), at)[0][
                            "changes"
                        ]
                    )
                    return {
                        a: int.from_bytes(bytes.fromhex(changes[k][2:]), "little")
                        for a, k in keys.items()
                    }

                before = balances(replay, parent)
                after = balances(replay, tip)
                if after != balances(source, tip):
                    raise ValueError("replayed SDK balances disagree with original")
                n = len(owners)
                offset = (h - 2) % n
                expected = {a: 0 for a in accounts}
                for i, a in enumerate(owners):
                    expected[a] = 250_000_000 // n + int(
                        (i - offset) % n < 250_000_000 % n
                    )
                if {a: after[a] - before[a] for a in accounts} != expected:
                    raise ValueError("per-account payout mismatch")
                checks.append(
                    {
                        "height": h,
                        "voteHeight": h - 1,
                        "accountsChecked": len(accounts),
                        "paid": len(owners),
                        "grains": sum(expected.values()),
                        "targetGrains": expected[target],
                    }
                )
            prior_roster = roster
        if replay("chain_getFinalizedHead") != receipt["blocks"][-1]["hash"]:
            raise ValueError("wrong replay tip")
    return {
        "genesis": genesis,
        "tip": receipt["blocks"][-1]["hash"],
        "certificatePolicy": "minimum quorum on replay",
        "underThresholdRejected": True,
        "duplicateRejected": True,
        "omittedTimelyVoteRejected": True,
        "payouts": checks,
    }


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("work", "receipt", "bin", "output"):
        p.add_argument("--" + name, type=Path, required=True)
    args = p.parse_args()
    save(args.output, audit(args))
