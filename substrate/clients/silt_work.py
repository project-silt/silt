"""Authenticated off-chain subnet jobs using enrolled Silt ML-DSA-65 work keys."""
from contextlib import closing, contextmanager
import hashlib
import ipaddress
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


# Silt v36 application encoding inside the opaque upstream neuron certificate.
# 0xf0 is private to this protocol. SW1 distinguishes our digest from a key.
def worker_endpoint_pin(genesis, netuid, miner, uid, host, port, tls_name, ca_der):
    address = ipaddress.ip_address(host)
    binding = {
        "domain": "silt/worker/tls-ca/v1", "suite": "TLS1.3/X25519MLKEM768/ML-DSA-65",
        "genesis": _hex32(genesis.removeprefix("0x")), "netuid": netuid,
        "miner": _hex32(miner), "uid": uid, "ip": str(address), "port": port,
        "tlsName": tls_name, "caSha384": hashlib.sha384(ca_der).hexdigest(),
    }
    digest = hashlib.sha384(json.dumps(binding, sort_keys=True, separators=(",", ":")).encode()).digest()
    return b"\xf0SW1" + digest


def enrolled_worker_endpoint(view, *, genesis, netuid, miner, uid, tls_name, ca_der):
    """Resolve only an endpoint whose finalized commitment matches the enrolled CA."""
    require(view and view.get("axon") and view.get("certificate"), "missing authenticated worker endpoint")
    _, axon = view["axon"]
    packed = bytes(axon["ip"])
    require(len(packed) == 16 and axon["ip_type"] in (4, 6), "invalid worker IP")
    if axon["ip_type"] == 4:
        require(packed[:12] == bytes(12), "invalid worker IPv4 encoding")
        packed = packed[12:]
    host = ipaddress.ip_address(packed)
    port = axon["port"]
    require(not host.is_unspecified and 0 < port <= 65535 and axon["protocol"] == 4,
            "invalid worker TCP endpoint")
    pin = worker_endpoint_pin(genesis, netuid, miner, uid, str(host), port, tls_name, ca_der)
    certificate = view["certificate"]
    require(certificate.get("algorithm") == pin[0] and certificate.get("public_key") == list(pin[1:]),
            "worker endpoint or trust anchor differs from finalized commitment")
    return str(host), port


def _digest(data):
    return hashlib.sha256(data).hexdigest()


def _request_id(message, context=b""):
    # The wallet signs the typed SCALE transcript; JSON is used only as a local database key.
    request = {**message, "result_sha256": None}
    return _digest(context + json.dumps(request, sort_keys=True, separators=(",", ":")).encode("ascii"))


class EnrolledGrading:
    """Bind signed work to an active validator, mechanism and surviving miner and validator UIDs."""

    domain = b"silt/enrolled-work/v1\0"

    def __init__(self, chain, asset, grantor, mechanism, grantor_uid, miner_uid):
        self.chain, self.asset = chain, list(asset)
        self.grantor = _hex32(grantor)
        require(type(mechanism) is int and 0 <= mechanism < 8, "invalid grading mechanism")
        require(all(type(uid) is int and 0 <= uid < 65535 for uid in (grantor_uid, miner_uid)),
                "invalid enrolled worker UID")
        self.mechanism, self.grantor_uid, self.miner_uid = mechanism, grantor_uid, miner_uid
        self.context = (self.domain + bytes.fromhex(grantor) + bytes([mechanism])
                        + grantor_uid.to_bytes(2, "little") + miner_uid.to_bytes(2, "little"))

    def verify(self, scope, block=None):
        require(self.chain.genesis.removeprefix("0x") == scope["genesis"], "wrong chain for work grant")
        block = block or self.chain.head()[1]
        base = {"asset": self.asset}
        require(self.chain.query({"Netuid": base}, block) == scope["netuid"], "wrong subnet for work grant")
        neurons = self.chain.query({"Neurons": base}, block) or []
        members = {n["uid"]: bytes(n["hotkey"]).hex() for n in neurons if n.get("hotkey")}
        require(members.get(self.grantor_uid) == self.grantor and members.get(self.miner_uid) == scope["miner"],
                "delegated work UID enrollment changed")
        lane = {**base, "mechanism": self.mechanism}
        epoch = self.chain.query({"MechanismEpoch": lane}, block)
        slots = epoch["members"] if epoch else []
        require(self.grantor_uid < len(slots) and slots[self.grantor_uid] and slots[self.grantor_uid]["permitted"],
                "validator lacks delegated work permit")
        self.verify_signer(scope, lane, block)
        return block

    def verify_signer(self, scope, lane, block):
        require(scope["validator"] == self.grantor, "unexpected work signer for enrolled validator")


