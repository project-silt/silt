"""Exercise the shared slot candidate on a disposable delayed network with one clock ahead, then behind."""

import argparse
from collections import Counter
import hashlib
import json
import math
from pathlib import Path
import statistics
import tempfile

from missed_turn import (
    REWARD,
    agree,
    certificate,
    image_facts,
    launch_funded_localnet,
    observe,
    parallel,
    payout_block,
    require,
    shared_slot,
)
from clock_fixture import set_skew
from sdk_docker import CLIENTS
from sdk_finality_timing import shape


def digest(records):
    return hashlib.sha256(json.dumps(records, separators=(",", ":")).encode()).hexdigest()


def verify_replica(node, first, last, accounts):
    # Read the local finalized chain and account credits inside each independent node.
    script = """
import hashlib, json, sys
sys.path.insert(0, sys.argv[1])
from sdk_wallet import Chain
endpoint, genesis, first, last, accounts = json.load(sys.stdin)
c = Chain("silt-wallet", endpoint, genesis)
assert c.head()[0] >= last
rows = []
for height in range(first, last+1):
    h = c.call("chain_getBlockHash", height)
    credits = [c.call("state_call", "SiltApi_staking_reward", "0x"+a, h) for a in accounts]
    assert all(len(bytes.fromhex(s[2:])) == 8 for s in credits)
    rows.append([height, h, [int.from_bytes(bytes.fromhex(s[2:]),"little") for s in credits]])
print(hashlib.sha256(json.dumps(rows,separators=(",",":")).encode()).hexdigest())
"""
    return node.inside(
        "python3",
        "-c",
        script,
        CLIENTS,
        stdin=json.dumps([node.endpoint, node.genesis, first, last, accounts]),
        timeout=240,
    )


def tcp_rtt(node, peer):
    script = """
import json, socket, sys, time
samples = []
for i in range(5):
    begin = time.monotonic_ns()
    with socket.create_connection((sys.argv[1], 30333), timeout=5):
        samples.append(round((time.monotonic_ns() - begin) / 1e6, 2))
print(json.dumps(samples))
"""
    return json.loads(node.inside("python3", "-c", script, node.addr(peer)))


def summarize(rows, skew_index):
    intervals = sorted(r["elapsedMs"] for r in rows)
    return dict(
        firstHeight=rows[0]["height"],
        lastHeight=rows[-1]["height"],
        finalizedHeights=len(rows),
        intervalMs=dict(
            median=statistics.median(intervals),
            p95=intervals[math.ceil(0.95 * len(rows)) - 1],
            minimum=intervals[0],
            maximum=intervals[-1],
        ),
        emptySlots=sum(r["emptySlots"] for r in rows),
        retryHeights=sum(r["round"] > 0 for r in rows),
        rounds=dict(Counter(r["round"] for r in rows)),
        skewedProposerTurns=sum(r["height"] % 4 == skew_index for r in rows),
        skewedViewZeroTurnsFinalized=sum(
            r["height"] % 4 == skew_index and r["round"] == 0 for r in rows
        ),
        skewedPrepareInclusions=sum(bool(r["prepareMask"] & (1 << skew_index)) for r in rows),
        skewedCommitInclusions=sum(bool(r["commitMask"] & (1 << skew_index)) for r in rows),
        creditedGrains=sum(sum(r["paidGrains"]) for r in rows),
    )


