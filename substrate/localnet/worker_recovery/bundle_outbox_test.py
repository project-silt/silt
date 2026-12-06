"""Check migration from a pre-outbox worker and refusal of inconsistent scored data."""
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import tempfile
from types import SimpleNamespace
import unittest

from stocktensor.bundle import TaskRecord
from stocktensor_pq_worker import ForecastReceipts, GradeOutbox, Store, START, configure, verify_jobs


class LegacyArchive(unittest.TestCase):
    def test_recover_archive_and_match_score_database(self):
        fixture = json.loads(Path("/fixture.json").read_bytes())
        grade = fixture["economicCredit"]
        bundle, jobs = grade["bundle"], grade["jobs"]
        scope = dict(genesis=fixture["genesis"].removeprefix("0x"), netuid=fixture["netuid"],
                     graderUid=2, minerUid=1, **fixture["enrolled"])
        configure(scope)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            chan = SimpleNamespace(database=root/"journal.sqlite", scope=scope)
            receipts = ForecastReceipts(chan, scope)
            outbox = GradeOutbox(receipts, START)
            with closing(Store(root/"forecast.sqlite")) as store, closing(sqlite3.connect(chan.database)) as db, db:
                for task in bundle["tasks"]:
                    job, = [j for j in jobs if j["task"]["task_id"] == task["task_id"]]
                    receipts.save(db, job, task)
                    store.add_task(TaskRecord(**task))
                    store.resolve(task["task_id"], task["realised"], task["void"],
                                  {k:float(v) for k,v in task["scores"].items()})
                db.commit()
                (root / "1.json").write_text(json.dumps(bundle))
                digest = grade["verifiedGrade"]["bundleHash"]
                legacy = outbox.legacy_archive(store, root)
                self.assertEqual(legacy["bundle"], bundle)
                verify_jobs(scope, legacy["jobs"], bundle)
                store.mark_bundled([t["task_id"] for t in bundle["tasks"]], 1)
                store._set("epoch", "1")  # Historical upstream writes the epoch and hash separately.
                outbox.reconcile_store(store, bundle, digest)
                outbox.stage(bundle, legacy["jobs"])
                self.assertEqual(outbox.staged(), legacy)
                self.assertEqual(store.chain_head(), (1,digest))
                self.assertEqual(store.count("bundled"), 3)
                with self.assertRaisesRegex(ValueError, "different task or enrollment"):
                    GradeOutbox(ForecastReceipts(chan, dict(scope, validator="12"*32)), START).staged()
                outbox.reconcile_store(store, bundle, digest)
                store.db.execute("UPDATE tasks SET scores='{}' WHERE task_id=?", (bundle["tasks"][0]["task_id"],))
                store.db.commit()
                with self.assertRaisesRegex(ValueError, "forecast store disagrees"):
                    outbox.reconcile_store(store, bundle, digest)


if __name__ == "__main__":
    unittest.main()
