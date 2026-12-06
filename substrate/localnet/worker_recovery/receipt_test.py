"""Run inside the Stocktensor PQ image with networking disabled."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from pathlib import Path
import sqlite3
import tempfile
import unittest

from sdk_wallet import local
from silt_work import WorkChannel
from stocktensor_pq_worker import ForecastReceipts, Store, encoded


class LogicalCredit(unittest.TestCase):
    def test_two_signed_challenges_race_for_one_forecast_slot(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            miner, grader = root / "miner.key", root / "grader.key"
            scope = dict(genesis="ab"*32, netuid=1, validator=local("silt-wallet", "keygen", grader)["account"],
                         miner=local("silt-wallet", "keygen", miner)["account"])
            slots = dict(**scope, graderUid=2, minerUid=1)
            sender = WorkChannel(root / "grader.db", **scope)
            receiver = WorkChannel(root / "miner.db", **scope)
            receipts = ForecastReceipts(sender, slots)
            task = dict(task_id="forecast", asset="NVDA", horizon="1h", as_of=1234)
            row = dict(**task, reference={"answer": "3"}, responses=[], feed="fixture", session="day",
                       realised=None, void=None)

            def exchange(_):
                request = sender.issue(grader, encoded(task))
                answer, result = receiver.run_job(miner, request, encoded(task), lambda _: b"result")
                receipt = dict(task=task, request=request, answer=answer)
                try:
                    sender.accept_answer(answer, result, record=lambda db: receipts.save(db, receipt, row))
                except sqlite3.IntegrityError:
                    return False
                return True

            with ThreadPoolExecutor(max_workers=2) as executor:
                self.assertCountEqual(executor.map(exchange, range(2)), [True, False])
            with closing(sqlite3.connect(sender.database)) as db:
                self.assertEqual(db.execute("SELECT COUNT(*) FROM stocktensor_forecasts").fetchone()[0], 1)
                counts = db.execute("SELECT COUNT(*),COUNT(result) FROM work_jobs WHERE role='validator'").fetchone()
                self.assertEqual(counts, (2, 1))
            self.assertEqual(receipts.lookup(task)[1], row)
            with self.assertRaisesRegex(ValueError, "different task or enrollment"):
                receipts.lookup(dict(task, task_id="another-id"))
            with self.assertRaisesRegex(ValueError, "different task or enrollment"):
                ForecastReceipts(sender, dict(slots, miner="ef"*32)).lookup(task)
            with closing(Store(root / "forecast.sqlite")) as store:
                receipts.restore(store)
                receipts.restore(store)
                self.assertEqual(store.count("pending"), 1)
                store.set_chain_head(1, "cd"*32)
                receipts.checkpoint(store, 1, "cd"*32)
                with self.assertRaisesRegex(ValueError, "already recorded"):
                    receipts.checkpoint(store, 1, "cd"*32)
            with closing(Store(root / "older.sqlite")) as older:
                with self.assertRaisesRegex(ValueError, "recover the matching store"):
                    receipts.restore(older)
                self.assertEqual(older.count("pending"), 0)


if __name__ == "__main__":
    unittest.main()
