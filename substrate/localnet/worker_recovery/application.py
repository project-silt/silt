"""Process boundaries for the real packaged Stocktensor miner and validator."""
import argparse
import asyncio
import json
from pathlib import Path
import secrets
import sys
import time

from stocktensor_pq_worker import ForecastReceipts, GradeOutbox, Store, PriceHistory, grade, mine, open_channel, encoded

STATE = Path("/state")
KEY = Path("/keys/active.key")


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("mine", "grade", "accept"))
    args = parser.parse_args()
    scope = json.loads(Path("/config/scope.json").read_bytes())
    if args.mode == "mine":
        history = PriceHistory.recent

        async def observe(self, *args, **kwargs):
            # The shipped HTTP handler has already committed the authenticated claim.
            (STATE / ("model-" + secrets.token_hex(10))).touch()
            if (STATE / "hold").exists():
                (STATE / "held").touch()
                while (STATE / "hold").exists():
                    await asyncio.sleep(0.05)
            return await history(self, *args, **kwargs)

        PriceHistory.recent = observe
        await mine(scope, KEY, STATE)
    elif args.mode == "grade":
        store = Store.add_task
        resolve = Store.resolve

        def barrier(point):
            gate = STATE / ("hold-" + point)
            if gate.exists():
                (STATE / ("reached-" + point)).touch()
                while gate.exists():
                    time.sleep(.025)

        def after(cls, method, point, when=lambda *args: True):
            original = getattr(cls, method)
            def call(self, *args):
                response = original(self, *args)
                if when(*args):
                    barrier(point)
                return response
            setattr(cls, method, call)

        after(GradeOutbox, "stage", "assembled")
        after(Store, "mark_bundled", "bundled")
        after(Store, "_set", "epoch-advanced", lambda k, v: k == "epoch")
        after(ForecastReceipts, "checkpoint", "score-checkpoint")

        def add_task(self, record):
            # Suspend immediately before the first write to upstream's forecast store.
            if (STATE / "hold").exists():
                path = STATE / "before-store.tmp"
                path.write_text(json.dumps({"taskId": record.task_id, "responses": record.responses}))
                path.replace(STATE / "before-store.json")
                while (STATE / "hold").exists():
                    time.sleep(0.05)
            return store(self, record)

        Store.add_task = add_task

        def resolve_task(self, task_id, realised, void, scores):
            result = resolve(self, task_id, realised, void, scores)
            # Upstream has committed this resolved task. Record which tasks it actually writes on each run.
            with (STATE / "resolution-writes.jsonl").open("a") as stream:
                stream.write(json.dumps(task_id) + "\n")
            if (STATE / "hold-after-resolution").exists():
                marker = STATE / "resolved-task.tmp"
                marker.write_text(json.dumps(task_id))
                marker.replace(STATE / "resolved-task.json")
                while (STATE / "hold-after-resolution").exists():
                    time.sleep(.05)
            return result

        Store.resolve = resolve_task
        await grade(scope, KEY, STATE, STATE / "journal")
    else:
        channel = open_channel(scope, STATE / "delivery.sqlite")
        reply = json.load(sys.stdin)
        (STATE / ("contender-" + secrets.token_hex(12))).touch()
        deadline = time.monotonic() + 30
        while not (STATE / "release-contenders").exists():
            if time.monotonic() > deadline:
                raise TimeoutError("grader contenders failed to synchronize")
            await asyncio.sleep(.02)
        try:
            print(json.dumps({"accepted": channel.accept_answer(reply["packet"], encoded(reply["response"]))}))
        except ValueError as exc:
            print(json.dumps({"refused": str(exc)}))


if __name__ == "__main__":
    asyncio.run(main())
