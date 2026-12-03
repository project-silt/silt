"""Measure finalized arrivals on a private four-validator Docker network during a scheduled absence."""
import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import statistics
import sys
import tempfile
import threading
import time

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent), str(HERE.parents[1] / "clients")]
from run import image_facts
from sdk_docker import REWARD, common_hash, docker, parallel, require, wait
from sdk_equal_votes import payout_block
from sdk_funded_localnet import launch_funded_localnet
from sdk_wallet import extrinsic_bytes
from silt_cli_status import Scale, certified_phases

FIRST_LOGICAL_VIEW = 1 << 40


@contextmanager
def observe(chain):
    stop = threading.Event()
    condition = threading.Condition()
    rows, errors = {}, []

    def collect():
        try:
            while not stop.is_set():
                height, block = chain.head()
                monotonic_ms, wall_ms = time.monotonic_ns() // 10**6, time.time_ns() // 10**6
                with condition:
                    if height not in rows:
                        prior = next(reversed(rows)) if rows else None
                        require(prior is None or prior + 1 == height, "observer skipped a finalized head")
                        rows[height] = dict(height=height, block=block, observedUnixMs=wall_ms,
                                            elapsedMs=monotonic_ms - rows[prior]["clock"] if prior else None,
                                            clock=monotonic_ms)
                        condition.notify_all()
                    require(rows[height]["block"] == block, "observer finalized competing blocks")
                stop.wait(0.05)
        except Exception as error:
            with condition:
                errors.append(error)
                condition.notify_all()

    def await_height(height=None):
        with condition:
            if not condition.wait_for(lambda: errors or (rows and (height is None or height in rows)), 150):
                raise TimeoutError(f"timed out waiting for finalized height {height}")
            if errors:
                raise errors[0]
            return next(reversed(rows)) if height is None else height

    worker = threading.Thread(target=collect, daemon=True)
    worker.start()
    try:
        yield rows, await_height
    finally:
        stop.set()
        worker.join(30)


def shared_slot(header):
    # SCALE DigestItem::PreRuntime, engine SLTS, compact length 8, then LE u64.
    entries = [bytes.fromhex(log[2:]) for log in header["digest"]["logs"]]
    stamped = [entry for entry in entries if entry.startswith(b"\x06SLTS")]
    if not stamped:
        return None
    require(len(stamped) == 1 and len(stamped[0]) == 14 and stamped[0][5] == 32,
            "malformed or duplicate slot digest")
    return int.from_bytes(stamped[0][6:], "little")


def certificate(chain, record, row, accounts):
    proofs = [p for engine, p in record["justifications"] or [] if extrinsic_bytes(engine) == b"SILT"]
    require(len(proofs) == 1, "expected one finality certificate on the canonical block")
    view = Scale(proofs[0]).number(8)
    require(view == 0 or view >= FIRST_LOGICAL_VIEW, "invalid logical ballot")
    round_number = view - FIRST_LOGICAL_VIEW + 1 if view else 0
    phases = {a: certified_phases(proofs[0], chain.genesis, row["parent"], row["height"], row["block"], a)
              for a in accounts}
    prepare = [a for a in accounts if "prepare" in phases[a]]
    commit = [a for a in accounts if "commit" in phases[a]]
    require(len(prepare) >= 3 and len(commit) >= 3, "expected three elected votes in both phases")
    return dict(round=round_number, initialProposer=accounts[row["height"] % 4],
                roundLeader=accounts[(row["height"] + round_number) % 4],
                prepare=prepare, commit=commit)


def agree(nodes, height):
    wait("all live nodes finalized the checkpoint", lambda: min(parallel(nodes, lambda n: n.final())) >= height)
    return wait("common checkpoint on all live nodes", lambda: common_hash(nodes, height))


def summarize(values):
    return dict(count=len(values), median=statistics.median(values), minimum=min(values), maximum=max(values))


