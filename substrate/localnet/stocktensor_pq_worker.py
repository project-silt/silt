"""Silt Stocktensor worker. The private rehearsal drives the pinned upstream scoring engine."""
import argparse
import asyncio
from contextlib import closing
from contextvars import ContextVar
from copy import deepcopy
import fcntl
import hashlib
import json
import os
from pathlib import Path
import sqlite3
from urllib.parse import urlsplit

from aiohttp import ClientSession, ClientTimeout, web
from neurons.miner import HISTORY_WINDOW, run_model
from neurons.validator import Settings, Validator, round_json
from stocktensor import bundle as stock_bundle
from stocktensor.history import PriceHistory
from stocktensor.models import volatility_bands
from stocktensor.protocol import Forecast, ForecastRequest, ForecastResponse, HORIZONS
from stocktensor.sessions import session_at
from stocktensor.store import Store

from sdk_wallet import local, require
from silt_work import EnrolledGrading
from silt_subtensor import SiltSubtensor
from stocktensor_pq_crypto import Signer, verifier
from stocktensor_grade_outbox import GradeOutbox
from stocktensor_worker import ASSET, START, END, SOURCE, oracle, verify as verify_fixture


def encoded(doc):
    return json.dumps(doc, sort_keys=True, separators=(",", ":"), allow_nan=False).encode("utf-8")


def configure(scope):
    # Upstream score_record and verify_bundle both call this verification hook.
    # This process runs only the Silt backend; historical replay runs in a separate image.
    stock_bundle.verify_signature = verifier(scope)


def verify_jobs(scope, jobs, bundle):
    """Replay the packet signatures and match each authenticated answer to the forecast that was scored."""
    signed_scope = {k:scope[k] for k in ("netuid","validator","miner")}
    signed_scope["genesis"] = scope["genesis"].removeprefix("0x")
    context = EnrolledGrading(None, [], scope["validator"], 0, scope["graderUid"], scope["minerUid"]).context
    tasks = {task["task_id"]:task for task in bundle["tasks"]}
    seen = set()
    for job in jobs:
        task, response = job["task"], job["response"]
        task_id = task["task_id"]
        require(task_id in tasks and task_id not in seen and response["task_id"] == task_id,
                "job, answer and archived task disagree")
        archived = tasks[task_id]
        require(all(archived[k] == task[k] for k in ("asset","as_of","horizon")), "archived forecast task differs")
        row, = archived["responses"]
        require(all(row[k] == response[k] for k in ("miner","forecast","signature")), "archived answer differs")
        seen.add(task_id)
        request, answer = job["request"], job["answer"]
        message = request["message"]
        require(all(message[k] == value for k,value in signed_scope.items()) and message["result_sha256"] is None
                and message["job_sha256"] == hashlib.sha256(context + encoded(task)).hexdigest(), "invalid signed job")
        require(answer["message"] == dict(message, result_sha256=hashlib.sha256(encoded(response)).hexdigest()),
                "signed response does not match this job")
        for packet, role in ((request,"validator"),(answer,"miner")):
            require(local("silt-wallet", "work-verify", data=packet)["account"] == scope[role], "invalid worker signature")
    require(seen == tasks.keys(), "archive is missing an authenticated job")


def open_channel(scope, journal):
    require(urlsplit(scope["rpc"]).scheme == "https", "Stocktensor requires a pinned quantum-resistant RPC endpoint")
    chain = SiltSubtensor(scope["rpc"], scope["genesis"])
    channel = chain.work_channel(scope["netuid"], validator_uid=scope["graderUid"], miner_uid=scope["minerUid"],
                                 journal=journal)
    require(all(channel.scope[role] == scope[role] for role in ("miner","validator")), "Stocktensor work keys changed")
    return channel


def miner_app(scope, key, channel, history, model=volatility_bands, clock=None):
    import time
    clock = clock or time.time
    signer = Signer(scope, key)
    require(signer.ss58_address == scope["miner"], "different miner key from finalized roster")
    async def forecast(http):
        try:
            envelope = await http.json()
            packet, body = envelope["packet"], envelope["task"]
            job = encoded(body)
            channel.accept_job(packet, job)
        except (KeyError, ValueError, TypeError, RuntimeError):
            raise web.HTTPUnauthorized(text="valid authorized Silt job required")
        try:
            task = ForecastRequest.from_json(body)
            require(clock() <= task.deadline, "forecast deadline expired")
            series = await history(task.asset, task.as_of)
            answer = await asyncio.wait_for(run_model(model, task, series), timeout=8)
            response = ForecastResponse(task.task_id, signer.ss58_address, answer,
                                        stock_bundle.sign_forecast(signer, task.task_id, answer)).to_json()
            proof = channel.answer(key, packet, job, encoded(response))
            return web.json_response({"response": response, "packet": proof})
        except (ValueError, KeyError, TypeError, RuntimeError):
            raise web.HTTPBadRequest(text="invalid task or authorization changed")
    app = web.Application(client_max_size=128*1024)
    app.router.add_post("/forecast", forecast)
    return app


