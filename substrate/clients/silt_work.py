"""Authenticated off-chain subnet jobs using enrolled Silt ML-DSA-65 work keys."""
from contextlib import closing, contextmanager
import hashlib
import json
import os
import re
import secrets
import sqlite3
import time

from sdk_wallet import local, require

MAX_JOB_SECONDS = 900
_FIELDS = {"genesis", "netuid", "validator", "miner", "challenge", "expires", "job_sha256", "result_sha256"}


def _hex32(value):
    require(isinstance(value, str) and re.fullmatch("[0-9a-f]{64}", value),
            "expected a lowercase 32-byte hex identifier")
    return value


def _digest(data):
    return hashlib.sha256(data).hexdigest()


def _request_id(message):
    # The wallet signs the typed SCALE transcript; JSON is used only as a local database key.
    request = {**message, "result_sha256": None}
    return _digest(json.dumps(request, sort_keys=True, separators=(",", ":")).encode("ascii"))


class WorkChannel:
    """Supply expected identities from trusted finalized enrollment and keep one persistent DB per service."""

    def __init__(self, database, genesis, netuid, validator, miner, wallet="silt-wallet"):
        require(str(database) not in ("", ":memory:"), "use a persistent SQLite database for replay checks")
        require(type(netuid) is int and 1 <= netuid < 2**64, "invalid subnet number")
        try:
            fd = os.open(database, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        except FileExistsError:
            pass
        else:
            os.close(fd)
        self.database, self.wallet = database, wallet
        self.scope = {"genesis": _hex32(genesis.removeprefix("0x")), "netuid": netuid,
                      "validator": _hex32(validator), "miner": _hex32(miner)}
        with closing(sqlite3.connect(database)) as db, db:
            db.execute("CREATE TABLE IF NOT EXISTS work_clock (id INTEGER PRIMARY KEY, latest INTEGER NOT NULL)")
            db.execute("INSERT OR IGNORE INTO work_clock VALUES (1,0)")
            db.execute("""CREATE TABLE IF NOT EXISTS work_jobs (
                role TEXT NOT NULL, id TEXT NOT NULL, expires INTEGER NOT NULL, result TEXT,
                PRIMARY KEY (role,id))""")
            db.execute("CREATE INDEX IF NOT EXISTS work_expiry ON work_jobs(expires)")

    @contextmanager
    def _journal(self, expires):
        with closing(sqlite3.connect(self.database)) as db, db:
            db.execute("BEGIN IMMEDIATE")
            # Persist the high-water time alongside pruning so a clock rollback cannot revive a removed job.
            now = max(int(time.time()), db.execute("SELECT latest FROM work_clock WHERE id=1").fetchone()[0])
            db.execute("UPDATE work_clock SET latest=? WHERE id=1", (now,))
            db.execute("DELETE FROM work_jobs WHERE expires<=?", (now,))
            # A rejection rolls back job changes while keeping the trusted time observation.
            db.execute("SAVEPOINT work_action")
            try:
                require(now < expires <= now + MAX_JOB_SECONDS, "work challenge has expired or exceeds the time limit")
                yield db
            except BaseException:
                db.execute("ROLLBACK TO work_action")
                db.commit()
                raise

    def _verify(self, packet, data, response):
        require(isinstance(packet, dict) and set(packet) == {"message", "proof"}, "invalid work packet")
        m, proof = packet["message"], packet["proof"]
        require(isinstance(m, dict) and set(m) == _FIELDS and type(m["netuid"]) is int
                and all(m[k] == v for k, v in self.scope.items()), "wrong chain, subnet or enrolled work accounts")
        _hex32(m["challenge"])
        _hex32(m["job_sha256"])
        require(type(m["expires"]) is int and 0 < m["expires"] < 2**63, "invalid work deadline")
        if response:
            require(_hex32(m["result_sha256"]) == _digest(data), "result differs from the signed bytes")
        else:
            require(m["result_sha256"] is None and m["job_sha256"] == _digest(data), "job differs from the signed bytes")
        require(isinstance(proof, dict) and set(proof) == {"public_key", "signature"}
                and isinstance(proof["public_key"], str) and len(proof["public_key"]) == 3904
                and isinstance(proof["signature"], str) and len(proof["signature"]) == 6618,
                "wrong ML-DSA-65 proof size")
        local(self.wallet, "work-verify", data=packet)
        return m

    def _sign(self, key, message):
        proof = local(self.wallet, "work-sign", key, data={"message": message})
        return {"message": message, "proof": proof}

    def issue(self, key, job, lifetime=60):
        """The validator creates a unique request and records its expected answer."""
        require(type(lifetime) is int and 1 <= lifetime <= MAX_JOB_SECONDS, "invalid work lifetime")
        m = {**self.scope, "challenge": secrets.token_hex(32), "expires": int(time.time()) + lifetime,
             "job_sha256": _digest(job), "result_sha256": None}
        packet = self._sign(key, m)
        with self._journal(m["expires"]) as db:
            db.execute("INSERT INTO work_jobs VALUES ('validator',?,?,NULL)", (_request_id(m), m["expires"]))
        return packet

    def accept_job(self, packet, job):
        """The miner authenticates and claims a job once, before running it."""
        m = self._verify(packet, job, False)
        with self._journal(m["expires"]) as db:
            added = db.execute("INSERT OR IGNORE INTO work_jobs VALUES ('miner',?,?,NULL)",
                               (_request_id(m), m["expires"]))
            require(added.rowcount == 1, "job was already accepted")

    def answer(self, key, packet, job, result):
        """The miner may retry the identical answer after a delivery failure."""
        request = self._verify(packet, job, False)
        answer = {**request, "result_sha256": _digest(result)}
        rid = _request_id(request)
        with self._journal(request["expires"]) as db:
            prior = db.execute("SELECT result FROM work_jobs WHERE role='miner' AND id=?", (rid,)).fetchone()
            require(prior is not None and prior[0] in (None, answer["result_sha256"]),
                    "job was never accepted or already has a different answer")
        # Unlock and sign without holding the SQLite writer lock, then recheck before returning the proof.
        signed = self._sign(key, answer)
        with self._journal(request["expires"]) as db:
            recorded = db.execute("""UPDATE work_jobs SET result=? WHERE role='miner'
                                     AND id=? AND (result IS NULL OR result=?)""",
                                  (answer["result_sha256"], rid, answer["result_sha256"]))
            require(recorded.rowcount == 1, "job was never accepted or already has a different answer")
        return signed

    def accept_answer(self, packet, result):
        """The validator accepts a result once for an outstanding request it issued."""
        m = self._verify(packet, result, True)
        with self._journal(m["expires"]) as db:
            recorded = db.execute("UPDATE work_jobs SET result=? WHERE role='validator' AND id=? AND result IS NULL",
                                  (m["result_sha256"], _request_id(m)))
            require(recorded.rowcount == 1, "no outstanding request for this answer")
        return m["miner"]