def run(home, image, wallet, control, runtime_version=32):
    binaries = image_facts(image)
    with launch_funded_localnet(home, image, wallet, expected_version=runtime_version) as (chain, _, meta):
        elected = sorted(meta["validators"], key=lambda n: n.account)
        accounts = [n.account for n in elected]
        all_nodes = [*elected, meta["observer"]]
        with observe(chain) as (samples, reached):
            start = reached()
            reached(start + 6)
            target = start + 8
            absent = elected[target % 4]
            online = [n for n in all_nodes if n is not absent]
            prev_id = absent.id
            docker("stop", "--time", "1", absent.name)
            require(docker("inspect", "--format", "{{.State.Running}}", absent.name) == "false",
                    "proposer container still running")
            stopped = chain.head()[0]
            require(stopped < target, "proposer was stopped too late")
            reached(target + 2)
            offline_hash = agree(online, target + 2)
            restart_at = chain.head()[0]
            docker("start", absent.name)
            absent.start()
            require(absent.id == prev_id, "unexpected validator identity on restart")
            end = max(restart_at, chain.head()[0]) + 5
            reached(end)
            final_hash = agree(all_nodes, end)
        require(offline_hash == samples[target + 2]["block"] and final_hash == samples[end]["block"],
                "peers and observer snapshots differ")
        blocks = []
        terminal = meta["launch"]["finalMiningHeight"]
        last_slot = shared_slot(chain.call("chain_getHeader", samples[start]["block"]))
        require((last_slot is None) == control, "stock/trial slot digest differs from requested mode")
        for height in range(start + 1, end + 1):
            block = samples[height]["block"]
            previous = samples[height - 1]["block"]
            paid = payout_block(chain, height, previous, accounts)
            require(paid["block"] == block, "payout verified against a different block")
            record = chain.call("chain_getBlock", block)
            slot = shared_slot(record["block"]["header"])
            require((slot is None) == control, "missing trial slot or unexpected stock slot")
            timing = {}
            if slot is not None:
                require(slot > last_slot, "consecutive finalized blocks occupy the same or an earlier slot")
                timing = dict(slot=slot, emptySlotsSinceParent=slot - last_slot - 1,
                              observedAfterSlotStartMs=samples[height]["observedUnixMs"] - slot * 3000)
                require(timing["observedAfterSlotStartMs"] >= 0, "observer saw a block before its slot")
                if height == target:
                    require(slot >= last_slot + 2, "the absent proposer's opportunity was not skipped")
                last_slot = slot
            cert = certificate(chain, record, paid, accounts)
            if height == target:
                require(cert["round"] > 0 and cert["initialProposer"] == absent.account and
                        cert["roundLeader"] != absent.account, "a different proposer must finalize the missed turn")
            if target <= height <= target + 2:
                require(absent.account not in cert["prepare"] + cert["commit"],
                        "stopped validator appears in the finalized certificate")
            if target < height <= target + 2:
                require(absent.account not in paid["signers"] and paid["paidGrains"][absent.account] == 0,
                        "stopped validator received credit for an unsigned parent")
            supply = chain.query("Supply", block)
            require(supply["pow"] == terminal * REWARD and supply["pos"] == (height - terminal) * REWARD,
                    f"unexpected issuance at height {height}")
            blocks.append(dict(height=height, block=block, parent=previous, observedUnixMs=samples[height]["observedUnixMs"],
                               elapsedMs=samples[height]["elapsedMs"], **cert, **timing, parentRewardSigners=paid["signers"],
                               creditedGrains=paid["paidGrains"], powIssuedGrains=supply["pow"], posIssuedGrains=supply["pos"]))
        require(any(absent.account in r["commit"] for r in blocks if r["height"] > restart_at),
                "returning validator did not sign a finalized checkpoint")
        require(all(r["round"] == 0 for r in blocks if r["height"] <= start + 6),
                "all-online baseline included a missed turn")
        return dict(scope="One Docker host, four independent validator accounts and an archive observer.",
                    mode="stock control" if control else "shared-slot candidate", runtimeVersion=runtime_version, binaries=binaries,
                    launch=meta["launch"], targetHeight=target, stoppedValidator=absent.account,
                    finalizedHeightAfterStop=stopped, finalizedHeightBeforeRestart=restart_at,
                    baselineIntervalsMs=summarize([r["elapsedMs"] for r in blocks[:6]]),
                    missedTurnIntervalMs=samples[target]["elapsedMs"], observationPollMs=50,
                    offlineAgreement=dict(nodes=len(online), height=target + 2, block=offline_hash),
                    rejoinedAgreement=dict(nodes=len(all_nodes), height=end, block=final_hash), blocks=blocks)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True)
    parser.add_argument("--wallet", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--control", action="store_true")
    parser.add_argument("--runtime-version", type=int, default=32)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-slots-") as tmp:
        report = run(Path(tmp) / "network", args.image, args.wallet.absolute(), args.control, args.runtime_version)
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({k: report[k] for k in ("baselineIntervalsMs", "missedTurnIntervalMs", "rejoinedAgreement")}))


if __name__ == "__main__":
    main()
