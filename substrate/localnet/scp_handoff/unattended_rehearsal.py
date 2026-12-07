"""Observe autonomous private operators and interrupt one journal while its quorum runs."""

from concurrent.futures import ThreadPoolExecutor
from types import SimpleNamespace
import json
import hashlib
from ballot_mesh import mesh, wait
from docker_handoff import docker


def run_operators(out, work, args, observers, seeds, empty, version, accounts=None):
    if accounts:
        from unattended_wallets import exercise, fund

        fund(accounts, observers)

    def observe(ids, hosts, state, status):
        follower = ids[-1]
        online = ids[:-1]

        def states(names):
            with ThreadPoolExecutor(len(names)) as pool:
                return dict(
                    zip(names, pool.map(lambda i: status(i)["operator"], names))
                )

        def reached(names, height):
            # Each signer publishes its journal by atomic rename only after the
            # witness is durable. Observe those checkpoints without repeatedly
            # launching Python processes inside all the running validators.
            for name in names:
                checkpoint = json.loads((state[name] / "signer.json").read_bytes())
                if checkpoint["height"] < height:
                    return False
            return True

        paid = None
        if accounts:
            genesis = "0x" + json.loads((out / "anchor.json").read_bytes())["genesis"]
            paid = exercise(accounts, observers, status, hosts, work, seeds, genesis)
        if args.cli_parity_tools:
            from command_parity import exercise_commands
            if version != 42:
                raise ValueError("CLI parity requires private runtime v42")
            try:
                wait(lambda: reached(ids, 400002), "unattended operation on all four SDKs", 100)
                recover = None
                if args.grade_recovery:
                    from grade_recovery import rehearse
                    def recover(queue, commits):
                        return rehearse(out, ids, state, observers, queue, commits)
                report = exercise_commands(args, out, work, observers, recover)
                if recover:
                    from grade_recovery import record_final_grades
                    record_final_grades(out)
                return report
            except Exception as error:
                def diagnostic(i):
                    try:
                        snapshot = status(i)
                        operator = snapshot["operator"]
                        return {**{k: operator.get(k) for k in ("height", "head", "lastError")},
                                "errors": snapshot.get("errors", [])[-4:]}
                    except Exception as unavailable:
                        return {"statusError": str(unavailable)[-300:]}

                with ThreadPoolExecutor(len(ids)) as pool:
                    operators = dict(zip(ids, pool.map(diagnostic, ids)))
                (out / "cli-failure.json").write_text(json.dumps({
                    "runtime": version, "suite": args.cli_partials,
                    "exception": type(error).__name__, "operators": operators
                }, indent=2) + "\n")
                raise
        wait(lambda: reached(ids, 400002), "unattended operation on all four SDKs", 100)
        # Freeze only the signer process, preserving the authenticated gateway namespace.
        docker("pause", hosts[follower])
        if (
            docker("inspect", "--format", "{{.State.Paused}}", hosts[follower])
            != "true"
        ):
            raise ValueError("operator did not pause")
        frozen_hash = observers.rpc(observers.nodes[-1], "chain_getFinalizedHead")
        interrupted = int(
            observers.rpc(observers.nodes[-1], "chain_getHeader", frozen_hash)[
                "number"
            ],
            16,
        )
        try:
            wait(
                lambda: reached(online, interrupted + 4), "surviving quorum", 210
            )
            if (
                observers.rpc(observers.nodes[-1], "chain_getFinalizedHead")
                != frozen_hash
            ):
                raise ValueError("paused operator imported a block")
        finally:
            docker("unpause", hosts[follower])
        target = interrupted + 4
        wait(lambda: reached(ids, target + 1), "independent recovery", 120)
        latest = states(ids)
        at_target = [
            observers.rpc(name, "chain_getBlockHash", target)
            for name in observers.nodes
        ]
        if (
            len(set(at_target)) != 1
            or not at_target[0]
            or not set(range(interrupted + 2, target + 1))
            <= set(latest[follower]["fetched"])
        ):
            raise ValueError(
                "returning validator did not import peer-certified history"
            )
        authors = [i for i in ids if latest[i]["produced"]]
        if len(authors) < 2:
            raise ValueError("expected more than one autonomous producer")
        return dict(
            scope="private local OS namespaces on one physical host",
            quorum="3/4",
            runtimeVersion=version,
            firstScpHeight=400001,
            interruptedAfter=interrupted,
            agreedHeight=target,
            agreedHash=at_target[0],
            returningOperator=follower,
            authoredBy=authors,
            operators=latest,
            localSdkHashes=at_target,
            attendance=paid,
        )

    folder = work / "operator-mesh"
    folder.mkdir()
    options = SimpleNamespace(
        anchor=out / "anchor.json",
        prior_checkpoints=None,
        offline=[],
        seeds=seeds,
        sdk_links=observers.socket_volumes,
        autonomous=observe,
        grade_recovery=args.grade_recovery,
        empty_attendance=empty,
        wallet_cohort=bool(accounts),
        retain_logs=bool(getattr(args, "keep_work", None) or getattr(args, "resume_grades", False)),
        paged_witness=(version == 42),
        binary=args.mesh_binary,
        gateway="silt-test:transport",
        app="python:3.12-slim-bookworm",
    )
    result = mesh(options, folder)
    result["runtimeSha256"] = hashlib.sha256(args.wasm.read_bytes()).hexdigest()
    result["sdkNodeSha256"] = hashlib.sha256((args.bin/"silt-sdk-node").read_bytes()).hexdigest()
    result["signerSha256"] = hashlib.sha256(args.mesh_binary.read_bytes()).hexdigest()
    (out / "unattended.json").write_text(json.dumps(result, indent=2) + "\n")