class ForecastFeed:
    """Keep the upstream round's exact reference observation for crash recovery."""
    def __init__(self, feed):
        self.feed = feed
        self.observation = ContextVar("stocktensor_reference")

    async def latest(self):
        observation = await self.feed.latest()
        self.observation.set(observation)
        return observation

    async def price_at(self, when):
        return await self.feed.price_at(when)


class ForecastReceipts:
    """One accepted forecast per scheduled task and enrolled slot, across transport retries or key changes."""
    def __init__(self, channel, scope):
        self.database = channel.database
        self.lane = (channel.scope["genesis"], str(scope["netuid"]), scope["graderUid"], scope["minerUid"])
        self.accounts = (scope["validator"], scope["miner"])
        with closing(sqlite3.connect(self.database)) as db, db:
            db.execute("""CREATE TABLE IF NOT EXISTS stocktensor_forecasts (
                genesis TEXT, netuid TEXT, grader_uid INTEGER, miner_uid INTEGER,
                asset TEXT, horizon TEXT, as_of INTEGER, validator TEXT, miner TEXT,
                task_id TEXT, transcript TEXT NOT NULL, task_record TEXT NOT NULL,
                PRIMARY KEY (genesis, netuid, grader_uid, miner_uid, asset, horizon, as_of),
                UNIQUE (genesis, netuid, grader_uid, miner_uid, task_id))""")
            db.execute("""CREATE TABLE IF NOT EXISTS stocktensor_score_heads (
                genesis TEXT, netuid TEXT, validator TEXT, epoch INTEGER NOT NULL, digest TEXT NOT NULL,
                PRIMARY KEY (genesis, netuid, validator))""")

    def lookup(self, task):
        with closing(sqlite3.connect(self.database)) as db:
            row = db.execute("""SELECT validator,miner,transcript,task_record FROM stocktensor_forecasts
                WHERE genesis=? AND netuid=? AND grader_uid=? AND miner_uid=? AND asset=? AND horizon=? AND as_of=?""",
                (*self.lane, task["asset"], task["horizon"], task["as_of"])).fetchone()
        if row:
            transcript = json.loads(row[2])
            require(row[:2] == self.accounts and transcript["task"] == task,
                    "forecast slot was already credited to a different task or enrollment")
            return transcript, json.loads(row[3])

    def save(self, db, transcript, task_record):
        task = transcript["task"]
        db.execute("""INSERT INTO stocktensor_forecasts VALUES (?,?,?,?,?,?,?,?,?,?,?,?)""",
                   (*self.lane, task["asset"], task["horizon"], task["as_of"], *self.accounts,
                    task["task_id"], encoded(transcript).decode(), encoded(task_record).decode()))

    def restore(self, store):
        # The upstream Store keys scoring, resolution and bundle membership by task_id.
        # This is safe to repeat if the grader died on either side of Store.add_task.
        with closing(sqlite3.connect(self.database)) as db:
            head = db.execute("""SELECT epoch,digest FROM stocktensor_score_heads
                WHERE genesis=? AND netuid=? AND validator=?""", (*self.lane[:2], self.accounts[0])).fetchone()
            require(head is None or store.chain_head() == head,
                    "forecast store disagrees with the accepted score checkpoint; recover the matching store")
            for (record,) in db.execute("""SELECT task_record FROM stocktensor_forecasts
                    WHERE genesis=? AND netuid=? AND grader_uid=? AND miner_uid=? AND validator=? AND miner=?""",
                    (*self.lane, *self.accounts)):
                task = stock_bundle.TaskRecord(**json.loads(record))
                store.add_task(task)

    def checkpoint(self, store, epoch, digest):
        require(store.chain_head() == (epoch, digest), "completed forecast epoch differs from the store")
        with closing(sqlite3.connect(self.database)) as db, db:
            saved = db.execute("""INSERT INTO stocktensor_score_heads VALUES (?,?,?,?,?)
                ON CONFLICT(genesis,netuid,validator) DO UPDATE SET epoch=excluded.epoch,digest=excluded.digest
                WHERE stocktensor_score_heads.epoch=excluded.epoch-1""",
                (*self.lane[:2], self.accounts[0], epoch, digest))
            require(saved.rowcount == 1, "forecast epoch was already recorded or its sequence changed")


