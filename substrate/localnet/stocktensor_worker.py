"""Run Stocktensor's original v11 miner and validator against an offline price feed."""
import asyncio
from datetime import datetime, timezone
from importlib.metadata import version
import json
from pathlib import Path
import socket
import sys
from tempfile import TemporaryDirectory

import aiohttp
from aiohttp import web
import bittensor as bt
from fakes import FakeFeed, FakeRpc  # from the pinned upstream tests
from neurons.miner import create_app, ValidatorSet, HISTORY_WINDOW
from neurons.validator import Settings, Validator, round_json
from stocktensor.assets import load_assets
from stocktensor.bundle import verify_bundle
from stocktensor.chain import NeuronView
from stocktensor.chainlink import Feed
from stocktensor.history import PriceHistory
from stocktensor.models import volatility_bands
from stocktensor.protocol import HORIZONS, commitment_text, task_id
from stocktensor.store import Store

SOURCE = "0bd6b6913620322c631a12f8c22701c486b299c2"
ASSET = load_assets()["NVDA"]
START = int(datetime(2026, 1, 14, 15, tzinfo=timezone.utc).timestamp())
END = START + max(HORIZONS.values()) + 120
FINALITY_TIMEOUT_SECONDS = 255


def check(condition, message):
    if not condition:
        raise ValueError(message)


def export(name, result):
    destination = Path("/receipt", name)
    temporary = destination.with_suffix(".tmp")
    temporary.write_text(json.dumps(result))
    temporary.replace(destination)


def signer():
    return bt.resolve_signer(bt.Wallet(path="/keys", name="practice", hotkey="worker"), role="hotkey")


def oracle(clock):
    # Prices are integers in the upstream feed's eight-decimal units. The oracle
    # exposes only the part of the series visible at the injected trading clock.
    rounds = [(timestamp, 23_600_000_000 + step * 100_000)
              for step, timestamp in enumerate(range(START - 86400, END + 1, 600))]
    rpc = FakeRpc(clock=clock)
    rpc.add(ASSET.feed, FakeFeed({1: rounds}, decimals=ASSET.decimals))
    return Feed(rpc, ASSET.feed)


async def mine(validator_address):
    clock = lambda: START
    cache = PriceHistory(oracle(clock))

    async def history(symbol, as_of):
        check(symbol == ASSET.symbol and as_of == START, "unexpected fixture request")
        series = await cache.recent(as_of - HISTORY_WINDOW)
        return [(timestamp, answer / 10**ASSET.decimals) for timestamp, answer in series
                if timestamp <= as_of]

    key = signer()
    app = create_app(keypair=key, model=volatility_bands, history=history,
                     allowed=ValidatorSet([validator_address]), clock=clock)
    runner = web.AppRunner(app)
    await runner.setup()
    try:
        ip = socket.gethostbyname(socket.gethostname())
        port = 8091
        await web.TCPSite(runner, ip, port).start()
        export("started.json", {"ip": ip, "port": port, "hotkey": key.ss58_address})
        await asyncio.Event().wait()
    finally:
        await runner.cleanup()


class SiltRound:
    """Bridge a finalized directory snapshot and one signed epoch to the Silt host."""

    def __init__(self, snapshot, bundle_dir):
        self.netuid = snapshot["netuid"]
        self.directory_block = snapshot["directory_block"]
        self.bundle_dir = bundle_dir
        self.directory = [NeuronView(n["uid"], n["hotkey"], n["endpoint"], n["validator_permit"])
                          for n in snapshot["neurons"]]
        self.weights = []
        self.commitment = None
        self.request = None
        self.grade = None

    async def neurons(self, netuid):
        check(netuid == self.netuid, "foreign subnet directory")
        return self.directory

    async def set_weights(self, netuid, uids, weights):
        check(netuid == self.netuid and not self.weights, "unexpected second weight submission")
        self.weights = list(zip(uids, weights, strict=True))
        [(uid, score)] = self.weights
        [miner] = [n for n in self.directory if n.uid == uid]
        # Stocktensor persists its signed bundle before it calls push_weights.
        bundle = json.loads((self.bundle_dir / "latest.json").read_text())
        digest = await verify(bundle)
        check(score > 0 and float(bundle["weights"][miner.hotkey]) == score, "weight differs from signed bundle")
        self.request = dict(score=score, miner_uid=uid, miner_hotkey=miner.hotkey,
                            validator_hotkey=bundle["validator"], weights=self.weights, bundle=bundle,
                            verification=digest, commitment=commitment_text(bundle["epoch"], digest),
                            directoryBlock=self.directory_block, sdk=version("bittensor"), source=SOURCE)
        export("weight-request.json", self.request)
        # The host alone writes this directory. Its acknowledgement is bound to
        # the exact directory and epoch and follows finalized extrinsic readback.
        ack_path = Path("/callback/weight-result.json")
        loop = asyncio.get_running_loop()
        deadline = loop.time() + FINALITY_TIMEOUT_SECONDS
        while not ack_path.exists():
            if loop.time() >= deadline:
                raise TimeoutError("Silt weight finality unknown; no retry submitted")
            await asyncio.sleep(0.05)
        ack = json.loads(ack_path.read_text())
        if not ack["finalized"]:
            export("weight-observed.json", {"finalized": False, "verification": digest})
            return False
        check(ack["verification"] == digest and ack["directoryBlock"] == self.directory_block,
              "weight acknowledgement belongs to another request")
        receipt = ack["grade"]
        check(receipt["height"] > 0 and all(receipt[k] for k in ("block", "extrinsic_hash", "tx_id")),
              "weight acknowledgement lacks a finalized transaction")
        self.grade = receipt
        return True

    async def set_commitment(self, netuid, text):
        check(netuid == self.netuid and self.commitment is None, "unexpected commitment intent")
        self.commitment = text
        return False  # The receipt preserves this intent. The Silt adapter stores this audit commitment off chain.


