"""Submit authenticated VECTOR grades and locate their finalized on-chain settlement."""
from concurrent.futures import ThreadPoolExecutor

from personal_rehearsal import wait_for
from sdk_wallet import require

TICKER = "VECTOR"
VALIDATORS = ("validator-a", "validator-b")
BLOCK_REWARD = 250_000_000


def parallel(roles, fn):
    with ThreadPoolExecutor(max_workers=len(roles)) as pool:
        return dict(zip(roles, pool.map(fn, roles)))


def grade_window(chain, roles, keys, strategies, window, epoch, query, label, *, graders=VALIDATORS):
    """Each grading validator checks the signed answers and publishes its own row."""
    from graded_task import publish_task, run_miner, run_validator, sign_artifact, verify_artifact

    height, anchor, deadline, members = window
    owner_id = roles["owner"]["account"]
    artifact = publish_task(chain.genesis, TICKER, owner_id, height, anchor, epoch_end=deadline)
    task = {"artifact": artifact, "proof": sign_artifact(artifact, keys["owner"])}
    verify_artifact(artifact, task["proof"], owner_id)
    submissions = parallel(strategies, lambda m: run_miner(
        task, owner_id, roles[m]["account"], keys[m], strategies[m]))
    miner_keys = [roles[m]["account"] for m in strategies]
    grades = parallel(graders, lambda v: run_validator(
        task, owner_id, list(submissions.values()), miner_keys, roles[v]["account"], keys[v]))
    for role, entry in {**submissions, **grades}.items():
        verify_artifact(entry["artifact"], entry["proof"], roles[role]["account"])

    def submit_grade(role):
        weights = grades[role]["artifact"]["weights"]
        expected = {roles[m]["account"]: 4 if strategy == "exact" else 1 for m, strategy in strategies.items()}
        require(weights == expected, "runners or grader produced unexpected scores")
        row = sorted([members[m][0], w] for m, w in weights.items())
        submitted = epoch(f"{label} {role}", role, "SetWeights", weights=row)
        require(height < submitted["height"] < deadline, "grades not included before the task epoch ended")
        val_uid = members[roles[role]["account"]][0]
        stored = query("SubnetEpoch", submitted["block"])["members"][val_uid]
        require(stored["updated"] == submitted["height"] and
                stored["weights"] == [[uid, (w * 65535 + 2) // 4] for uid, w in row],
                "on-chain normalized scores differ from signed, recomputed grades")
        return dict(uid=val_uid, submitted=row, normalized=stored["weights"])

    return task, submissions, grades, parallel(graders, submit_grade)


def settled_epoch(chain, query, deadline):
    def target_epoch():
        _, block = chain.head()
        latest = query("SubnetEpoch", block)["last"]
        if latest and latest["through"] >= deadline:
            require(latest["through"] == deadline, "missed target epoch")
            return block, latest
        return None

    block, last = wait_for(target_epoch, bool, f"finalized VECTOR payout through {deadline}")
    while True:
        header = chain.call("chain_getHeader", block)
        parent = header["parentHash"]
        prior = query("SubnetEpoch", parent)["last"]
        if prior is None or prior["through"] != deadline:
            break
        block = parent
    require(chain.call("chain_getBlockHash", int(header["number"], 16)) == block,
            "epoch settlement is not canonical")
    return block, parent, header, last
