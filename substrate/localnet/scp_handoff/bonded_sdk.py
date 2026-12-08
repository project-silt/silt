"""Exercise bonded voting on private SDK blocks. The remote signer uses an SSH stdio link."""

import base64
import json
import os
import re
import subprocess
import tarfile
import time
from contextlib import ExitStack
from pathlib import Path

from bonded_wire import batch, blob, unpack, vector
from native_handoff import call, save
from paged_rehearsal import BOND_JOBS


def ballot_mesh(args, work, genesis, parent, cand, roster, seeds, sleeper, away, *, active_ids=None, cutoff_views=None, withheld=None, pause_second=None):
    ids = sorted(roster)
    groups = [{}, {}]
    for index, name in enumerate(ids):
        if active_ids is not None:
            if name in active_ids:
                groups[int(index >= (len(ids) + 1) // 2)][name] = seeds[name]
            continue
        if away and name == sleeper:
            continue
        groups[int(name == sleeper and bool(args.bonded_peer))][name] = seeds[name]
    active = sum(map(len, groups))
    processes = []

    def exchange(p, msg):
        p.stdin.write(json.dumps(msg, separators=(",", ":")) + "\n")
        p.stdin.flush()
        line = p.stdout.readline()
        if not line:
            raise RuntimeError("private signer closed early")
        return json.loads(line)

    with ExitStack() as stack:
        for idx, secrets in enumerate(groups):
            if not secrets:
                continue
            cmd = [str(args.bonded_sdk_host), "-test.run=^TestSDKPrivateBondHost$"]
            if idx and args.bonded_peer:
                host, path = args.bonded_peer.split(":", 1)
                if (
                    not re.fullmatch("[A-Za-z0-9_.-]+", host)
                    or host.startswith("-")
                    or not re.fullmatch("/[A-Za-z0-9_./-]+", path)
                ):
                    raise ValueError("invalid remote fixture location")
                cmd = [
                    "ssh",
                    "-C",
                    "-o",
                    "BatchMode=yes",
                    host,
                    "env",
                    "GOMAXPROCS=1",
                    "SILT_V43_SIGNER=1",
                    "nice",
                    "-n",
                    "15",
                    path,
                    cmd[1],
                ]
            p = subprocess.Popen(
                cmd,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                text=True,
                env={**os.environ, "SILT_V43_SIGNER": "1", "GOMAXPROCS": "4"},
            )

            def cleanup(p=p):
                p.stdin.close()
                try:
                    p.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait()

            stack.callback(cleanup)
            config = {
                "genesis": genesis[2:],
                "terminal": parent[2:],
                "threshold": 2 * len(ids) // 3 + 1,
                "publicKeys": roster,
            }
            if (
                exchange(
                    p,
                    {
                        "Anchor": config,
                        "Height": cand["height"],
                        "Value": cand["hash"][2:],
                        "Seeds": secrets,
                        "GraceMS": 12000 if idx or args.bonded_peer else 2000,
                    },
                )
                != "ready"
            ):
                raise RuntimeError("signer failed startup")
            processes.append(p)
        pending = []
        if pause_second:
            if len(processes) != 2:
                raise ValueError("outage rehearsal requires two signer groups")
            # Keep all messages from the second group offline. Deliver the first
            # group's traffic locally, then reconnect with the complete backlog.
            backlog = []
            until = time.monotonic() + 2
            while time.monotonic() < until:
                pending = exchange(processes[0], {"Deliver": pending})["Messages"] or []
                backlog.extend(pending)
                if any(json.loads(unpack(e["statement"]))["phase"] == "externalize" for e in pending):
                    raise ValueError("a minority externalized during the outage")
                if not pending:
                    time.sleep(0.02)
            pause_second()
            # The first group has seen these envelopes. The SCP engine handles repeats.
            pending = backlog
        final = {}
        deadline = time.monotonic() + 100
        while len(final) < active or pending:
            if time.monotonic() > deadline:
                raise RuntimeError(f"only {len(final)}/{active} votes delivered")
            outgoing = []
            for i, p in enumerate(processes):
                delivery = pending
                if cutoff_views is not None:
                    delivery = []
                    for env in pending:
                        msg = json.loads(unpack(env["statement"]))
                        if msg["phase"] == "externalize":
                            if i == 1 and msg["sender"] == withheld:
                                continue
                            cutoff_views[i].add(msg["sender"])
                        delivery.append(env)
                outgoing.extend(exchange(p, {"Deliver": delivery})["Messages"] or [])
            pending = outgoing
            for env in outgoing:
                statement = json.loads(unpack(env["statement"]))
                if statement["phase"] == "externalize":
                    final[statement["sender"]] = env
            if not pending:
                time.sleep(0.01)
        names = sorted(final)
        window = {}
        for p in processes if active_ids is None else []:
            while time.monotonic() < deadline:
                sigs = exchange(p, {"CloseWindow": names})["Window"]
                if sigs:
                    window.update(sigs)
                    break
                time.sleep(0.1)
            else:
                raise RuntimeError("private vote window deadline")
    compact_votes = []
    for name in names:
        env = final[name]
        topic = json.loads(unpack(env["statement"]))["topic"]
        compact_votes.append(
            bytes([ids.index(name)])
            + topic["C"]["N"].to_bytes(4, "little")
            + topic["HN"].to_bytes(4, "little")
            + blob(unpack(env["signature"]))
        )
    approvals = vector(
        [
            bytes([ids.index(name)]) + blob(unpack(window[name]))
            for name in sorted(window)
        ]
    )
    return final, compact_votes, approvals


def replica_cmd(args, action):
    host, signer = args.bonded_peer.split(":", 1)
    if not re.fullmatch("[A-Za-z0-9_.]+(?:-[A-Za-z0-9_.]+)*", host) or not re.fullmatch(
        "/tmp/silt-private-sdk43[.][A-Za-z0-9]+/signer", signer
    ):
        raise ValueError("expected isolated observer test directory")
    return [
        "ssh",
        "-C",
        "-o",
        "BatchMode=yes",
        host,
        "python3",
        str(Path(signer).with_name("bonded_remote.py")),
        action,
    ]


def replica_rpc(args, method, *params):
    answer = json.loads(
        call(
            replica_cmd(args, "rpc"),
            input=json.dumps(
                {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
            ),
        )
    )
    if "error" in answer:
        raise ValueError(answer["error"])
    return answer["result"]


def start_replica(args):
    call(replica_cmd(args, "start"))
    from native_handoff import wait

    wait(lambda: replica_rpc(args, "system_health"), "private observer SDK", 150)


def prepare_replica(args, work, cleanup):
    # The author is stopped at the mined checkpoint. Copy only public chain
    # state, never the author's wallet or networking identity.
    replica_cmd(args, "start")
    host, signer = args.bonded_peer.split(":", 1)
    location = str(Path(signer).parent)
    archive = work / "public-checkpoint.tgz"
    with tarfile.open(archive, "w:gz", compresslevel=1) as tar:
        for rel in (
            "raw.json",
            "anchor.json",
            "node/chains/silt-sdk-testnet/paritydb/full",
        ):
            tar.add(work / rel, arcname=rel)
    call(
        [
            "scp",
            "-q",
            archive,
            Path(__file__).with_name("bonded_remote.py"),
            f"{host}:{location}/",
        ]
    )
    call(
        [
            "ssh",
            "-o",
            "BatchMode=yes",
            host,
            "tar",
            "-xzf",
            location + "/public-checkpoint.tgz",
            "-C",
            location,
        ]
    )
    cleanup.callback(
        lambda: subprocess.run(
            replica_cmd(args, "stop"), check=False, capture_output=True
        )
    )
    start_replica(args)


def run_bonded_sdk(args, work, out, genesis, parent, rpc, inside, founding, funder):
    accounts = json.loads(
        inside("python3", "-c", BOND_JOBS.replace("range(65)", "range(99)"), genesis)
    )
    for _, tx in accounts:
        rpc("author_submitExtrinsic", tx)
    pending = {tx for _, tx in accounts}
    rows = json.loads(
        call(["node", Path(__file__).with_name("bonded_keys.mjs"), "info", work])
    )
    rows = rows[
        :100
    ]  # founder and 99 regular accounts. The last funded wallet stays unbonded.
    packets = {r["id"]: r for r in rows}
    selected = rows[-1]["id"]
    target_tx = accounts[-1][1]
    free_key = accounts[-1][0]["freeStorage"]
    seeds = {
        r["id"]: base64.b64encode(
            (
                work
                / (
                    "wallet.seed"
                    if r["i"] == -1
                    else "page-accounts/wallet-" + str(r["i"])
                )
            ).read_bytes()
        ).decode()
        for r in rows
    }
    founder = rows[0]["id"]
    seeds["founder"] = seeds[founder]
    current = founding["publicKeys"]
    prior_votes = []
    prior_window = vector([])
    prior_names = []
    earning = set()
    history = []
    phase = "enroll"
    backlog = []
    replica_live = args.bonded_replica

    def balance(at):
        raw = rpc("state_getStorage", free_key, at)
        return int.from_bytes(bytes.fromhex(raw[2:]), "little") if raw else 0

    for h in range(400001, 400030):
        first = h == 400001
        checkids = [founder] if first else []
        if phase == "qualify":
            checkids = [i for i in packets if i != founder]
        if phase == "check-in":
            checkids = [selected]
        checkins = []
        if checkids:
            checks = json.loads(
                call(
                    [
                        "node",
                        Path(__file__).with_name("bonded_keys.mjs"),
                        "checkin",
                        work,
                        genesis,
                        str(h - 1),
                        parent,
                    ]
                )
            )
            checkins = [r for r in checks if r["id"] in checkids]
        inh = batch(
            unpack(rows[0]["pk"]) if first else None,
            vector(prior_votes),
            prior_window,
            checkins,
        )
        if args.bonded_replica and phase == "offline":
            call(replica_cmd(args, "stop"))
            replica_live = False
        if args.bonded_replica and phase == "check-in":
            start_replica(args)
            for block, proof, expected in backlog:
                if replica_rpc(args, "silt_privateScpImport", block, proof) != expected:
                    raise ValueError("replica catch-up diverged")
            if replica_rpc(args, "chain_getFinalizedHead") != parent:
                raise ValueError("replica missed catch-up")
            replica_live = True
        cand = rpc("silt_privateScpCandidate", parent, inh)
        if rpc("silt_privateScpValidateCandidate", cand["block"]) != cand["hash"]:
            raise ValueError("SDK execution disagrees")
        if (
            replica_live
            and replica_rpc(args, "silt_privateScpValidateCandidate", cand["block"])
            != cand["hash"]
        ):
            raise ValueError("remote SDK rejected the candidate")
        away = phase in ("offline", "age-out", "check-in")
        final, votes, window = ballot_mesh(
            args, work, genesis, parent, cand, current, seeds, selected, away
        )
        raw = (
            json.dumps(
                {
                    "slot": h,
                    "value": cand["hash"][2:],
                    "envelopes": list(final.values()),
                }
            ).encode()
            if first
            else vector(votes)
        )
        if len(current) == 100 and len(votes) == 100:
            too_few = rpc(
                "silt_privateScpImport",
                cand["block"],
                "0x" + vector(votes[:66]).hex(),
                reject=True,
            )
            if "insufficient final votes" not in too_few:
                raise ValueError(too_few)
        if (
            rpc("silt_privateScpImport", cand["block"], "0x" + raw.hex())
            != cand["hash"]
        ):
            raise ValueError("import failed")
        proof = "0x" + raw.hex()
        if replica_live:
            if (
                replica_rpc(args, "silt_privateScpImport", cand["block"], proof)
                != cand["hash"]
                or replica_rpc(args, "chain_getFinalizedHead") != cand["hash"]
            ):
                raise ValueError("replica finality disagrees")
        elif args.bonded_replica:
            backlog.append((cand["block"], proof, cand["hash"]))
        if rpc("chain_getFinalizedHead") != cand["hash"]:
            raise ValueError("header did not finalize")
        body = rpc("chain_getBlock", cand["hash"])["block"]["extrinsics"]
        pending.difference_update(body)
        before = balance(parent)
        after = balance(cand["hash"])
        if before != after and target_tx not in body and selected not in prior_names:
            raise ValueError("paid without a parent vote")
        if selected in prior_names and after <= before:
            raise ValueError("timely final vote went unpaid")
        if selected in checkids and selected not in prior_names and before != after:
            raise ValueError("check-in caused payment")
        history.append(
            {
                "height": h,
                "phase": phase,
                "remoteSDK": replica_live,
                "hash": cand["hash"],
                "bondIncluded": target_tx in body,
                "threshold": 2 * len(current) // 3 + 1,
                "eligible": len(current),
                "votes": len(final),
                "targetVoted": selected in final,
                "targetEligible": selected in current,
                "targetCheckedIn": selected in checkids,
                "priorVotePaid": selected in prior_names,
                "freeGrains": after,
                "changeGrains": after - before,
            }
        )
        print(
            f"v43 height {h} {phase} votes {len(final)} eligible {len(current)} target balance {after}",
            flush=True,
        )
        if target_tx in body and before - after != 10_000_100_000:
            raise ValueError("unexpected permanent bond and fee")
        current_ids = {founder if n == "founder" else n for n in current}
        nextids = set(prior_names) | set(checkids) | (current_ids - earning)
        earning = current_ids
        if phase == "enroll" and not pending:
            phase = "qualify"
        elif phase == "qualify":
            phase = "vote"
        elif phase == "vote":
            if selected not in final:
                raise ValueError("did not join after check-in")
            phase = "offline"
        elif phase == "offline":
            phase = "age-out"
        elif phase == "age-out":
            phase = "check-in"
        elif phase == "check-in":
            if selected in current or selected in final:
                raise ValueError("returning signer still eligible before check-in")
            phase = "rejoined"
        elif phase == "rejoined":
            if selected not in final:
                raise ValueError("returning signer did not vote")
            phase = "settle"
        elif phase == "settle":
            save(
                out / "bonded-votes.json",
                {
                    "genesis": genesis,
                    "remote": args.bonded_peer.split(":")[0]
                    if args.bonded_peer
                    else None,
                    "target": selected,
                    "runtime": rpc("state_getRuntimeVersion", cand["hash"])[
                        "specVersion"
                    ],
                    "blocks": history,
                },
            )
            return
        current = {i: packets[i]["pk"] for i in nextids}
        prior_names = [founder if n == "founder" else n for n in sorted(final)]
        parent = cand["hash"]
        prior_votes = votes
        prior_window = window
    raise ValueError("did not complete enrollment and rejoin")
