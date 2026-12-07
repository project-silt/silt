"""Run in the pinned offline v11 worker image with a public rehearsal receipt."""
import asyncio
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from unittest.mock import patch

import stocktensor_worker as bridge


async def exercise(receipt, disposition):
    work = receipt["upstream"]
    miner = work["miner_uid"]
    request_path = Path("/receipt/weight-request.json")
    ack_path = Path("/callback/weight-result.json")
    for path in (request_path, ack_path):
        path.unlink(missing_ok=True)
    with TemporaryDirectory() as tmp:
        directory = Path(tmp)
        (directory / "latest.json").write_text(json.dumps(work["bundle"]))
        chain = bridge.SiltRound(dict(netuid=receipt["netuid"], directory_block=work["serve"]["block"],
                                      neurons=[dict(uid=miner, hotkey=work["miner_hotkey"],
                                                    endpoint="127.0.0.1:8091", validator_permit=False)]), directory)
        async def submit():
            return await chain.set_weights(receipt["netuid"], [miner], [work["score"]])

        with patch.object(bridge, "FINALITY_TIMEOUT_SECONDS", 0.4):
            pending = asyncio.create_task(submit())
            while not request_path.exists() and not pending.done():
                await asyncio.sleep(.005)
            assert request_path.exists() and not pending.done() and chain.grade is None
            request = json.loads(request_path.read_text())
            try:
                await submit()
            except ValueError as exc:
                assert "second weight submission" in str(exc)
            else:
                raise AssertionError("duplicate weight request accepted")
            assert json.loads(request_path.read_text()) == request

            if disposition == "timeout":
                try:
                    await pending
                except TimeoutError:
                    assert chain.grade is None and not ack_path.exists()
                else:
                    raise AssertionError("unacknowledged weight returned success")
                return
            ack = dict(finalized=disposition == "accept", verification=work["verification"],
                       directoryBlock=work["serve"]["block"], grade=receipt["receipts"]["grade"])
            ack_path.write_text(json.dumps(ack))
            assert await pending is ack["finalized"]
            assert chain.grade == (ack["grade"] if ack["finalized"] else None)


async def main():
    receipt = json.loads(Path(sys.argv[1]).read_text())
    for disposition in ("reject", "timeout", "accept"):
        await exercise(receipt, disposition)
    print("Confirmed pending, rejected, timed-out and finalized weights; duplicate requests refused.")


if __name__ == "__main__":
    asyncio.run(main())
