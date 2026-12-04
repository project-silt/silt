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
from sdk_finality_timing import shape
from sdk_funded_localnet import launch_funded_localnet
from sdk_wallet import extrinsic_bytes, local
from silt_cli_status import Scale, certified_phases
from checks import digest, send_transfers, tcp_rtt, verify_replica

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


def run(home, image, wallet, control, runtime_version=32, offline_blocks=3, transfer=False,
        slow_observer_ms=0, slow_observer_image=None):
    binaries = image_facts(image)
    with launch_funded_localnet(home, image, wallet, expected_version=runtime_version) as (chain, _, meta):
        elected = sorted(meta["validators"], key=lambda n: n.account)
        accounts = [n.account for n in elected]
        all_nodes = [*elected, meta["observer"]]
        slow_peer = None
        delay = None
        if slow_observer_ms:
            observer_image = docker("image", "inspect", "--format", "{{.Id}}", slow_observer_image or image)
            slow_peer = meta["startArchiveObserver"](observer_image)
            all_nodes.append(slow_peer)
            wait("additional observer joined all validators",
                 lambda: all(n.rpc("system_health")["peers"] == 5 for n in elected))
            interfaces = shape(slow_peer, "silt-test:local-netem", slow_observer_ms)
            rtt = tcp_rtt(elected[0], slow_peer)
            require(min(rtt) >= slow_observer_ms * 0.9, "observer delay did not take effect")
            delay = dict(egressMs=slow_observer_ms, measuredTcpRoundTripMs=rtt,
                         shapedInterfaces=len(interfaces), observerImage=observer_image, observerVotes=0)
        with observe(chain) as (samples, reached):
            start = reached()
            reached(start + 6)
            target = start + 8
            last_offline = target + offline_blocks - 1
            absent = elected[target % 4]
            online = [n for n in all_nodes if n is not absent]
            prev_id = absent.id
            docker("stop", "--time", "1", absent.name)
            require(docker("inspect", "--format", "{{.State.Running}}", absent.name) == "false",
                    "proposer container still running")
            stopped = chain.head()[0]
            require(stopped < target, "proposer was stopped too late")
            payments = []
            if transfer:
                reached(target + offline_blocks // 2 - 1)
                key = home / "wallets/accounts/operator/wallet.key"
                receiver = local(chain.wallet, "keygen", home / "recipient.key")["account"]
                payments = send_transfers(chain, key, receiver, 1)
                require(target <= payments[0]["height"] <= last_offline, "transfer missed its offline window")
                if slow_peer:
                    require(all(n.rpc("system_health")["peers"] == 4 for n in elected if n is not absent),
                            "slow observer disconnected during outage")
            for h in range(target, last_offline + 1):
                reached(h)
            offline_hash = agree(online, last_offline)
            restart_at = chain.head()[0]
            docker("start", absent.name)
            absent.start()
            require(absent.id == prev_id, "unexpected validator identity on restart")
            end = max(restart_at, chain.head()[0]) + 5
            reached(end)
            final_hash = agree(all_nodes, end)
        require(offline_hash == samples[last_offline]["block"] and final_hash == samples[end]["block"],
                "peers and observer snapshots differ")
        blocks = []
        terminal = meta["launch"]["finalMiningHeight"]
        last_slot = shared_slot(chain.call("chain_getHeader", samples[start]["block"]))
        require((last_slot is None) == control, "stock/trial slot digest differs from requested mode")
        for height in range(start + 1, end + 1):
            block = samples[height]["block"]
            previous = samples[height - 1]["block"]
            fee = sum(p["feeGrains"] for p in payments if p["height"] == height)
            paid = payout_block(chain, height, previous, accounts, fees=fee)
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
                if height == target and not slow_peer:
                    require(slot >= last_slot + 2, "the absent proposer's opportunity was not skipped")
                last_slot = slot
            cert = certificate(chain, record, paid, accounts)
            if height == target:
                require(cert["round"] > 0 and cert["initialProposer"] == absent.account and
                        cert["roundLeader"] != absent.account, "a different proposer must finalize the missed turn")
            if target <= height <= last_offline:
                require(absent.account not in cert["prepare"] + cert["commit"],
                        "stopped validator appears in the finalized certificate")
            if target < height <= last_offline:
                require(absent.account not in paid["signers"] and paid["paidGrains"][absent.account] == 0,
                        "stopped validator received credit for an unsigned parent")
            supply = chain.query("Supply", block)
            require(supply["pow"] == terminal * REWARD and supply["pos"] == (height - terminal) * REWARD,
                    f"unexpected issuance at height {height}")
            blocks.append(dict(height=height, block=block, parent=previous, observedUnixMs=samples[height]["observedUnixMs"],
                               elapsedMs=samples[height]["elapsedMs"], **cert, **timing, parentRewardSigners=paid["signers"],
                               creditedGrains=paid["paidGrains"], feeGrains=fee,
                               powIssuedGrains=supply["pow"], posIssuedGrains=supply["pos"]))
        require(any(absent.account in r["commit"] for r in blocks if r["height"] > restart_at),
                "returning validator did not sign a finalized checkpoint")
        baseline_retries = [r["height"] for r in blocks[:6] if r["round"]]
        if not slow_peer:
            require(not baseline_retries, "all-online baseline included a missed turn")
        audit_hash = digest([[r["height"], r["block"], [r["creditedGrains"][a] for a in accounts]] for r in blocks])
        readbacks = parallel(all_nodes, lambda n: verify_replica(n, start + 1, end, accounts))
        require(all(h == audit_hash for h in readbacks), "nodes differ on finalized hashes or payments")
        return dict(scope=f"One Docker host, four validator accounts and {len(all_nodes) - 4} archive observer(s).",
                    mode="stock control" if control else "shared-slot candidate", runtimeVersion=runtime_version, binaries=binaries,
                    launch=meta["launch"], targetHeight=target, stoppedValidator=absent.account,
                    payments=payments, finalizedHashAndRewardHistorySha256=audit_hash, agreeingNodeReadbacksSha256=readbacks,
                    slowObserver=delay,
                    finalizedHeightAfterStop=stopped, finalizedHeightBeforeRestart=restart_at,
                    baselineRetryHeights=baseline_retries,
                    # The first snapshot may observe its block partway through its turn.
                    baselineIntervalsMs=summarize([r["elapsedMs"] for r in blocks[1:6]]),
                    missedTurnIntervalMs=samples[target]["elapsedMs"], observationPollMs=50,
                    offlineAgreement=dict(nodes=len(online), firstHeight=target, height=last_offline, block=offline_hash),
                    rejoinedAgreement=dict(nodes=len(all_nodes), height=end, block=final_hash), blocks=blocks)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True)
    parser.add_argument("--wallet", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--control", action="store_true")
    parser.add_argument("--runtime-version", type=int, default=32)
    parser.add_argument("--offline-blocks", type=int, default=3, help="number of finalized heights to observe before restart")
    parser.add_argument("--transfer", action="store_true", help="send a signed transfer midway through the offline window")
    parser.add_argument("--slow-observer-ms", type=int, default=0,
                        help="add a non-voting peer with this outgoing network delay; measure at a separate observer")
    parser.add_argument("--slow-observer-image", help="override the delayed peer's binary to check compatibility")
    parser.add_argument("--expect-only-offline-misses", action="store_true",
                        help="fail if a healthy proposer misses a slot or replacing an absent proposer takes more than one slot")
    args = parser.parse_args()
    if args.offline_blocks < 3:
        parser.error("use at least three offline blocks")
    if not 0 <= args.slow_observer_ms <= 2000:
        parser.error("observer delay must be between zero and 2000 milliseconds")
    if args.slow_observer_image and not args.slow_observer_ms:
        parser.error("--slow-observer-image requires a delayed observer")
    if args.expect_only_offline_misses and args.control:
        parser.error("checking empty slots requires a shared slot schedule")
    with tempfile.TemporaryDirectory(prefix="silt-slots-") as tmp:
        report = run(Path(tmp) / "network", args.image, args.wallet.absolute(), args.control, args.runtime_version,
                     args.offline_blocks, args.transfer, args.slow_observer_ms, args.slow_observer_image)
    if args.expect_only_offline_misses:
        unexpected = []
        last_offline = report["offlineAgreement"]["height"]
        for row in report["blocks"]:
            if row["height"] > last_offline:
                break
            absent = (row["height"] > report["finalizedHeightAfterStop"]
                      and row["initialProposer"] == report["stoppedValidator"])
            if row["round"] != int(absent) or row["emptySlotsSinceParent"] > int(absent):
                unexpected.append(row["height"])
        report["cadenceCheck"] = dict(firstHeight=report["blocks"][0]["height"], lastHeight=last_offline,
                                      unexpectedHeights=unexpected, passed=not unexpected)
    with args.output.open("x") as out:
        out.write(json.dumps(report, indent=2) + "\n")
    print(json.dumps({k: report[k] for k in ("baselineIntervalsMs", "missedTurnIntervalMs", "rejoinedAgreement")}))
    if args.expect_only_offline_misses:
        require(report["cadenceCheck"]["passed"], f"unexpected proposal rounds or slot gaps at {unexpected}; see {args.output}")


if __name__ == "__main__":
    main()
