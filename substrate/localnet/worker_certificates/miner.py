"""Run the shipped Stocktensor miner with a controllable, offline price-history input."""

import asyncio
import json
from pathlib import Path
import time

from aiohttp import web
from neurons.miner import HISTORY_WINDOW
from stocktensor.history import PriceHistory

from stocktensor_pq_worker import ASSET, START, configure, miner_app, open_channel, oracle

STATE = Path("/state")


async def main():
    scope = json.loads(Path("/scope.json").read_bytes())
    configure(scope)
    cache = PriceHistory(oracle(lambda: START))
    calls = 0

    async def history(symbol, as_of):
        nonlocal calls
        assert symbol == ASSET.symbol and as_of == START
        calls += 1
        seq = calls
        (STATE / f"accepted-{seq}").write_text(str(time.time()))
        # This callback is reached only after the actual miner has authenticated
        # the job and claimed its challenge in its persistent journal.
        while not (STATE / f"release-{seq}").exists():
            await asyncio.sleep(0.05)
        series = await cache.recent(as_of - HISTORY_WINDOW)
        return [(t, price / 10**ASSET.decimals) for t, price in series if t <= as_of]

    channel = open_channel(scope, STATE / "jobs.sqlite")
    app = miner_app(scope, Path("/miner.key"), channel, history, clock=lambda: START)
    runner = web.AppRunner(app)
    await runner.setup()
    try:
        await web.TCPSite(runner, "127.0.0.1", 8080).start()
        (STATE / "ready").touch()
        await asyncio.Event().wait()
    finally:
        await runner.cleanup()


if __name__ == "__main__":
    asyncio.run(main())
