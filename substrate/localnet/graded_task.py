"""An example subnet's off-chain assignment, worker and grader. Weights go on chain."""

import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys


SIGNER = Path(__file__).with_name("graded_task_signer.mjs")
ACTOR = {"task": "owner", "submission": "miner", "grade": "validator"}


def _digest(value):
    data = json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()
    return hashlib.sha384(data).hexdigest()


def _record(kind, **fields):
    body = {"kind": kind, **fields}
    return {**body, "digest": _digest(body)}


def _check_record(record, kind):
    if not isinstance(record, dict) or record.get("kind") != kind:
        raise ValueError(f"expected {kind} artifact")
    body = {key: value for key, value in record.items() if key != "digest"}
    if record.get("digest") != _digest(body):
        raise ValueError(f"{kind} digest mismatch")


def _hash32(value, *, prefix=False):
    if isinstance(value, str) and prefix:
        value = value.removeprefix("0x")
    if not isinstance(value, str) or not re.fullmatch("[a-f0-9]{64}", value):
        raise ValueError("expected a lowercase 32-byte hex identifier")
    return value


def publish_task(genesis, subnet, owner, anchor_height, anchor_hash, *, epoch_end=None):
    """The owner publishes four reproducible signed-integer addition problems."""
    if not isinstance(subnet, str) or not re.fullmatch("[A-Z0-9]{1,12}", subnet):
        raise ValueError("invalid subnet ticker")
    if type(anchor_height) is not int or anchor_height < 0:
        raise ValueError("invalid anchor height")
    if epoch_end is not None and (type(epoch_end) is not int or epoch_end <= anchor_height):
        raise ValueError("epoch end must follow the anchor")
    context = dict(genesis=_hash32(genesis, prefix=True), subnet=subnet, owner=_hash32(owner),
                   anchor_height=anchor_height, anchor_hash=_hash32(anchor_hash, prefix=True),
                   epoch_end=epoch_end)
    seed = bytes.fromhex(_digest(context))
    cases = []
    for row in range(4):
        values = [1 + value % 9 for value in seed[3 * row:3 * row + 3]]
        if row > 0:
            values[row - 1] *= -1
        cases.append(values)
    return _record("task", **context, instruction="Add the three integers in each row. One point per correct sum.", cases=cases)


def _check_task(task):
    _check_record(task, "task")
    expected = publish_task(task["genesis"], task["subnet"], task["owner"],
                            task["anchor_height"], task["anchor_hash"], epoch_end=task["epoch_end"])
    if expected["digest"] != task["digest"]:
        raise ValueError("assignment does not match its published rules")


def solve_task(task, miner, strategy="exact"):
    _check_task(task)
    if strategy not in ("exact", "positive-only"):
        raise ValueError("unknown worker strategy")
    answers = []
    for row in task["cases"]:
        total = 0
        for term in row:
            if strategy == "exact" or term > 0:
                total += term
        answers.append(total)
    return _record("submission", task=task["digest"], miner=_hash32(miner), answers=answers)


def grade_task(task, submissions, validator, *, expected_miners=None):
    """Recompute answers without knowing which solver each miner ran."""
    _check_task(task)
    expected = [sum(row) for row in task["cases"]]
    scores = {}
    for submission in submissions:
        _check_record(submission, "submission")
        miner = _hash32(submission["miner"])
        if miner in scores or submission["task"] != task["digest"]:
            raise ValueError("duplicate miner or submission for another task")
        answers = submission["answers"]
        if (not isinstance(answers, list) or len(answers) != len(expected)
                or any(type(answer) is not int for answer in answers)):
            raise ValueError("expected one integer answer per case")
        checks = [answer == truth for answer, truth in zip(answers, expected)]
        scores[miner] = dict(submission=submission["digest"], correct=sum(checks),
                             total=len(checks), checks=checks)
    if not scores or (expected_miners is not None and set(scores) != set(expected_miners)):
        raise ValueError("submissions do not match the miner roster")
    return _record("grade", task=task["digest"], validator=_hash32(validator),
                   expected=expected, scores=scores,
                   weights={miner: row["correct"] for miner, row in scores.items()})


def _signature_tool(command, record, expected, *args, signature=None):
    if not isinstance(record, dict) or record.get("kind") not in ACTOR:
        raise ValueError("unknown artifact kind")
    kind = record["kind"]
    _check_record(record, kind)
    if record[ACTOR[kind]] != _hash32(expected):
        raise ValueError("artifact does not name the expected signer")
    result = subprocess.run(["node", SIGNER, command, *args], text=True, capture_output=True,
                            input=json.dumps(dict(artifact=record, expected=expected, signature=signature)),
                            timeout=10)
    if result.returncode:
        raise ValueError(f"artifact authentication failed: {result.stderr.strip()}")
    return json.loads(result.stdout)


def sign_artifact(artifact, key_path):
    return _signature_tool("sign", artifact, artifact[ACTOR[artifact["kind"]]], key_path)


def verify_artifact(artifact, signature, expected_account):
    return _signature_tool("verify", artifact, expected_account, signature=signature)


def _participant(command, key_path, request):
    task = request["task"]["artifact"]
    verify_artifact(task, request["task"]["proof"], request["owner"])
    account = request["account"]
    if command == "miner":
        artifact = solve_task(task, account, request["strategy"])
    elif command == "validator":
        miners = set(request["expected_miners"])
        answers = []
        for entry in request["submissions"]:
            answer = entry["artifact"]
            if answer["miner"] not in miners:
                raise ValueError("submission from a miner outside the roster")
            verify_artifact(answer, entry["proof"], answer["miner"])
            answers.append(answer)
        artifact = grade_task(task, answers, account, expected_miners=miners)
    else:
        raise ValueError("expected miner or validator")
    return {"artifact": artifact, "proof": sign_artifact(artifact, key_path)}


def _run_participant(command, key_path, request):
    # Each process receives its own key path and only public work from other roles.
    result = subprocess.run([sys.executable, __file__, command, key_path], text=True,
                            capture_output=True, input=json.dumps(request), timeout=30)
    if result.returncode:
        raise ValueError(f"{command} failed: {result.stderr.strip()}")
    entry = json.loads(result.stdout)
    verify_artifact(entry["artifact"], entry["proof"], request["account"])
    return entry


def run_miner(task_entry, owner, miner, key_path, strategy="exact"):
    return _run_participant("miner", key_path, dict(task=task_entry, owner=owner,
                                                    account=miner, strategy=strategy))


def run_validator(task_entry, owner, submission_entries, expected_miners, validator, key_path):
    return _run_participant("validator", key_path, dict(task=task_entry, owner=owner,
                            account=validator, submissions=list(submission_entries),
                            expected_miners=list(expected_miners)))


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("Usage: python3 graded_task.py miner|validator LOCAL_KEY < request.json")
    try:
        print(json.dumps(_participant(sys.argv[1], sys.argv[2], json.load(sys.stdin))))
    except (KeyError, TypeError, ValueError, OSError, subprocess.TimeoutExpired) as error:
        sys.exit(str(error))
