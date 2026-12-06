"""Reopen the four stopped private v42 databases and reveal their original pending grades."""

import argparse
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import secrets
from types import SimpleNamespace

from ballot_mesh import mesh, wait
from command_parity import exercise_commands
from native_handoff import RPC, call, save, wait as wait_rpc
from native_observers import PrivateObservers


def reveal_original(prior, observers, cli, rpc, query, tx, rows, report):
    reg = prior["commands"]["create"]["state"]
    base = {"asset": reg["asset"], "validator": reg["hotkey"]}

    def queue(block):
        return query({"WeightCommitments": base}, block)["commits"]

    old = prior["commands"]["commit-after-failure"]
    if (
        report["genesis"] != prior["genesis"]
        or report["certificateSha256"] != prior["certificateSha256"]
        or queue(old["hash"]) != old["state"]
        or len(old["state"]) != 2
    ):
        raise ValueError("wallet RPC identity, chain or original grade commitments changed")
    block = wait(lambda: rpc("chain_getBlockHash", 400066), "local catch-up to stalled block", 60)
    if queue(block) != old["state"]:
        raise ValueError("stalled block lost its two commitments")
    hot = cli("owner/default", "wallet", "show")["address"]
    expected_epoch = old["state"][0]["epoch"] + 1

    def in_window():
        policy = cli("owner/default", "subnet", "weight-commitments", "PARITY", "--validator", hot)["policy"]
        if policy["epoch"] > expected_epoch:
            raise ValueError("original reveal window has expired")
        return policy["epoch"] == expected_epoch

    wait(in_window, "original commitment reveal window", 150)
    for i in (1, 2):
        label = "recover-reveal-" + str(i)
        args = ["subnet", "reveal-weights", "PARITY", "--reveal-file", f"/home/grade{i}.json"]
        after = tx(label, "owner/default", args, lambda h, b: queue(b))
        if after != old["state"][i:]:
            raise ValueError("unexpected pending queue after grade reveal")
    head = rows["recover-reveal-2"]["height"]
    for node in observers.nodes:

        def finalized():
            tip = observers.rpc(node, "chain_getFinalizedHead")
            return int(observers.rpc(node, "chain_getHeader", tip)["number"], 16) >= head

        wait(finalized, "independent recovered finality", 60)
        for r in [old, {"height": 400066, "hash": block}, *rows.values()]:
            if observers.rpc(node, "chain_getBlockHash", r["height"]) != r["hash"]:
                raise ValueError("conflicting finalized history after restart")
    return dict(
        genesis=report["genesis"],
        certificateSha256=report["certificateSha256"],
        stalledHeight=400066,
        stalledHash=block,
        commitments=old["state"],
        reveals=rows,
        verifiedBySdkNodes=len(observers.nodes),
    )


def run(args):
    prior = json.loads(args.commands.read_bytes())
    work = args.work.resolve()
    anchor = json.loads((work / "anchor.json").read_bytes())
    if (
        prior["runtime"] != 42
        or prior["quorum"] != "3/4"
        or prior["genesis"] != "0x" + anchor["genesis"]
        or prior["wasmSha256"] != hashlib.sha256(args.wasm.read_bytes()).hexdigest()
    ):
        raise ValueError("requires the retained private v42 fixture and matching receipt")
    if any(
        (work / "operator-mesh" / ("state-" + n) / "rehearsal-stop-at").exists() for n in anchor["publicKeys"]
    ):
        raise ValueError("the original outage rehearsal still controls an operator")
    args.output.mkdir(mode=0o700)
    args.resume_grades = args.autonomous = True
    args.distributed_production = args.cli_aliases = False
    with ExitStack() as cleanup:
        obs = PrivateObservers(
            "silt-reopen-" + secrets.token_hex(4), work, args, cleanup, RPC, call, wait_rpc
        )

        def checkpoints():
            heads = obs.everywhere("chain_getFinalizedHead")
            return [
                dict(hash=h, height=int(obs.rpc(n, "chain_getHeader", h)["number"], 16))
                for n, h in zip(obs.nodes, heads)
            ]

        before = checkpoints()
        seen = {row["hash"] for row in before if row["height"] == 400066}
        if len(seen) != 1 or max(row["height"] for row in before) != 400066:
            raise ValueError("requires stopped SDK databases at the original unresolved 400066 checkpoint")
        save(args.output / "cold-checkpoints.json", before)

        def exercise(ids, hosts, state, status):
            result = exercise_commands(args, args.output, work, obs, resume=prior)
            if result["stalledHash"] not in seen:
                raise ValueError("resumed chain replaced its stalled checkpoint")
            return dict(result, initialHeads=before, finalHeads=checkpoints())

        opts = SimpleNamespace(
            anchor=work / "anchor.json",
            prior_checkpoints=None,
            offline=[],
            seeds=work / "mesh-seeds-400002",
            sdk_links=obs.socket_volumes,
            autonomous=exercise,
            empty_attendance=None,
            paged_witness=True,
            resume_grades=True,
            retain_logs=True,
            binary=args.mesh_binary,
            gateway="silt-test:transport",
            app="python:3.12-slim-bookworm",
        )
        report = mesh(opts, work / "operator-mesh")
    from grade_recovery import verify_recovered_history

    confirmations = {r["height"]: r["hash"] for r in report["reveals"].values()}
    confirmations[report["stalledHeight"]] = report["stalledHash"]
    if args.proof_image:
        report["offlineWalletChecks"] = verify_recovered_history(work, confirmations, args.proof_image)
    save(args.output / "retained-grade-recovery.json", report)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for flag in (
        "work",
        "commands",
        "bin",
        "wasm",
        "mesh-binary",
        "cli-wallet",
        "cli-parity-tools",
        "output",
    ):
        p.add_argument("--" + flag, type=Path, required=True)
    p.add_argument(
        "--proof-image",
        help="also check all certificates with the network-disabled native wallet in this local image",
    )
    p.add_argument("--image", default="silt-sdk:private-pq-v37")
    run(p.parse_args())