class SiltValidator(Validator):
    """Use a local, authenticated gateway and require the miner's job and archive signatures."""
    def __post_init__(self):
        super().__post_init__()
        self.feeds = {symbol: ForecastFeed(feed) for symbol, feed in self.feeds.items()}

    def write_bundle(self, epoch, bundle):
        # Upstream calls this before marking any forecast as bundled. Keep the
        # actual signature and jobs even if this process never emits its result.
        self.outbox.stage(bundle, self.jobs)
        self.archive_bundle(bundle)

    def archive_bundle(self, bundle):
        directory = self.settings.bundle_dir
        directory.mkdir(parents=True, exist_ok=True)
        contents = json.dumps(bundle, indent=1, sort_keys=True) + "\n"
        for name in (f"{bundle['epoch']}.json", "latest.json"):
            path = directory / name
            temporary = path.with_suffix(".tmp")
            with temporary.open("w") as stream:
                stream.write(contents)
                stream.flush()
                os.fsync(stream.fileno())
            temporary.replace(path)

    async def publish(self, bundle):
        raise ValueError("external Stocktensor publication requires an authenticated Silt publisher")

    async def query_miner(self, neuron, request):
        require(neuron.hotkey == self.keypair.scope["miner"], "wrong enrolled forecast target")
        job = request.to_json()
        reference = round_json(self.feeds[request.asset].observation.get(), self.assets[request.asset].decimals)
        require(reference["answer"] == request.reference_price, "forecast reference differs from the upstream round")
        prior = self.receipts.lookup(job)
        if prior:
            transcript, record = prior
            require(record["reference"] == reference, "forecast slot has a different oracle observation")
            self.jobs.append(transcript)
            return record["responses"][0]
        packet = self.channel.issue(self.keypair.key, encoded(job), lifetime=120)
        async with self.session.post("http://127.0.0.1:18080/forecast", json=dict(packet=packet, task=job),
                                     timeout=ClientTimeout(total=self.settings.query_timeout), allow_redirects=False) as reply:
            reply.raise_for_status()
            data = await reply.json()
        answer = ForecastResponse.from_json(data["response"])
        response = encoded(data["response"])
        require(data["packet"]["message"] == dict(packet["message"], result_sha256=hashlib.sha256(response).hexdigest())
                and answer.miner == neuron.hotkey and answer.task_id == request.task_id and self.clock() <= request.deadline and
                stock_bundle.verify_forecast(request.task_id, neuron.hotkey, answer.forecast, answer.signature),
                "Stocktensor forecast signatures, identity, task or deadline failed")
        answer.forecast.validate(float(request.reference_price))
        row = dict(miner=neuron.hotkey, forecast=answer.forecast.to_json(), signature=answer.signature, error=None)
        transcript = dict(request=packet, answer=data["packet"], task=job, response=data["response"])
        record = stock_bundle.TaskRecord(task_id=request.task_id, asset=request.asset, horizon=request.horizon,
                    as_of=request.as_of, session=session_at(request.as_of), feed=self.assets[request.asset].feed,
                    reference=reference, realised=None, void=None, responses=[row]).to_json()
        self.channel.accept_answer(data["packet"], response, record=lambda db: self.receipts.save(db, transcript, record))
        self.jobs.append(transcript)
        return row


class Round:
    def __init__(self, scope):
        from stocktensor.chain import NeuronView
        self.rows = [NeuronView(scope["minerUid"], scope["miner"], "127.0.0.1:18080", False),
                     NeuronView(scope["graderUid"], scope["validator"], None, True)]
        self.netuid, self.weights, self.commitment = scope["netuid"], None, None

    async def neurons(self, netuid):
        require(netuid == self.netuid, "wrong Stocktensor subnet")
        return self.rows

    async def set_weights(self, netuid, uids, weights):
        require(netuid == self.netuid and self.weights is None, "duplicate or wrong subnet grade")
        self.weights = list(zip(uids, weights, strict=True))
        # Upstream asks whether the grade has been submitted. The host receives
        # this intent, signs the matching commit/reveal and checks finality separately.
        return False

    async def set_commitment(self, netuid, text):
        self.commitment = text
        return False


