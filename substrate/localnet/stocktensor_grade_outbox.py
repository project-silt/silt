"""Preserve the exact signed epoch across Stocktensor's separate file and database writes."""
from contextlib import closing
import json
import sqlite3

from sdk_wallet import require


class GradeOutbox:
    def __init__(self, receipts, round_time):
        self.receipts = receipts
        self.key = (*receipts.lane, round_time)
        with closing(sqlite3.connect(receipts.database)) as db, db:
            db.execute("""CREATE TABLE IF NOT EXISTS stocktensor_grade_outbox (
                genesis TEXT, netuid TEXT, grader_uid INTEGER, miner_uid INTEGER, round_time INTEGER,
                validator TEXT NOT NULL, miner TEXT NOT NULL, payload TEXT NOT NULL,
                PRIMARY KEY (genesis,netuid,grader_uid,miner_uid,round_time))""")

    def staged(self):
        with closing(sqlite3.connect(self.receipts.database)) as db:
            row = db.execute("""SELECT validator,miner,payload FROM stocktensor_grade_outbox
                WHERE genesis=? AND netuid=? AND grader_uid=? AND miner_uid=? AND round_time=?""",
                self.key).fetchone()
        if row:
            require(row[:2] == self.receipts.accounts, "forecast slot was already credited to a different task or enrollment")
            return json.loads(row[2])

    def stage(self, bundle, jobs):
        payload = json.dumps(dict(bundle=bundle, jobs=jobs), sort_keys=True, separators=(",", ":"), allow_nan=False)
        with closing(sqlite3.connect(self.receipts.database)) as db, db:
            db.execute("INSERT INTO stocktensor_grade_outbox VALUES (?,?,?,?,?,?,?,?)",
                       (*self.key, *self.receipts.accounts, payload))

    def checkpoint(self):
        with closing(sqlite3.connect(self.receipts.database)) as db:
            return db.execute("""SELECT epoch,digest FROM stocktensor_score_heads
                WHERE genesis=? AND netuid=? AND validator=?""", (*self.key[:2], self.receipts.accounts[0])).fetchone()

    def legacy_archive(self, store, archive_dir):
        # A completed or interrupted pre-outbox run already wrote its signed archive.
        # Only use it with matching signed job receipts and matching scored database rows.
        epoch, _ = store.chain_head()
        recorded = self.checkpoint()
        candidates = [archive_dir / f"{n}.json" for n in (epoch + 1, epoch) if n > 0]
        archive = next((p for p in candidates if p.is_file()), None)
        if archive is None:
            require(recorded is None and epoch == 0 and store.count("bundled") == 0,
                    "completed epoch requires its matching signed bundle archive")
            return None
        bundle = json.loads(archive.read_bytes())
        with closing(sqlite3.connect(self.receipts.database)) as db:
            jobs = []
            for task in bundle["tasks"]:
                row = db.execute("""SELECT transcript FROM stocktensor_forecasts WHERE
                    genesis=? AND netuid=? AND grader_uid=? AND miner_uid=? AND validator=? AND miner=? AND task_id=?""",
                    (*self.receipts.lane, *self.receipts.accounts, task["task_id"])).fetchone()
                require(row is not None, "signed bundle is missing a matching forecast receipt")
                jobs.append(json.loads(row[0]))
        return dict(bundle=bundle, jobs=jobs)

    def reconcile_store(self, store, bundle, digest):
        epoch = bundle["epoch"]
        target = (epoch, digest)
        previous = (epoch - 1, bundle["prev"])
        recorded = self.checkpoint()
        head = store.chain_head()
        if recorded == target:
            require(head == target, "forecast store disagrees with the accepted score checkpoint; recover the matching store")
        else:
            require(recorded is None or recorded == previous, "assembled bundle conflicts with the accepted score checkpoint")
            # Upstream writes the head's epoch and hash in two separate transactions.
            require(head in (target, previous, (epoch, previous[1])), "assembled bundle conflicts with the forecast store head")
        for task in bundle["tasks"]:
            row = store.db.execute("SELECT * FROM tasks WHERE task_id=?", (task["task_id"],)).fetchone()
            require(row is not None and store._record(row).to_json() == task,
                    "forecast store disagrees with the accepted score checkpoint; recover the matching store")
            require((row["status"] == "bundled" and row["epoch"] == epoch)
                    or (recorded != target and row["status"] == "resolved" and row["epoch"] is None),
                    "forecast status disagrees with its signed epoch")
        if recorded != target:
            if store.count("resolved"):
                store.mark_bundled([task["task_id"] for task in bundle["tasks"]], epoch)
            if head != target:
                store.set_chain_head(epoch, digest)
            self.receipts.checkpoint(store, epoch, digest)
