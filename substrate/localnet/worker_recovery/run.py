"""Kill and restore Stocktensor workers on v37 or the exact private v38 fee candidate.

Use a fresh private launcher and wallet home. Build the worker from this checkout
with substrate/localnet/build_stocktensor_worker.sh. The runner verifies the SDK and grader file
hashes inside the selected image before enrolling its temporary worker gateway.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
import sqlite3
import ssl
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from private_worker_payout import ASSET, ROOT, V38_CODE, cli, connect, finalized, save, settle, setup
from sdk_docker import docker, wait
from sdk_private_peer_tls import credentials
from sdk_wallet import local, require
from silt_axon import miner_gateway_config
from silt_subtensor import SiltSubtensor
from silt_work import _request_id
from stocktensor_pq import IMAGE, _json, _ro, _transport_controls, attest_grade, wait_to_publish, verify_archive
from worker_certificates.run import POST
from worker_recovery.delivery import crash_delivery, confirm_delivery

CODE = "0xef402870d8e93f291b1eb17d3d31512c64fd40f80075fe2bf7046fd2f3a99638"
V38_SHA = "2f0c276544e8eb59f727e37f9660a27daa6f7f2a667a55ce0c1ee2926c5af98e"


def activate_candidate(chain, meta, wasm, home):
    from private_fee_upgrade import enact
    require(hashlib.sha256(wasm.read_bytes()).hexdigest() == V38_SHA and meta["private_fee_candidate"] == V38_CODE,
            "the private launcher must precommit the pinned v38 fee candidate")
    checkpoint = home / "worker-upgrade.json"
    if checkpoint.is_file():
        report = json.loads(checkpoint.read_bytes())
        require(report["genesis"] == chain.genesis, "worker upgrade checkpoint belongs to another genesis")
    else:
        original = chain.head()[1]
        require(chain.call("state_getStorageHash", "0x3a636f6465", original) == CODE, "expected shipped v37 parent")
        report = dict(genesis=chain.genesis, runtimeCode=CODE, originalBlock=original)
        save(checkpoint, report)
    fixture = SimpleNamespace(chain=chain, meta=meta, report=report, checkpoint=checkpoint)
    enact(fixture, wasm.resolve(), report["originalBlock"], None)
    return report["upgrade"]


def digest(value):
    return hashlib.sha256(_json(value)).hexdigest()


def rows(database, stmt, *args):
    with closing(sqlite3.connect(database)) as db:
        return db.execute(stmt, args).fetchall()


def copy_database(source, target):
    with closing(sqlite3.connect(source)) as src, closing(sqlite3.connect(target)) as dst:
        src.backup(dst)


def logs(name):
    result = subprocess.run(["docker", "logs", "--tail", "20", name], capture_output=True, text=True, check=True)
    return result.stderr + result.stdout


def run(args, stack, temp):
    network, home, wallet = args.network.resolve(), args.home.resolve(), args.wallet.resolve()
    home.mkdir(parents=True, exist_ok=True, mode=0o700)
    meta, chain = connect(network, wallet)
    require(meta["ready"] and meta["transport"] == "pq-tls-v1" and meta["chain_id"].startswith("silt_private_")
            and meta["endpoint"].startswith("https://127.0.0.1:"), "isolated private launcher required")
    upgrade = activate_candidate(chain, meta, args.private_fee_v38, home) if args.private_fee_v38 else None
    version, code = (38, V38_CODE) if upgrade else (37, CODE)
    _, at = chain.head()
    require(chain.call("state_getRuntimeVersion", at)["specVersion"] == version and
            chain.call("state_getStorageHash", "0x3a636f6465", at) == code, "wrong private runtime")
    participants = setup(network, home, chain)
    sdk = SiltSubtensor(meta["endpoint"], meta["genesis"], wallet_bin=str(wallet))
    num = participants["netuid"]
    tag = "silt-work-recovery-" + secrets.token_hex(5)
    image = docker("image", "inspect", "--format", "{{.Id}}", args.image)
    modules = ["substrate/clients/silt_work.py", "substrate/localnet/stocktensor_pq_worker.py",
               "substrate/localnet/stocktensor_grade_outbox.py"]
    if upgrade:
        modules.extend(["substrate/clients/sdk_wallet.py", "substrate/clients/silt_subtensor.py"])
    expected = [hashlib.sha256((ROOT / path).read_bytes()).hexdigest() for path in modules]
    names = [Path(path).stem for path in modules]
    installed = json.loads(docker("run", "--rm", "--pull=never", "--network", "none", "--entrypoint", "python", image, "-c",
        "import hashlib,importlib,json,pathlib,sys;print(json.dumps([hashlib.sha256(pathlib.Path(importlib.import_module(n).__file__).read_bytes()).hexdigest() for n in sys.argv[1:]]))", *names))
    require(expected == installed, "rebuild the worker image with the checked-in WorkChannel and grader")
    scope = dict(genesis=chain.genesis, netuid=num, asset=ASSET, miner=participants["hot"]["miner"],
                 validator=participants["hot"]["validator"], graderUid=2, minerUid=1, rpc=meta["docker_endpoint"])
    config = temp / "config"
    config.mkdir()
    save(config / "scope.json", scope)
    receipt = dict(genesis=chain.genesis, runtime=version, runtimeCode=code, workerImage=image, netuid=num,
                   enrolled=dict(miner=scope["miner"], validator=scope["validator"]), sources=dict(zip(modules, expected)))
    if upgrade:
        registration = participants["operations"]["registerSubnet"]
        parent = chain.call("chain_getHeader", registration["block"])["parentHash"]
        require(registration["height"] > upgrade["applied"]["height"] and
                chain.call("state_getStorageHash", "0x3a636f6465", parent) == code,
                "Stocktensor registration must begin after the candidate activates")
        receipt.update(upgrade=upgrade, registration=participants["operations"],
                       nodeImage=meta["image"], gatewayImage=meta["transport_image"],
                       runtimeBeforeRegistration={"height": registration["height"] - 1, "block": parent},
                       deliverySourceSha256=hashlib.sha256((HERE.parent/"stocktensor_grade_delivery.py").read_bytes()).hexdigest())
    docker("network", "create", "--internal", tag)
    stack.callback(docker, "network", "rm", tag)
    gateways, data, links, keydir, backup, generation = {}, {}, {}, {}, {}, {}
    for role in ("miner", "validator"):
        data[role], links[role], keydir[role], backup[role] = (temp / (role + "-" + s) for s in ("state", "tls", "key", "backup"))
        for path in (data[role], links[role], keydir[role]):
            path.mkdir(mode=0o700)
        (data[role] / "journal").mkdir()
        shutil.copyfile(home / ("wallets/accounts/" + role + "/hotkeys/default/wallet.key"), backup[role])
        shutil.copyfile(backup[role], keydir[role] / "active.key")
        host = "miner.test" if role == "miner" else "grader.test"
        (links[role] / "identity.pem").write_bytes(credentials(temp, host))
        generation[role] = 0
    shutil.copyfile(temp / "miner.test-ca.pem", links["validator"] / "peer-ca.pem")
    shutil.copyfile(temp / "grader.test-ca.pem", links["miner"] / "peer-ca.pem")
    der = ssl.PEM_cert_to_DER_cert((temp / "miner.test-ca.pem").read_text())

    def gateway(role, cfg):
        name = tag + "-" + role
        (links[role] / "gateway.cfg").write_text(cfg)
        docker("run", "-d", "--pull=never", "--read-only", "--cap-drop", "ALL", "--security-opt", "no-new-privileges",
               "--network", tag, "--name", name, *_ro(links[role], "/link"), meta["transport_image"],
               "haproxy", "-db", "-f", "/link/gateway.cfg")
        stack.callback(docker, "rm", "-f", name)
        docker("network", "connect", meta["docker_network"], name)
        gateways[role] = name

    gateway("miner", miner_gateway_config())
    ip = json.loads(docker("inspect", gateways["miner"]))[0]["NetworkSettings"]["Networks"][tag]["IPAddress"]
    wait_to_publish(chain, ASSET, scope["miner"])
    announced = sdk.serve_axon(num, SimpleNamespace(external_ip=ip, external_port=8443), wallet=backup["miner"],
                               version=0, protocol=4, tls_name="miner.test", ca_der=der)
    require(announced.success and announced.receipt["finalized"], "axon publication did not finalize")
    receipt["axon"] = finalized(announced.receipt)
    gateway("validator", sdk.axon_client_config(num, 1, tls_name="miner.test", ca_der=der))

    def app_opts(role, state=None):
        return ["--network", "container:" + gateways[role], "--read-only", "--cap-drop", "ALL", "--security-opt",
                "no-new-privileges", *_ro(config, "/config"), *_ro(keydir[role], "/keys"),
                *_ro(network / meta["rpc_certificate"], "/rpc.pem"), "-e", "SILT_RPC_CERT=/rpc.pem",
                *_ro(HERE / "application.py", "/test/application.py"),
                "--mount", f"type=bind,source={state or data[role]},target=/state", "--entrypoint", "python", image, "/test/application.py"]

    def start(role, state=None):
        generation[role] += 1
        name = f"{tag}-{role}-process-{generation[role]}"
        docker("run", "--pull=never", "-d", "--name", name, *app_opts(role, state), "mine" if role == "miner" else "grade")
        stack.callback(docker, "rm", "-f", name)
        return name

    def kill(name):
        docker("kill", "--signal", "KILL", name)
        require(docker("wait", name, timeout=12) == "137", "worker did not die from SIGKILL")

    def post(packet, task):
        return json.loads(docker("exec", "-i", gateways["validator"], "python3", "-c", POST,
                          input_text=json.dumps(dict(task=task, packet=packet)), timeout=85))

    def ready(name, task):
        def listen():
            require(docker("inspect", "--format", "{{.State.Running}}", name) == "true", "miner exited before listening")
            return post({}, task)["status"] == 401
        wait("real Stocktensor miner", listen, timeout=70)

    def model_calls():
        return len(list(data["miner"].glob("model-*")))

    def journal_state(role, packet, channel):
        rid = _request_id(packet["message"], channel.context)
        file = data[role] / ("jobs.sqlite" if role == "miner" else "delivery.sqlite")
        return rows(file, "SELECT result FROM work_jobs WHERE role=? AND id=?", role, rid)

    def healed_key(role):
        active = keydir[role] / "active.key"
        active.unlink()
        broken = start(role)
        require(docker("wait", broken, timeout=25) != "0", "missing work key started a worker")
        diagnostic = logs(broken).lower()
        require("no such file" in diagnostic or "not found" in diagnostic, "unexpected startup failure with missing key")
        shutil.copyfile(backup[role], active)
        require(local(wallet, "address", active)["account"] == scope[role], "restored different work identity")
        return dict(missingKeyRefused=True, restoredPublicAccount=scope[role])

    pool = stack.enter_context(ThreadPoolExecutor(4))
    task = json.loads((HERE.parent / "verified-v37-private-stocktensor-payout.json").read_bytes())["work"]["jobs"][0]["task"]
    ctl_file = data["validator"] / "delivery.sqlite"
    def opened():
        return sdk.work_channel(num, validator_uid=2, miner_uid=1, journal=ctl_file)
    grader = opened()
    miner = start("miner")
    ready(miner, task)
    receipt["transport"] = _transport_controls(gateways["miner"], gateways["validator"], ip)
    # Snapshot an empty replay database before the incident. Exercise it later in a non-serving copy.
    miner_snapshot = temp / "pre-claim.sqlite"
    copy_database(data["miner"] / "jobs.sqlite", miner_snapshot)

    def issue(scope_channel, task, key=None):
        return scope_channel.issue(key or backup["validator"], _json(task), lifetime=300)

    def hold(packet, task):
        (data["miner"] / "held").unlink(missing_ok=True)
        (data["miner"] / "hold").touch()
        future = pool.submit(post, packet, task)
        def arrived():
            if future.done():
                raise RuntimeError("request finished before the stop point " + str(future.result()))
            return (data["miner"] / "held").exists()
        wait("miner claimed the signed job", arrived, 40)
        return future

    p = issue(grader, task)
    before = model_calls()
    flight = hold(p, task)
    require(journal_state("miner", p, grader) == [(None,)], "missing durable miner claim")
    kill(miner)
    lost = flight.result(20)
    require(lost["status"] not in (200, 401), "unexpected response to the killed operation")
    (data["miner"] / "hold").unlink()
    restored = healed_key("miner")
    miner = start("miner")
    ready(miner, task)
    replays = [pool.submit(post, p, task) for _ in range(2)]
    statuses = [f.result(30)["status"] for f in replays]
    replay_time = int(time.time())
    require(statuses == [401, 401] and model_calls() == before + 1 and journal_state("miner", p, grader) == [(None,)]
            and journal_state("validator", p, grader) == [(None,)] and replay_time < p["message"]["expires"],
            "expired, replayed or credited the interrupted challenge")
    stale_copy = sdk.work_channel(num, validator_uid=2, miner_uid=1, journal=miner_snapshot)
    stale_copy.accept_job(p, _json(task))
    receipt["minerCrash"] = dict(challenge=p["message"]["challenge"], exit=137, inFlightResponse=lost,
                                 concurrentRetries=statuses, callbackInvocations=1, signedResult=False, graderAccepted=False,
                                 retriesAt=replay_time, expires=p["message"]["expires"],
                                 restoredIdentity=restored, staleJournalControl=dict(preClaimSnapshotAccepted=True, modelExecuted=False))
    fresh = issue(grader, task)
    answer = post(fresh, task)
    require(answer["status"] == 200 and fresh["message"]["challenge"] != p["message"]["challenge"], "fresh retry failed")
    body = answer["body"]
    futures = [pool.submit(docker, "run", "--rm", "--pull=never", "-i", *app_opts("validator"), "accept",
                           input_text=json.dumps(body), timeout=75) for _ in range(2)]
    wait("two separate grader processes are ready", lambda: len(list(data["validator"].glob("contender-*"))) == 2, 55)
    (data["validator"] / "release-contenders").touch()
    outcomes = [json.loads(f.result(60)) for f in futures]
    require(sum(o.get("accepted") == scope["miner"] for o in outcomes) == 1 and
            sum(o.get("refused") == "no outstanding request for this answer" for o in outcomes) == 1,
            "concurrent answer was not accepted exactly once")
    receipt["concurrentGraderDelivery"] = dict(challenge=fresh["message"]["challenge"], sameJobBytes=True, outcomes=outcomes,
        storedResult=journal_state("validator", fresh, grader)[0][0], onChainGrade=False)

    # The next response reaches the real grader, then the process dies before upstream stores its task.
    validator_state = data["validator"]
    journal = validator_state / "journal/jobs.sqlite"
    (validator_state / "hold").touch()
    start_count = model_calls()
    grader_process = start("validator")
    marker = validator_state / "before-store.json"
    def paused():
        if marker.exists():
            return True
        if docker("inspect", "--format", "{{.State.Running}}", grader_process) != "true":
            raise RuntimeError("grader stopped before store insertion: " + docker("logs", "--tail", "8", grader_process))
        return False
    wait("Stocktensor validator reached upstream Store.add_task", paused, 100)
    rolled_back = temp / "rolled-back-score"
    (rolled_back / "journal").mkdir(parents=True)
    copy_database(validator_state / "forecast.sqlite", rolled_back / "forecast.sqlite")
    conflicting = start("validator")
    require(docker("wait", conflicting, timeout=35) != "0" and "BlockingIOError" in logs(conflicting),
            "second grader entered a shared scoring journal")
    accepted, = rows(journal, "SELECT id,result FROM work_jobs WHERE role='validator' AND result IS NOT NULL")
    first_record = json.loads(marker.read_bytes())
    original_doc, = rows(journal, "SELECT transcript FROM stocktensor_forecasts WHERE task_id=?", first_record["taskId"])
    original = json.loads(original_doc[0])
    require(rows(validator_state / "forecast.sqlite", "SELECT count(*) FROM tasks") == [(0,)] and
            _request_id(original["request"]["message"], grader.context) == accepted[0] and
            accepted[1] == hashlib.sha256(_json(original["response"])).hexdigest(), "wrong crash boundary")
    kill(grader_process)
    (validator_state / "hold").unlink()
    restored = healed_key("validator")
    score_store = validator_state / "forecast.sqlite"
    stop_after_resolution = validator_state / "hold-after-resolution"
    stop_after_resolution.touch()
    resumed = start("validator")
    resolved_marker = validator_state / "resolved-task.json"
    def partly_resolved():
        if resolved_marker.exists():
            return True
        if docker("inspect", "--format", "{{.State.Running}}", resumed) != "true":
            raise RuntimeError("restored grader stopped before the first resolution: " + logs(resumed)[-800:])
        return False
    wait("first committed Stocktensor task resolution", partly_resolved, 150)
    first_resolved = json.loads(resolved_marker.read_bytes())
    require(rows(score_store, "SELECT status,count(*) FROM tasks GROUP BY status ORDER BY status")
            == [("pending", 2), ("resolved", 1)] and
            rows(journal, "SELECT count(*) FROM stocktensor_score_heads") == [(0,)],
            "test must stop with one resolved, two pending, and no completed score checkpoint")
    def score_row():
        return rows(score_store, "SELECT realised,void,scores FROM tasks WHERE task_id=?", first_resolved)
    initial_score = score_row()
    require(len(initial_score) == 1 and initial_score[0][0] and json.loads(initial_score[0][2]),
            "missing first persisted forecast score")
    transcripts = {tid: json.loads(text) for tid, text in rows(journal, "SELECT task_id,transcript FROM stocktensor_forecasts")}
    require(len(transcripts) == 3 and first_resolved in transcripts, "missing original accepted forecasts")
    calls_at_crash = model_calls()
    kill(resumed)
    require(rows(score_store, "SELECT status,count(*) FROM tasks GROUP BY status ORDER BY status")
            == [("pending", 2), ("resolved", 1)] and score_row() == initial_score,
            "first committed resolution did not survive the grader crash")
    stop_after_resolution.unlink()
    publication_crashes = {}
    for point in ("assembled", "bundled", "epoch-advanced", "score-checkpoint"):
        gate = validator_state / ("hold-" + point)
        marker = validator_state / ("reached-" + point)
        gate.touch()
        scorer = start("validator")
        def reached():
            if marker.is_file():
                return True
            if docker("inspect", "--format", "{{.State.Running}}", scorer) != "true":
                raise RuntimeError(f"grader stopped before {point}: " + logs(scorer)[-1000:])
            return False
        wait("Stocktensor " + point, reached, 90)
        kill(scorer)
        durable, = rows(journal, "SELECT payload FROM stocktensor_grade_outbox")
        payload = json.loads(durable[0])
        publication_crashes[point] = dict(exit=137, payloadSha256=digest(payload),
            tasks=dict(rows(score_store, "SELECT status,count(*) FROM tasks GROUP BY status")),
            head=dict(rows(score_store, "SELECT key,value FROM state")),
            checkpoints=rows(journal, "SELECT count(*) FROM stocktensor_score_heads")[0][0])
        gate.unlink()
    require(len({probe["payloadSha256"] for probe in publication_crashes.values()}) == 1 and
            publication_crashes["assembled"]["tasks"] == {"resolved":3} and
            publication_crashes["bundled"]["tasks"] == {"bundled":3} and
            publication_crashes["epoch-advanced"]["head"].get("epoch") == "1" and
            "hash" not in publication_crashes["epoch-advanced"]["head"] and
            publication_crashes["score-checkpoint"]["checkpoints"] == 1, "wrong bundle recovery boundary")
    finished = start("validator")
    require(docker("wait", finished, timeout=240) == "0", "restored Stocktensor validator exited: " + logs(finished)[-800:])
    wire = docker("logs", finished).splitlines()[-1]
    retry = start("validator")
    require(docker("wait", retry, timeout=60) == "0" and docker("logs", retry).splitlines()[-1] == wire,
            "retry after losing the worker's result did not reproduce the exact signed output")
    result = json.loads(wire)
    receipt["bundleHandoff"] = dict(crashes=publication_crashes, identicalRedeliveredBytes=True,
        deliveredBytesSha256=hashlib.sha256(wire.encode()).hexdigest(), scoredEpochs=1)
    jobs = result["jobs"]
    written = [json.loads(line) for line in (validator_state / "resolution-writes.jsonl").read_text().splitlines()]
    require(written[0] == first_resolved and sorted(written) == sorted(transcripts)
            and score_row() == initial_score and model_calls() == calls_at_crash
            and {job["task"]["task_id"]: job for job in jobs} == transcripts,
            "partial restart changed a prior score, repeated a resolution or requeried the miner")
    receipt["partialResolutionCrash"] = dict(exit=137, pendingAtCrash=2, resolvedAtCrash=1,
        bundledAtCrash=0, scoreCheckpointsAtCrash=0, firstResolvedTask=first_resolved,
        initialScoreSha256=digest(initial_score), unchangedFirstScore=True, resolutionOrder=written,
        originalTranscriptSha256ByTask={tid: digest(doc) for tid, doc in transcripts.items()},
        identicalFinalTranscripts=True, modelCallsDuringSecondRestart=0, resolvedAcrossBothRuns=len(written))
    require(any(j == original for j in jobs) and len({j["task"]["task_id"] for j in jobs}) == len(jobs) and
            model_calls() - start_count == len(jobs) and rows(journal, "SELECT count(*) FROM stocktensor_forecasts") == [(len(jobs),)]
            and rows(validator_state / "forecast.sqlite", "SELECT status,count(*) FROM tasks GROUP BY status") == [("bundled",len(jobs))],
            "recovery lost, requeried or scored a forecast more than once")
    bundle = dict(scope=dict(scope), workerImage=image, weights=[[1, 65535]],
                  finalizedBeforeRound=[receipt["axon"]["height"], receipt["axon"]["block"]],
                  **{k:v for k,v in result.items() if k != "weights"})
    require(result["weights"] == [[1, 1.0]] and verify_archive(bundle, image) == result["verification"], "signed forecast replay differs")
    receipt["graderCrash"] = dict(exit=137, boundary="Answer committed to the grader journal before upstream Store.add_task wrote the forecast",
        taskId=first_record["taskId"], challenge=original["request"]["message"]["challenge"], originalTranscriptSha256=digest(original),
        restored=restored, recoveredExactTranscript=True, acceptedForecasts=len(jobs), bundledTasks=len(jobs),
        modelCalls=model_calls()-start_count, duplicateScores=0, bundleDigest=result["verification"])
    before_rollback = model_calls()
    copy_database(journal, rolled_back / "journal/jobs.sqlite")
    stale = start("validator", rolled_back)
    require(docker("wait", stale, timeout=60) != "0" and
            "forecast store disagrees with the accepted score checkpoint" in logs(stale) and
            rows(rolled_back / "forecast.sqlite", "SELECT count(*) FROM tasks") == [(0,)] and
            model_calls() == before_rollback, "rolled-back forecast store accepted a second score")
    receipt["graderCrash"].update(concurrentGraderRefused=True, lockReleasedByCrash=True,
        staleScoreStore=dict(matchingJournalRetained=True, refusedBeforeMinerQuery=True, scoreWrites=0))

    def weights(at):
        return chain.query({"MechanismEpoch": {"asset":ASSET,"mechanism":0}}, at)["members"][2]["weights"]
    h, tip = chain.head()
    require(not weights(tip), "use a clean grading subnet for the economic control")
    bundle["checkedBeforeGrade"] = [h, tip]
    dispatch_dir = temp / "publication"
    delivery, dispatch = crash_delivery(chain, backup["validator"], bundle, dispatch_dir)
    commit, reveal = delivery["commit"], delivery["reveal"]
    require(not weights(commit["block"]) and weights(reveal["block"]) == bundle["weights"], "effective grade does not match recovered work")
    attestation = attest_grade(chain, backup["validator"], bundle, reveal)
    payout = settle(chain, participants, reveal, bundle["weights"], home)
    receipt["publication"] = confirm_delivery(chain, bundle, dispatch_dir, delivery, dispatch, payout)
    expected_fee = 100_000 if upgrade else 1_000_000
    require(all(item["receiptFee"] == expected_fee for item in receipt["publication"]["fees"].values()),
            "commit or reveal charged the wrong fee")
    receipt["economicCredit"] = dict(afterApplication=dict(height=h, block=tip, grade=[]), commit=commit, reveal=reveal,
                                     verifiedGrade=attestation["statement"], gradeProof=attestation["packet"],
                                     bundle=bundle["bundle"], jobs=jobs, payout=payout)
    print("Verified recovery through payout at", payout["height"], flush=True)
    # Keep one signed reply undelivered and another forecast blocked in the miner across an actual registered-key rotation.
    logical_task = original["task"]
    outstanding = issue(grader, logical_task)
    in_hand = post(outstanding, logical_task)
    require(in_hand["status"] == 200, "held reply unavailable")
    inflight = issue(grader, logical_task)
    flight = hold(inflight, logical_task)
    before_key_change = chain.head()[1]
    def cmd(who, *xs):
        return cli([ROOT / "siltcli", "--json", "--home",home / "wallets","--wallet-bin",wallet,
                    "--rpc",chain.endpoint,"--genesis",chain.genesis,"--account",who,*xs])
    candidate = "recovered-validator"
    if not (home / ("wallets/accounts/" + candidate + "/account.json")).exists():
        cmd(candidate, "wallet", "create", "--unencrypted")
    replacement = cmd(candidate + "/default", "wallet", "show")
    new_key = home / ("wallets/accounts/" + candidate + "/hotkeys/default/wallet.key")
    funding = cli([ROOT / "silt-testnet","cli","--node","v1","--","--json","transfer","0.02","--to",replacement["address"],"--yes"],
                  env={**os.environ,"SILT_TESTNET_HOME":str(network)})
    require(funding["finalized"] and funding["receipt"]["error"] is None, "work-key funding did not finalize")
    old_op = chain.query({"Neurons":{"asset":ASSET}}, before_key_change)[2]
    stable = local(wallet, "decode-address", bytes(old_op["account"]).hex())["address"]
    proposed = finalized(cmd("validator", "subnet", "prepare-hotkey", "STOCK", replacement["address"], "--operator", stable, "--yes"))
    rotated = finalized(cmd(candidate + "/default", "subnet", "accept-hotkey", "STOCK", cmd("validator","wallet","show")["address"], "--yes"))
    new_op = chain.query({"Neurons":{"asset":ASSET}}, rotated["block"])[2]
    require(old_op["uid"] == new_op["uid"] == 2 and old_op["account"] == new_op["account"] and
            bytes(new_op["hotkey"]).hex() == replacement["account"], "wrong registered key rotation")
    (data["miner"] / "hold").unlink()
    refused = flight.result(30)
    require(refused["status"] == 400 and journal_state("miner", inflight, grader) == [(None,)], "retired issuer got a signed answer")
    try:
        grader.accept_answer(in_hand["body"]["packet"], _json(in_hand["body"]["response"]))
    except ValueError as e:
        reason = str(e)
        require("enrollment changed" in reason, reason)
    else:
        raise ValueError("retired validator accepted a held signed result")
    checked = int(time.time())
    require(checked < min(inflight["message"]["expires"], outstanding["message"]["expires"]),
            "old job expired before its key-rotation control")
    kill(miner)
    scope["validator"] = replacement["account"]
    save(config / "scope.json", scope)
    shutil.copyfile(new_key, keydir["validator"] / "active.key")
    miner = start("miner")
    ready(miner, logical_task)
    require(post(inflight, logical_task)["status"] == 401, "restarted miner accepted retired sender")
    next_channel = opened()
    try:
        issue(next_channel, logical_task, backup["validator"])
    except (ValueError, RuntimeError) as e:
        key_reason = str(e)
        require("enrolled" in key_reason or "scope" in key_reason, key_reason)
    else:
        raise ValueError("retired signing key issued as successor")
    packet = issue(next_channel, logical_task, new_key)
    delivery = post(packet, logical_task)
    require(delivery["status"] == 200 and next_channel.accept_answer(delivery["body"]["packet"],
            _json(delivery["body"]["response"])) == scope["miner"], "successor could not complete a fresh signed job")
    run_again = start("validator")
    require(docker("wait", run_again, timeout=90) != "0", "replacement scored the existing logical forecast again")
    # Docker sends Python stderr separately; both streams carry diagnostics, never secret credentials.
    output = logs(run_again)
    require("forecast slot was already credited to a different task or enrollment" in output,
            "unexpected reason for rejected duplicate scoring: " + output[-600:])
    require(rows(journal, "SELECT count(*) FROM stocktensor_forecasts") == [(len(jobs),)] and
            rows(validator_state/"forecast.sqlite","SELECT count(*) FROM tasks WHERE status='bundled'") == [(len(jobs),)],
            "successor produced a duplicate economic task")
    receipt["keyReplacement"] = dict(previous=participants["hot"]["validator"], successor=scope["validator"], uid=2,
        stableOperator=bytes(new_op["account"]).hex(), proposal=proposed, rotation=rotated, interruptedResultHttp=refused["status"],
        oldChallengesCheckedAt=checked, earliestOldExpiry=min(inflight["message"]["expires"], outstanding["message"]["expires"]),
        staleHeldReply=reason, originalRequestAfterRestartHttp=401, oldKeyCannotSignForSuccessor=True, freshChallenge=packet["message"]["challenge"],
        sameTaskId=logical_task["task_id"], sameJobBytes=digest(logical_task), transportAccepted=True,
        duplicateForecastRejected=True, archivedForecasts=len(jobs), secondGradeSubmitted=False)
    receipt["passed"] = True
    return receipt


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for field in ("network","home","wallet","output"):
        p.add_argument("--"+field, required=True, type=Path)
    p.add_argument("--image", default=os.environ.get("SILT_STOCKTENSOR_IMAGE", IMAGE))
    p.add_argument("--private-fee-v38", type=Path, help="enact and pin the staged private candidate before registration")
    args = p.parse_args()
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="silt-worker-recovery-") as tmp, ExitStack() as cleanup:
        result = run(args, cleanup, Path(tmp).resolve())
    save(args.output, result)
    print("Verified private worker crash, recovered credit and work-key rotation")
