"""Private same-database quorum outage with two finalized grade commitments."""

import json
import time

from ballot_mesh import wait


def rehearse(out, ids, state, observers, queue, commits):
    height = 400066
    if len(commits) != 2 or max(c["height"] for c in commits) > height:
        raise ValueError("both grades must already be committed by the target height")
    interrupted = ids[:2]

    def process(name):
        return json.loads((state[name] / "rehearsal-process.json").read_bytes())

    def journal(name):
        data = json.loads((state[name] / "signer.json").read_bytes())
        return {key: data[key] for key in ("height", "head", "witness")}

    def common(method, *params):
        values = observers.everywhere(method, *params)
        if not values[0] or any(value != values[0] for value in values):
            raise ValueError(f"independent nodes disagree on {method}")
        return values[0]

    genesis = common("chain_getBlockHash", 0)
    try:
        for name in interrupted:
            path = state[name] / "rehearsal-stop-at"
            tmp = path.with_suffix(".new")
            tmp.write_text(str(height))
            tmp.replace(path)
        wait(lambda: all(not process(n)["running"] for n in interrupted), "two cold operator outages", 120)
        stopped = {n: process(n) for n in interrupted}
        locked = {n: journal(n) for n in interrupted}
        block = common("chain_getBlockHash", height)
        if any(j["height"] != height or "0x" + j["head"] != block for j in locked.values()):
            raise ValueError("interrupted signers disagree on the checkpoint")
        wait(
            lambda: observers.everywhere("chain_getFinalizedHead") == [block] * len(ids),
            "all four SDKs at the stalled block",
            25,
        )
        start = time.monotonic()
        # The incident log contains 331 seconds of stationary finality.
        while time.monotonic() - start < 331:
            time.sleep(5)
            if common("chain_getFinalizedHead") != block or any(process(n)["running"] for n in interrupted):
                raise ValueError("head or available quorum changed during outage")
        if queue(block) != commits:
            raise ValueError("checkpoint lost pending grade commitments")
        held = round(time.monotonic() - start, 2)
    finally:
        for name in interrupted:
            (state[name] / "rehearsal-stop-at").unlink(missing_ok=True)
    wait(
        lambda: all(
            process(n)["running"] and process(n)["generation"] > stopped[n]["generation"] for n in interrupted
        ),
        "cold restart using both original volumes",
        30,
    )
    wait(
        lambda: all(observers.everywhere("chain_getBlockHash", height + 1)), "same-chain quorum recovery", 90
    )
    child = common("chain_getBlockHash", height + 1)
    if common("chain_getHeader", child)["parentHash"] != block or common("chain_getBlockHash", 0) != genesis:
        raise ValueError("recovery broke chain ancestry")
    wait(lambda: all(journal(n)["height"] > height for n in ids), "all four recovered signer journals", 45)
    reopened = {n: journal(n) for n in interrupted}
    if any(reopened[n]["witness"] != locked[n]["witness"] for n in interrupted):
        raise ValueError("operator restarted on a replacement witness")
    (out / "grade-recovery.json").write_text(
        json.dumps(
            dict(
                genesis=genesis,
                height=height,
                hash=block,
                child=child,
                pending=commits,
                heldSeconds=held,
                independentlyChecked=len(ids),
                restartedOperators=list(interrupted),
                stopped=stopped,
                restarted={n: process(n) for n in interrupted},
                journalsBefore=locked,
                journalsAfter=reopened,
                cause="controlled cold outage of 2 of 4 operators",
            ),
            indent=2,
        )
        + "\n"
    )
    print("same chain recovered at", height + 1, flush=True)


def record_final_grades(out):
    """Bind each reveal and its post-state to the observed outage and its original genesis."""
    record = json.loads((out / "grade-recovery.json").read_bytes())
    commands = json.loads((out / "commands.json").read_bytes())
    if commands["genesis"] != record["genesis"] or commands["verifiedBySdkNodes"] != 4:
        raise ValueError("grade receipts must come from the four recovered databases")
    rows = commands["commands"]
    first, second = rows["reveal-first"], rows["reveal-corrected"]
    pending = record["pending"]
    if (
        pending != rows["commit-after-failure"]["state"]
        or len(pending) != 2
        or first["state"]["queue"] != pending[1:]
        or second["state"] != []
        or first["txId"] == second["txId"]
        or not record["height"] < first["height"] < second["height"]
    ):
        raise ValueError("the original two commitments were not consumed in order")
    wrong = rows["reveal-bad-second"]
    if (
        wrong["before"] != wrong["after"]
        or wrong["before"] != pending[1:]
        or wrong["nonceDelta"]
        or wrong["feeGrains"]
    ):
        raise ValueError("the incorrect reveal changed the outstanding commitment")
    record.update(
        runtime=commands["runtime"],
        quorum=commands["quorum"],
        wasmSha256=commands["wasmSha256"],
        rpcCertificateSha256=commands["certificateSha256"],
        commits=[rows["commit-first"], rows["commit-after-failure"]],
        reveals=[first, second],
        wrongReveal=wrong,
    )
    (out / "final-grade-recovery.json").write_text(json.dumps(record, indent=2) + "\n")


def verify_recovered_history(work, confirmations, image):
    """Replay the retained public headers with the offline native wallet at each checkpoint."""
    import sqlite3
    import subprocess
    from contextlib import closing
    from record_release import unpack_header

    history = bytearray()
    verified = []
    archive = (work / "operator-mesh/state-v0/blocks.sqlite").resolve()
    with closing(sqlite3.connect(archive.as_uri() + "?mode=ro", uri=True)) as db:
        archived = db.execute(
            "SELECT f.height, c.data, f.certificate FROM final f JOIN candidates c ON c.hash=f.hash "
            "WHERE f.height<=? ORDER BY f.height",
            (max(confirmations),),
        )
        for height, candidate, certificate in archived:
            header, _ = unpack_header(json.loads(candidate)["header"])
            history.extend(
                json.dumps(
                    {"header": header, "certificate": json.loads(certificate)}, separators=(",", ":")
                ).encode()
                + b"\n"
            )
            if height in confirmations:
                proof = subprocess.run(
                    [
                        "docker",
                        "run",
                        "-i",
                        "--rm",
                        "--network",
                        "none",
                        "--pull=never",
                        "--read-only",
                        "--cap-drop",
                        "ALL",
                        "-v",
                        f"{work.resolve() / 'anchor.json'}:/anchor.json:ro",
                        image,
                        "silt-wallet",
                        "verify-scp-history",
                        "/anchor.json",
                        str(height),
                    ],
                    input=history,
                    capture_output=True,
                    check=False,
                    timeout=45,
                )
                if proof.returncode:
                    raise ValueError(
                        "native wallet rejected retained history: " + proof.stderr.decode().strip()[:800]
                    )
                result = json.loads(proof.stdout)
                if result["block"] != confirmations[height] or result["headersChecked"] != height - 400000:
                    raise ValueError("native wallet disagrees with the recovered SDK history")
                verified.append(result)
    if len(verified) != len(confirmations):
        raise ValueError("retained history is missing a checkpoint")
    return verified