async def verify(bundle):
    verified = verify_bundle(bundle, prev="0" * 64)
    check(len(verified.results) == len(HORIZONS), "incomplete set of resolved forecasts")
    check({t["horizon"] for t in bundle["tasks"]} == set(HORIZONS), "forecast horizons differ")
    check(bundle["epoch"] == 1 and bundle["created_at"] == END, "unexpected fixture epoch")
    [miner] = bundle["weights"]
    feed = oracle(lambda: END)
    start_round = round_json(await feed.price_at(START), ASSET.decimals)
    for task in bundle["tasks"]:
        end_round = await feed.price_at(START + HORIZONS[task["horizon"]])
        expected_id = task_id(bundle["validator"], ASSET.symbol, task["horizon"], START)
        check(task["task_id"] == expected_id and task["feed"] == ASSET.feed and
              task["as_of"] == START and task["asset"] == ASSET.symbol and
              task["reference"] == start_round and task["realised"] == round_json(end_round, ASSET.decimals),
              "forecast price data differs from the offline fixture")
        [response] = task["responses"]
        check(response["miner"] == miner and response["error"] is None and response["forecast"] and response["signature"],
              "missing authenticated miner forecast")
    return verified.hash


async def grade(snapshot):
    key = signer()
    now = START
    clock = lambda: now
    with TemporaryDirectory() as temp:
        root = Path(temp)
        chain = SiltRound(snapshot, root / "bundles")
        check(any(n.hotkey == key.ss58_address and n.validator_permit for n in chain.directory),
              "validator lacks a finalized permit")
        async with aiohttp.ClientSession() as session:
            validator = Validator(settings=Settings(netuid=chain.netuid, assets_per_round=1,
                                  bundle_dir=chain.bundle_dir, seed=1), keypair=key, chain=chain,
                                  feeds={ASSET.symbol: oracle(clock)}, assets={ASSET.symbol: ASSET},
                                  store=Store(root / "forecast.sqlite"), session=session, clock=clock)
            check(await validator.run_round() == len(HORIZONS), "forecast round was incomplete")
            check(await validator.resolve() == 0, "a forecast resolved before its horizon")
            now = END
            check(await validator.resolve() == len(HORIZONS), "resolution was incomplete")
            bundle = await validator.run_epoch()
    check(bundle is not None, "validator produced no epoch")
    check(chain.grade is not None, "Silt did not acknowledge finalized weights")
    check(chain.request["bundle"] == bundle and chain.request["validator_hotkey"] == key.ss58_address and
          chain.request["commitment"] == chain.commitment, "upstream epoch changed after submission")
    export("graded.json", dict(**chain.request, grade=chain.grade))


if __name__ == "__main__":
    mode = sys.argv[1]
    if mode == "mine":
        asyncio.run(mine(sys.argv[2]))
    elif mode == "grade":
        asyncio.run(grade(json.load(sys.stdin)))
    elif mode == "verify":
        print(asyncio.run(verify(json.load(sys.stdin))))
    else:
        raise SystemExit("usage: stocktensor_worker.py mine VALIDATOR_HOTKEY | grade | verify")