class DelegatedGrading(EnrolledGrading):
    """A registered validator authorizes this work signer on one mechanism."""
    domain = b"silt/delegated-work/v1\0"

    def verify_signer(self, scope, lane, block):
        grant = self.chain.query({"MechWeightDelegate": {**lane, "hotkey": list(bytes.fromhex(self.grantor))}}, block)
        require(grant == list(bytes.fromhex(scope["validator"])), "no current finalized grant for this work signer")


class WorkChannel:
    """Supply expected identities from trusted finalized enrollment and keep one persistent DB per service."""

    def __init__(self, database, genesis, netuid, validator, miner, wallet="silt-wallet", *, delegation=None):
        require(str(database) not in ("", ":memory:"), "use a persistent SQLite database for replay checks")
        require(type(netuid) is int and 1 <= netuid < 2**64, "invalid subnet number")
        try:
            fd = os.open(database, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        except FileExistsError:
            pass
        else:
            os.close(fd)
        self.database, self.wallet = database, wallet
        self.delegation = delegation
        self.context = delegation.context if delegation else b""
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
            require(m["result_sha256"] is None and m["job_sha256"] == _digest(self.context + data), "job differs from the signed bytes")
        require(isinstance(proof, dict) and set(proof) == {"public_key", "signature"}
                and isinstance(proof["public_key"], str) and len(proof["public_key"]) == 3904
                and isinstance(proof["signature"], str) and len(proof["signature"]) == 6618,
                "wrong ML-DSA-65 proof size")
        local(self.wallet, "work-verify", data=packet)
        if self.delegation:
            self.delegation.verify(self.scope)
        return m

    def _sign(self, key, message):
        if self.delegation:
            self.delegation.verify(self.scope)
        proof = local(self.wallet, "work-sign", key, data={"message": message})
        return {"message": message, "proof": proof}

    def issue(self, key, job, lifetime=60):
        """The validator creates a unique request and records its expected answer."""
        require(type(lifetime) is int and 1 <= lifetime <= MAX_JOB_SECONDS, "invalid work lifetime")
        m = {**self.scope, "challenge": secrets.token_hex(32), "expires": int(time.time()) + lifetime,
             "job_sha256": _digest(self.context + job), "result_sha256": None}
        packet = self._sign(key, m)
        with self._journal(m["expires"]) as db:
            db.execute("INSERT INTO work_jobs VALUES ('validator',?,?,NULL)", (_request_id(m, self.context), m["expires"]))
        return packet

    def accept_job(self, packet, job):
        """The miner authenticates and claims a job once, before running it."""
        m = self._verify(packet, job, False)
        with self._journal(m["expires"]) as db:
            added = db.execute("INSERT OR IGNORE INTO work_jobs VALUES ('miner',?,?,NULL)",
                               (_request_id(m, self.context), m["expires"]))
            require(added.rowcount == 1, "job was already accepted")

    def answer(self, key, packet, job, result):
        """The miner may retry the identical answer after a delivery failure."""
        request = self._verify(packet, job, False)
        answer = {**request, "result_sha256": _digest(result)}
        rid = _request_id(request, self.context)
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

    def run_job(self, key, packet, job, perform):
        """Authenticate and claim the request before invoking the miner's application."""
        self.accept_job(packet, job)
        result = perform(job)
        require(isinstance(result, bytes), "worker result must be bytes")
        return self.answer(key, packet, job, result), result

    def accept_answer(self, packet, result, *, record=None):
        """Consume one answer and optionally persist its application receipt in the same SQLite transaction.

        record(db) must use the supplied connection and leave commit/rollback to the channel.
        """
        m = self._verify(packet, result, True)
        with self._journal(m["expires"]) as db:
            recorded = db.execute("UPDATE work_jobs SET result=? WHERE role='validator' AND id=? AND result IS NULL",
                                  (m["result_sha256"], _request_id(m, self.context)))
            require(recorded.rowcount == 1, "no outstanding request for this answer")
            if record is not None:
                record(db)
        return m["miner"]