def measure(chain, meta, links, image, steady_blocks, delay, offset):
    elected = sorted(meta["validators"], key=lambda n: n.account)
    accounts = [n.account for n in elected]
    skew_index = 0
    skew_node = elected[skew_index]
    nodes = [*elected, meta["observer"]]
    require(len(links) == 4 and all(len(row) == 2 for row in links), "missing shaped egress interface")
    rtt = tcp_rtt(elected[0], elected[1])
    require(
        statistics.median(rtt) >= 1.8 * delay, "validator TCP path did not show the configured delay"
    )
    print("Validator TCP round-trip samples (ms)", rtt, flush=True)
    fast = set_skew(skew_node, offset)
    with observe(chain) as (samples, reached):

        def window(blocks):
            begin = reached()
            for count in range(1, blocks + 1):
                reached(begin + count)
                if count % 20 == 0:
                    print(
                        f"Observed {count}/{blocks} finalized intervals, latest height {begin + count}",
                        flush=True,
                    )
            return begin, begin + blocks

        start, fast_end = window(steady_blocks)
        slow = set_skew(skew_node, -offset)
        slow_start, end = window(max(1, steady_blocks // 3))
        final_hash = agree(nodes, end)
    require(final_hash == samples[end]["block"], "observer sample and five-node checkpoint disagree")
    require(slow_start >= fast_end, "clock transition moved the head backward")
    print("Five nodes reached", end, "checking each height and account", flush=True)
    return audit(
        chain,
        meta,
        nodes,
        accounts,
        skew_index,
        samples,
        start,
        fast_end,
        slow_start,
        end,
        dict(
            image=image_facts(image),
            validatorEgressDelayMs=delay,
            shapedInterfaces=sum(map(len, links)),
            tcpRoundTripMs=rtt,
            fastClock=fast,
            slowClock=slow,
        ),
    )


def audit(
    chain, meta, nodes, accounts, skew_index, samples, start, fast_end, slow_start, end, conditions
):
    first_hash = samples[start]["block"]

    def balances(block):
        return [
            chain.query({"Account": {"account": list(bytes.fromhex(a))}}, block)["free"]
            for a in accounts
        ]

    funds_start = balances(first_hash)
    previous = first_hash
    last_slot = shared_slot(chain.call("chain_getHeader", previous))
    require(last_slot is not None, "expected a shared-slot parent")
    terminal = meta["launch"]["finalMiningHeight"]

    def signer_mask(signers):
        return sum(1 << index for index, account in enumerate(accounts) if account in signers)

    rows, history, total = [], [], [0] * 4
    for height in range(start + 1, end + 1):
        sample = samples[height]
        block_hash = sample["block"]
        paid = payout_block(chain, height, previous, accounts)
        require(paid["block"] == block_hash, "observer's sampled head changed")
        record = chain.call("chain_getBlock", block_hash)
        slot = shared_slot(record["block"]["header"])
        require(slot is not None and slot > last_slot, "nonmonotone finalized slot")
        cert = certificate(chain, record, paid, accounts)
        supply = chain.query("Supply", block_hash)
        require(
            supply["pow"] == REWARD * terminal and supply["pos"] == REWARD * (height - terminal),
            f"incorrect supply at height {height}",
        )
        amounts = [paid["paidGrains"][a] for a in accounts]
        for index, amount in enumerate(amounts):
            total[index] += amount
        rows.append(
            dict(
                height=height,
                block=block_hash,
                parent=previous,
                slot=slot,
                emptySlots=slot - last_slot - 1,
                round=cert["round"],
                prepareMask=signer_mask(cert["prepare"]),
                commitMask=signer_mask(cert["commit"]),
                rewardSignerMask=signer_mask(paid["signers"]),
                paidGrains=amounts,
                posIssuedGrains=supply["pos"],
                elapsedMs=sample["elapsedMs"],
            )
        )
        history.append([height, block_hash, amounts])
        previous, last_slot = block_hash, slot
    funds_end = balances(previous)
    require(
        all(b - a == amount for a, b, amount in zip(funds_start, funds_end, total)),
        "change in spendable balances differs from the rewards actually credited",
    )
    history_hash = digest(history)
    replicas = parallel(nodes, lambda n: verify_replica(n, start + 1, end, accounts))
    require(
        all(value == history_hash for value in replicas),
        "per-height finalized hashes or reward amounts disagree",
    )
    fast_rows = [row for row in rows if row["height"] <= fast_end]
    fast = summarize(fast_rows, skew_index)
    slow_rows = [row for row in rows if row["height"] > slow_start]
    slow = summarize(slow_rows, skew_index)
    transition = [row for row in rows if fast_end < row["height"] <= slow_start]
    return dict(
        scope="Four elected validators and an archive observer on one Docker host. No user transactions during measurement.",
        conditions=conditions,
        launch=meta["launch"],
        accountOrder=accounts,
        skewedValidatorIndex=skew_index,
        observationPollMs=50,
        fastClockSample=fast,
        slowClockSample=slow,
        restartSample=summarize(transition, skew_index) if transition else None,
        totalHeights=len(rows),
        totalIssuedGrains=len(rows) * REWARD,
        baseline=dict(height=start, block=first_hash),
        freeStartGrains=funds_start,
        freeEndGrains=funds_end,
        rewardsByAccountGrains=total,
        agreeingNodeReadbacksSha256=replicas,
        finalizedHashAndRewardHistorySha256=history_hash,
        sharedCheckpoint=dict(nodes=len(nodes), height=end, block=previous),
        blocks=rows,
    )


def write_report(path, report):
    with path.open("x", encoding="utf-8") as f:
        json.dump(report, f, indent=2)
        f.write("\n")
    for part in ("fastClockSample", "slowClockSample", "restartSample", "sharedCheckpoint"):
        print(part, report[part], flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="silt-sdk:shared-slots-v32")
    parser.add_argument("--shaper-image", default="silt-test:local-netem")
    parser.add_argument("--wallet", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--steady-blocks", type=int, default=120)
    parser.add_argument("--delay-ms", type=int, default=100)
    parser.add_argument("--offset-ms", type=int, default=350)
    args = parser.parse_args()
    if args.steady_blocks < 4 or not 0 < args.delay_ms <= 1000 or not 0 < args.offset_ms <= 1000:
        parser.error("supply at least four blocks and positive fault sizes of at most one second")
    with tempfile.TemporaryDirectory(prefix="silt-soak-") as tmp:
        with launch_funded_localnet(
            Path(tmp) / "network", args.image, args.wallet.resolve(), expected_version=32
        ) as (chain, _, meta):
            links = parallel(meta["validators"], lambda n: shape(n, args.shaper_image, args.delay_ms))
            report = measure(
                chain, meta, links, args.image, args.steady_blocks, args.delay_ms, args.offset_ms
            )
    write_report(args.output, report)


if __name__ == "__main__":
    main()