async def grade(scope, key, state, journal_dir):
    journal_dir.mkdir(parents=True, exist_ok=True, mode=0o700)
    # Upstream resolution and epoch assembly use several commits. A crashed process
    # relinquishes this kernel lock, while a second active scorer must wait or retry.
    with (journal_dir/"scorer.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        await grade_locked(scope, key, state, journal_dir)


async def grade_locked(scope, key, state, journal_dir):
    configure(scope)
    signer = Signer(scope, key)
    require(signer.ss58_address == scope["validator"], "wrong validator work key")
    clock = START
    chain = Round(scope)
    async with ClientSession() as session:
        validator = SiltValidator(settings=Settings(netuid=scope["netuid"], assets_per_round=1, query_timeout=75,
                                  bundle_dir=state/"bundles", seed=1), keypair=signer, chain=chain,
                                  feeds={ASSET.symbol: oracle(lambda: clock)}, assets={ASSET.symbol: ASSET},
                                  store=Store(state/"forecast.sqlite"), session=session, clock=lambda: clock)
        validator.channel, validator.jobs = open_channel(scope, journal_dir/"jobs.sqlite"), []
        validator.receipts = ForecastReceipts(validator.channel, scope)
        validator.outbox = GradeOutbox(validator.receipts, START)
        saved = validator.outbox.staged()
        legacy = None if saved else validator.outbox.legacy_archive(validator.store, validator.settings.bundle_dir)
        if saved or legacy:
            item = saved or legacy
            bundle, validator.jobs = item["bundle"], item["jobs"]
            await validator.push_weights(bundle["weights"])
            await chain.set_commitment(scope["netuid"], f"stx1:{bundle['epoch']}:{stock_bundle.bundle_hash(bundle)}")
        else:
            validator.receipts.restore(validator.store)
            require(len(HORIZONS) == await validator.run_round() and await validator.resolve() == 0,
                    "incomplete or prematurely resolved forecasts")
            clock = END
            await validator.resolve()
            require(validator.store.count("resolved") == len(HORIZONS), "unresolved forecasts")
            bundle = await validator.run_epoch()
    digest = await verify_fixture(bundle)
    verify_jobs(scope, validator.jobs, bundle)
    require(chain.commitment == f"stx1:1:{digest}" and chain.weights == [(scope["minerUid"], 1.0)],
            "upstream epoch and emitted weights disagree")
    for index in range(len(HORIZONS)):
        modified = deepcopy(bundle)
        modified["tasks"][index]["responses"][0]["signature"] = None
        response = modified["tasks"][index]["responses"][0]
        forecast = Forecast.from_json(response["forecast"])
        require(not stock_bundle.verify_forecast(modified["tasks"][index]["task_id"], scope["miner"], forecast, None),
                "unsigned forecast accepted")
    modified = dict(bundle, signature="0x" + "ab"*64)
    try:
        stock_bundle.verify_bundle(modified)
    except stock_bundle.BundleError:
        pass
    else:
        raise ValueError("classical-sized epoch signature passed")
    validator.outbox.reconcile_store(validator.store, bundle, digest)
    if legacy:
        validator.outbox.stage(bundle, validator.jobs)
    if saved or legacy:
        validator.archive_bundle(bundle)
    result = dict(bundle=bundle, verification=digest, jobs=validator.jobs, source=SOURCE,
                  commitment=chain.commitment, weights=chain.weights,
                  missingForecastSignatureRejected=True, classicalEpochSignatureRejected=True)
    print(encoded(result).decode(), flush=True)


async def mine(scope, key, journal_dir):
    configure(scope)
    cache = PriceHistory(oracle(lambda: START))
    async def history(symbol, as_of):
        require(symbol == ASSET.symbol and as_of == START, "unexpected fixture input")
        return [(t, price / 10**ASSET.decimals) for t,price in await cache.recent(as_of-HISTORY_WINDOW) if t <= as_of]
    app = miner_app(scope, key, open_channel(scope, journal_dir/"jobs.sqlite"), history, clock=lambda: START)
    runner = web.AppRunner(app)
    await runner.setup()
    try:
        await web.TCPSite(runner, "127.0.0.1", 8080).start()
        await asyncio.Event().wait()
    finally:
        await runner.cleanup()


async def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("role", choices=["mine","grade","verify"])
    p.add_argument("--scope", required=True, type=Path)
    p.add_argument("--key", type=Path)
    p.add_argument("--state", type=Path)
    p.add_argument("--journal-dir", type=Path, help="durable directory for the enrolled worker's replay journal (defaults to --state)")
    args = p.parse_args()
    scope = json.loads(args.scope.read_text())
    configure(scope)
    if args.role == "verify":
        import sys
        evidence = json.load(sys.stdin)
        verify_jobs(scope,evidence["jobs"],evidence["bundle"])
        print(await verify_fixture(evidence["bundle"]))
    else:
        require(args.key and args.state, "worker requires a key and private state directory")
        journal_dir = args.journal_dir or args.state
        if args.role == "mine":
            await mine(scope, args.key, journal_dir)
        else:
            await grade(scope, args.key, args.state, journal_dir)


if __name__ == "__main__":
    asyncio.run(main())
