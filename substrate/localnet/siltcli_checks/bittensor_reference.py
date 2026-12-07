"""Rehearse upstream owner activation, miner service and validator grading using btcli 11.0.1."""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
from urllib.error import URLError
from urllib.request import Request, urlopen

IMAGE = "ghcr.io/raofoundation/subtensor-localnet@sha256:032c66092638d1126e443fea01b96dc5eb494eef4ea19fb769170d65fee4e16b"

# The command runner and upstream wallet package can reside in separate Python environments.
SDK = """
import json, sys
from bittensor import Subtensor
from bittensor.sp_core import Keypair
from bittensor.wallet import Wallet
verb, *args = sys.argv[1:]
if verb == "wallet":
    path, name, cold, hot = args
    wallet = Wallet(name, path=path)
    coldkey = Keypair.create_from_uri("//" + cold)
    hotkey = Keypair.create_from_uri("//" + hot)
    wallet.coldkey_file.set_keypair(coldkey, encrypt=False)
    wallet._set_coldkeypub(coldkey, False)
    wallet.hotkey_file.set_keypair(hotkey, encrypt=False)
    wallet._set_hotkeypub(hotkey, False)
    print(json.dumps([coldkey.ss58_address, hotkey.ss58_address]))
else:
    endpoint, storage, params, height = args
    chain = Subtensor(endpoint, fallback_endpoints=[])
    print(json.dumps(chain.query(("SubtensorModule", storage), json.loads(params), block=json.loads(height))))
"""


def command(*args):
    result = subprocess.run(list(map(str, args)), capture_output=True, text=True, timeout=120)
    if result.returncode:
        raise RuntimeError(f"{args[0]} {args[1]}: {result.stderr} {result.stdout}")
    return result.stdout.strip()


def wait_until(read, ready, label, timeout=180):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = read()
        if ready(value):
            return value
        time.sleep(0.6)
    raise RuntimeError(f"timed out waiting for {label}")


@contextmanager
def official_node(label, *, cached=False):
    bridge = command("docker", "network", "create", label)
    try:
        node = command("docker", "run", "--rm", "-d", *(["--pull=never"] if cached else []), "--network", bridge, "--name", label,
                       "-p", "127.0.0.1::9945", IMAGE)
        try:
            yield command("docker", "port", node, "9945/tcp").rsplit(":", 1)[1]
        finally:
            # A --rm test container can already have exited when Docker is
            # resource-constrained. Preserve the original test failure.
            stopped = subprocess.run(["docker", "stop", node], capture_output=True, text=True, timeout=120)
            if stopped.returncode and "No such container" not in stopped.stderr:
                raise RuntimeError(stopped.stderr)
    finally:
        command("docker", "network", "rm", bridge)


