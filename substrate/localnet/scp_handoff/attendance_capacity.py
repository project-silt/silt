"""Measure v42 attendance settlement on finalized blocks using 65 enrolled ML-DSA wallets."""

import hashlib
import json
import time
from pathlib import Path

from native_handoff import call, save

HERE = Path(__file__).resolve().parent
SCENARIOS = (
    ("full pages", [64] * 8),
    ("sustained overload", [65] * 8),
    ("light nonempty cohorts", [32] * 8),
    ("empty parents drain backlog", [0] * 8),
    ("intermittent bursts", [65, 0] * 4),
)


def measure(
    args,
    out,
    work,
    seeds,
    genesis,
    height,
    parent,
    pot,
    balances,
    inside,
    rpc,
    observers,
    mesh,
    certify,
):
    expected = balances(parent)
    state_key_code = (HERE / "operator_storage.py").read_text()
    names = ("ScpQueue", "ScpOutstanding", "ScpUnassigned")
    keys = json.loads(
        inside(
            "python3",
            "-c",
            state_key_code
            + "\nimport json,sys\nprint(json.dumps([key(n) for n in sys.argv[1:]]))",
            *names,
        )
    )

    def storage(block):
        changes = dict(rpc("state_queryStorageAt", keys, block)[0]["changes"])
        return [bytes.fromhex(changes[k][2:]) if changes.get(k) else b"" for k in keys]

    raw_queue, outstanding, unassigned = storage(parent)
    if raw_queue or int.from_bytes(outstanding, "little"):
        raise ValueError("enrollment must finish with an empty attendance queue")
    unpaid = 0
    empty_pots = int.from_bytes(unassigned, "little")
    queue = []
    results = []
    runtime = rpc("state_getRuntimeVersion", parent)
    if runtime["specVersion"] != 42 or runtime["specName"] != "silt-scp-lab":
        raise ValueError("requires private v42")
    for scenario, counts in SCENARIOS:
        for count in counts:
            start = time.monotonic()
            oldest = {k: queue[0][k] for k in ("height", "offset")} if queue else None
            packet = json.loads(
                call(
                    [
                        "node",
                        HERE / "paged_fixture.mjs",
                        "load",
                        work / "page-accounts",
                        seeds,
                        genesis,
                        height,
                        parent,
                        count,
                        json.dumps(oldest),
                    ]
                )
            )
            if len(packet["owners"]) != count or len(set(packet["owners"])) != count:
                raise ValueError("incorrect manifest size")
            if count:
                queue.append(
                    dict(height=height, offset=0, owners=packet["owners"], pot=pot)
                )
                unpaid += pot
            else:
                empty_pots += pot
            earned = 0
            paid_height = None
            if queue:
                first = queue[0]
                paid_height = first["height"]
                owners = first["owners"]
                offset = first["offset"]
                paid = owners[offset : offset + 64]
                if paid != packet["paid"]:
                    raise ValueError("recovered page differs from the oldest manifest")
                for index, owner in enumerate(paid, offset):
                    extra = (index - (paid_height - 1)) % len(owners) < first[
                        "pot"
                    ] % len(owners)
                    share = first["pot"] // len(owners) + int(extra)
                    expected[owner] += share
                    earned += share
                unpaid -= earned
                first["offset"] += len(paid)
                if first["offset"] == len(owners):
                    queue.pop(0)
            candidate = rpc("silt_privateScpCandidate", parent, packet["inherent"])
            votes = certify(height + 1, parent, candidate, mesh)
            parent = candidate["hash"]
            raw_queue, outstanding, unassigned = storage(parent)
            endpoints = (
                queue[0]["height"].to_bytes(4, "little")
                + queue[-1]["height"].to_bytes(4, "little")
                if queue
                else b""
            )
            if (
                raw_queue != endpoints
                or int.from_bytes(outstanding, "little") != unpaid
                or int.from_bytes(unassigned, "little") != empty_pots
                or balances(parent) != expected
            ):
                raise ValueError(
                    f"certified balances or escrow disagree at {height + 1}"
                )
            pages = sum((len(r["owners"]) - r["offset"] + 63) // 64 for r in queue)
            results.append(
                dict(
                    scenario=scenario,
                    height=height + 1,
                    hash=parent,
                    arrivals=count,
                    paidParent=paid_height,
                    paidReceipts=len(packet["paid"]),
                    paidGrains=earned,
                    outstandingGrains=unpaid,
                    queuedParents=len(queue),
                    queuedPages=pages,
                    votes=votes,
                    wallSeconds=round(time.monotonic() - start, 3),
                )
            )
            height += 1
            pot = 250_000_000  # Later blocks have no fee-paying transactions.
        print(scenario, "queued pages", pages, flush=True)
    if (
        queue
        or unpaid
        or observers.everywhere("chain_getFinalizedHead")
        != [parent] * len(observers.nodes)
    ):
        raise ValueError("settlement or independent finality incomplete")
    save(
        out / "attendance-capacity.json",
        dict(
            runtime=42,
            wasmSha256=hashlib.sha256(args.wasm.read_bytes()).hexdigest(),
            genesis=genesis,
            scope="One physical host, real wallet and witness signatures, controlled witness clocks, three-of-four PQ ballot mesh",
            checkedWalletsPerBlock=len(expected),
            independentSdkObservers=len(observers.nodes),
            blocks=results,
        ),
    )