def exercise(btcli, sdk, wallets, port, registration_attempts=4, payout=False, bootstrap_only=False):
    import pexpect

    http = "http://127.0.0.1:" + port
    ws = "ws://127.0.0.1:" + port
    base = ["--network", ws, "--fallback-endpoints", "none", "--archive-endpoints", "none",
            "--wallet-path", str(wallets)]

    def rpc(method, *params):
        req = Request(http, json.dumps(dict(id=1, jsonrpc="2.0", method=method, params=params)).encode(),
                      {"Content-Type": "application/json"})
        with urlopen(req, timeout=5) as response:
            return json.load(response)["result"]

    def height():
        try:
            return int(rpc("chain_getHeader")["number"], 16)
        except (URLError, OSError, TypeError, KeyError):
            return 0

    def read(storage, *params, at=None):
        for attempt in range(4):
            try:
                raw = command(sdk, "-c", SDK, "query", ws, storage, json.dumps(params), json.dumps(at))
                return json.loads(raw)
            except RuntimeError as error:
                # The dev nodes may briefly drop a WebSocket when a shield rotates.
                # Reads are idempotent. Preserve the original error for nontransport failures.
                if attempt == 3 or "MaxRetriesExceeded" not in str(error):
                    raise
                time.sleep(1)

    def wallet(name, cold, hot):
        return json.loads(command(sdk, "-c", SDK, "wallet", wallets, name, cold, hot))

    def prompt(words, approve):
        env = {k: v for k, v in os.environ.items() if not k.startswith("BT_")}
        for attempt in range(4):
            with pexpect.spawn(btcli, [*words, *base], env={**env, "NO_COLOR": "1"}, encoding="utf8", timeout=90) as child:
                try:
                    child.expect(r"wallet \[.*?\]:")
                    child.sendline("owner")
                    child.expect(r"\[y/n\].*?:")
                except pexpect.EOF:
                    if attempt == 3 or "MaxRetriesExceeded" not in child.before:
                        raise
                    # The wallet has yet to receive authorization to sign. A
                    # fresh invocation cannot duplicate an earlier approval.
                    time.sleep(1)
                    continue
                preview = child.before.strip()
                child.sendline("y" if approve else "")
                child.expect(pexpect.EOF)
                result = child.before
            if approve:
                assert child.exitstatus == 0, result
            return preview, result

    def machine(who, *words):
        # The official fast localnet's shielded calls have short mortal eras.
        # Retry explicit extrinsic rejections only. Never repeat an ambiguous success.
        for attempt in range(10):
            if words[:2] in (("subnet", "register"), ("stake", "add")):
                def gap():
                    return height() - int(rpc("chain_getHeader", rpc("chain_getFinalizedHead"))["number"], 16)
                # The eight-block mortal era is anchored at finality but the
                # reference node may never show a gap of three. Let upstream
                # validate the extrinsic after a bounded best-effort wait.
                deadline = time.monotonic() + 14
                while time.monotonic() < deadline and gap() > 3:
                    time.sleep(0.07)
            try:
                result = json.loads(command(btcli, *words, *base, "--wallet", who, "--json", "--yes"))
            except RuntimeError as error:
                reason = str(error).lower()
                if attempt == 9 or not any(term in reason for term in
                                           ("bad signature", "ancient birth block", "extrinsic invalid: {'invalid': none}")):
                    raise
                time.sleep(2)
                continue
            assert result["success"], result
            return result

    def enroll_participants():
        participants = {}
        for uid, role in enumerate(("miner", "validator"), 1):
            print("Registering", role, flush=True)
            cold, hot = wallet(role, "Alice//Silt" + role.title() + "Cold", "Alice//Silt" + role.title() + "Hot")
            funding = machine("owner", "wallet", "transfer", "--dest", cold, "--amount", "100")
            quote = json.loads(command(btcli, "subnet", "burn-cost", netuid, *base, "--json"))
            assert read("Uids", netuid, hot) is None
            attempts = []
            for attempt in range(registration_attempts):
                registered_key = machine(role, "subnet", "register", "--netuid", netuid)
                shielded = (registered_key.get("data") or {}).get("shielded", False)
                print("Registration receipt", role, registered_key["extrinsic_id"], "shielded", shielded, flush=True)
                # btcli can report outer shield inclusion even when the eight-block
                # inner signature expires. Require state proof, including for retries.
                outer = int(registered_key["extrinsic_id"].split("-")[0])
                while True:
                    finalized = int(rpc("chain_getHeader", rpc("chain_getFinalizedHead"))["number"], 16)
                    enrolled = read("Uids", netuid, hot, at=finalized)
                    if enrolled is not None or finalized >= outer + 32:
                        break
                    time.sleep(0.4)
                attempts.append(dict(receipt=registered_key, checkedAt=finalized, enrolledUid=enrolled))
                if enrolled is not None:
                    assert enrolled == uid, enrolled
                    break
                assert shielded, attempts
            else:
                raise RuntimeError(f"upstream reported shield inclusion but no finalized UID: {attempts}")
            assert read("Keys", netuid, uid) == hot
            participants[role] = dict(uid=uid, cold=cold, hot=hot, funding=funding,
                                      registration=registered_key, registrationQuote=quote, registrationAttempts=attempts)

        return participants

    # The local governance and all participant keys are public development identities.
    wait_until(height, lambda value: value >= 75, "testnet block 75")
    owner, owner_hot = wallet("owner", "Alice", "Charlie")
    print("Checking owner registration and activation", flush=True)
    original_count = read("TotalNetworks")
    prompt(["subnet", "create"], False)
    assert read("TotalNetworks") == original_count
    create, output = prompt(["subnet", "create"], True)
    netuid = int(re.search(r"subnet (\d+) registered", output)[1])
    registered = int(re.search(r"registered block\s+(\d+)", output)[1])
    assert read("Keys", netuid, 0) == read("SubnetOwnerHotkey", netuid) == owner_hot
    schedule = json.loads(command(btcli, "sudo", "check-start", "--netuid", netuid, *base, "--json"))
    assert schedule["registered_at"] == registered and read("FirstEmissionBlockNumber", netuid) is None
    if bootstrap_only:
        from bittensor_bootstrap import snapshot
        participants = enroll_participants()
        actors = {"owner": dict(uid=0, hot=owner_hot, cold=owner), **participants}
        last_enrollment = max(p["registrationAttempts"][-1]["checkedAt"] for p in participants.values())
        registered_snapshot = snapshot(rpc, read, netuid, actors, last_enrollment)
        assert registered_snapshot["firstEmissionBlock"] is None
        assert all(role["stake"] == 0 and not role["weights"] for role in registered_snapshot["roles"].values())
    start = ["sudo", "start", "--netuid", str(netuid)]
    prompt(start, False)
    assert read("FirstEmissionBlockNumber", netuid) is None
    activation, _ = prompt(start, True)
    first = read("FirstEmissionBlockNumber", netuid)
    wait_until(height, lambda n: n >= first, "first earning block")
    states = {h: {name: read(name, netuid, at=h) for name in
                  ("SubtokenEnabled", "FirstEmissionBlockNumber", "SubnetAlphaOut")}
              for h in (first - 2, first - 1, first)}
    assert states[first - 2]["FirstEmissionBlockNumber"] is None
    assert states[first - 1]["FirstEmissionBlockNumber"] == first and states[first - 1]["SubnetAlphaOut"] == 0
    assert states[first]["SubnetAlphaOut"] > 0
    payments = {}
    def finalized_height():
        return int(rpc("chain_getHeader", rpc("chain_getFinalizedHead"))["number"], 16)
    if bootstrap_only:
        from bittensor_bootstrap import first_owner_settlement
        return first_owner_settlement(rpc, read, netuid, actors, registered, first, finalized_height,
                                      registered_snapshot, command(btcli, "--version"), schedule, states)
    if payout:
        from bittensor_payout import first_increase
        def paid(role, hot, cold, start):
            payments[role] = wait_until(
                lambda: first_increase(rpc, netuid, hot, cold, start, finalized_height())
                if finalized_height() > start else None, bool, role + " payout", 600)
        paid("owner", owner_hot, owner, first - 1)
    participants = enroll_participants()

    miner = participants["miner"]
    miner["served"] = machine("miner", "axon", "set", "--netuid", netuid, "--ip", "192.0.2.24", "--port", 8091)
    miner["endpoint"] = read("Axons", netuid, miner["hot"])
    assert miner["endpoint"]["port"] == 8091
    validator = participants["validator"]
    validator["stake"] = machine("validator", "stake", "add", "--netuid", netuid, "--amount-tao", "1")
    if payout:
        # The first positive validator position is its own purchase. Exclude
        # that principal from dividends, including a deferred shield execution.
        from bittensor_payout import first_increase
        deposit = wait_until(lambda: first_increase(rpc, netuid, validator["hot"], validator["cold"],
                    validator["registrationAttempts"][-1]["checkedAt"], finalized_height()), bool, "funded stake", 180)
        payments["validatorDeposit"] = deposit
    rate = read("WeightsSetRateLimit", netuid)
    last = read("LastUpdate", netuid)[2]
    print("Waiting for validator permit and weight cooldown", flush=True)
    h, permits = wait_until(lambda: (height(), read("ValidatorPermit", netuid)),
                            lambda state: state[0] >= last + rate and len(state[1]) > 2 and state[1][2],
                            "validator permit and weight cooldown", 360)
    result = machine("validator", "weights", "set", "--netuid", netuid, "--uids", "1", "--weights", "1")
    print("Waiting for the validator row to reveal", flush=True)
    row = wait_until(lambda: read("Weights", netuid, 2), lambda r: r == [[1, 65535]], "revealed weights", 720)
    validator.update(weightsSetRateLimit=rate, lastUpdate=last, permitObservedAt=h, permitAtSubmission=permits,
                     weightsSubmitted=result, permitAfterReveal=read("ValidatorPermit", netuid), weightsAfterReveal=row)
    if payout:
        paid("miner", miner["hot"], miner["cold"], int(miner["registration"]["extrinsic_id"].split("-")[0]) - 1)
        paid("validator", validator["hot"], validator["cold"], deposit["after"]["height"])
        # Inclusion of a sealed weight and its public visibility can occur at
        # different heights. Only one weight is submitted in this rehearsal.
        uid = validator["uid"]
        lo = validator["registrationAttempts"][-1]["checkedAt"]
        hi = wait_until(finalized_height, lambda n: read("Weights", netuid, uid, at=n) == row,
                        "finalized revealed grade")
        assert read("Weights", netuid, uid, at=lo) == []
        while hi - lo > 1:
            mid = (hi + lo) // 2
            if read("Weights", netuid, uid, at=mid) == row:
                hi = mid
            else:
                lo = mid
        first_payment = payments["miner"]["after"]
        payments["gradeAtFirstMinerCredit"] = {
            "submittedAt": int(result["extrinsic_id"].split("-")[0]),
            "rowFirstVisibleAt": hi, "rowFirstVisibleBlock": rpc("chain_getBlockHash", hi),
            "atParent": read("Weights", netuid, uid, at=first_payment["height"] - 1),
            "atPayment": read("Weights", netuid, uid, at=first_payment["height"]),
            "payoutBlock": first_payment["block"],
        }

    miner["reset"] = machine("miner", "axon", "reset", "--netuid", netuid)
    miner["endpointAfterReset"] = read("Axons", netuid, miner["hot"])
    assert all(miner["endpointAfterReset"][k] == v for k, v in (("ip", 0), ("port", 1), ("protocol", 4)))
    finalized = rpc("chain_getFinalizedHead")
    chain = dict(genesis=rpc("chain_getBlockHash", 0), finalized=finalized,
                 specVersion=rpc("state_getRuntimeVersion", finalized)["specVersion"],
                 runtimeCodeHash=rpc("state_getStorageHash", "0x3a636f6465", finalized))
    return dict(chain=chain, cli=command(btcli, "--version"), image=IMAGE,
                netuid=netuid, registered=registered, start=first - 1,
                first=first, schedule=schedule, states=states, participants=participants, **({"payouts": payments} if payout else {}), isolatedDockerBridge=True,
                createCancelledNoNewSubnet=True, startCancelledStillInactive=True, uidZero=owner_hot, owner=owner,
                registrationPrompt=create, activationPrompt=activation)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--btcli", default="btcli")
    parser.add_argument("--sdk-python", default=sys.executable, help="Python with the matching Bittensor SDK")
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--registration-attempts", type=int, default=4,
                        help="maximum shielded attempts per participant after each previous attempt expires")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--bootstrap-only", action="store_true", help="enroll both participants before activation and measure the first owner credit")
    mode.add_argument("--payout", action="store_true", help="require actual balance credits for all three roles")
    args = parser.parse_args()
    if args.registration_attempts < 1:
        parser.error("--registration-attempts must be positive")
    assert command(args.btcli, "--version") == "11.0.1", "this prompt test targets the published btcli 11.0.1"
    with tempfile.TemporaryDirectory(prefix="silt-bt-reference-") as tmp:
        with official_node(Path(tmp).name) as test_port:
            report = exercise(args.btcli, args.sdk_python, Path(tmp) / "wallets", test_port, args.registration_attempts, args.payout, args.bootstrap_only)
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    print(f"Reference owner, miner and validator passed. {args.output}")
