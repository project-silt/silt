"""Autonomous private operator. Signed SCP finality and the local SDK gate every import."""

import base64
from contextlib import closing
from http.client import HTTPConnection
import json
from pathlib import Path
import sqlite3
import threading
import time

from proposal_relay import LIMIT, LocalSDK


class Operator:
    def __init__(self, args, proposals, command):
        self.args, self.proposals, self.command = args, proposals, command
        anchor = json.loads(Path("/keys/anchor.json").read_bytes())
        self.ids = sorted(anchor["publicKeys"])
        self.attendance = None
        self.open_round = None
        self.certify_after = 0
        if args.paged_witness:
            from operator_attendance import Attendance

            self.attendance = Attendance(
                args.peer_port, anchor["threshold"], anchor["publicKeys"]
            )
        self.lock = threading.RLock()
        self.db = sqlite3.connect("/state/blocks.sqlite", check_same_thread=False)
        self.db.execute(
            "CREATE TABLE IF NOT EXISTS candidates (hash TEXT PRIMARY KEY, height INTEGER, data TEXT)"
        )
        self.db.execute(
            "CREATE TABLE IF NOT EXISTS final (height INTEGER PRIMARY KEY, hash TEXT, certificate TEXT)"
        )
        self.height, self.head, self.pending = 0, None, None
        self.checkpoint = (0, None)
        self.awaiting = False
        self.fetched = []
        self.produced = []
        self.last_error = ""
        self.proposed_at = time.monotonic()

    def sdk(self, path, params):
        with closing(LocalSDK(self.args.sdk_socket)) as conn:
            conn.request("POST", path, json.dumps(params))
            response = conn.getresponse()
            data = response.read(LIMIT + 1)
            if response.status != 200 or len(data) > LIMIT:
                raise ValueError("local SDK refused " + path)
            return json.loads(data)

    def persist(self, candidate):
        with self.db:
            self.db.execute(
                "INSERT OR IGNORE INTO candidates VALUES(?,?,?)",
                (candidate["value"], candidate["height"], json.dumps(candidate)),
            )

    def accept(self, candidate, source):
        with self.lock:
            if (
                candidate["height"] != self.height + 1
                or candidate["parent"] != self.head
                or self.awaiting
            ):
                return
            if (
                self.pending
                and not self.proposals.known
                and candidate["value"] != self.pending
            ):
                return
            self.proposals.accept(candidate, source, self.persist)

    def archived(self, height):
        with self.lock:
            row = self.db.execute(
                "SELECT c.data, f.certificate FROM final f JOIN candidates c ON c.hash=f.hash "
                "WHERE f.height=?",
                (height,),
            ).fetchone()
            return [json.loads(v) for v in row] if row else None

    def finish(self, candidate, cert):
        h, value, _ = self.proposals.check(candidate)
        if (
            h != self.height + 1
            or candidate["parent"] != self.head
            or cert["slot"] != h
            or cert["value"] != value
        ):
            raise ValueError("certificate does not extend the signer checkpoint")
        # Import verifies complete block execution, the anchored quorum and the certificate.
        # SDK import is idempotent. Recover the body first if either local process restarts.
        if self.proposals.height == h and value not in self.proposals.known:
            # Approve independently before importing a peer certificate for an alternate value.
            self.proposals.accept(candidate, "peer", self.persist)
        if (
            self.sdk(
                "/import", [candidate["block"], "0x" + json.dumps(cert).encode().hex()]
            )
            != "0x" + value
        ):
            raise ValueError("SDK imported a different block")
        if self.pending == value and self.proposals.height < h:
            # Recover a lost primary disk from the signer's pinned witness and the certified body.
            self.proposals.accept(candidate, "restart", self.persist, resume=True)
        with self.db:
            self.db.execute(
                "INSERT OR IGNORE INTO candidates VALUES(?,?,?)",
                (value, h, json.dumps(candidate)),
            )
            self.db.execute(
                "INSERT OR IGNORE INTO final VALUES(?,?,?)",
                (h, value, json.dumps(cert)),
            )
            if (
                self.db.execute(
                    "SELECT hash FROM final WHERE height=?", (h,)
                ).fetchone()[0]
                != value
            ):
                raise ValueError("conflicting local certificate")
        active = self.proposals.height == h and value in self.proposals.known
        self.command(
            dict(
                op="advance" if active else "observe",
                header=candidate["header"],
                certificate=cert,
            )
        )
        self.awaiting = True

    def event(self, item):
        with self.lock:
            event = item["event"]
            if event in ("ready", "advanced", "observed"):
                self.height, self.head = item["height"], item["head"]
                self.checkpoint = (self.height,self.head)
                self.last_error = ""
                self.pending = item.get("pending")
                self.awaiting = False
                self.proposed_at = time.monotonic()
            if (
                event == "certificate"
                and not self.awaiting
                and item["height"] == self.height + 1
            ):
                cert = item["certificate"]
                row = self.db.execute(
                    "SELECT data FROM candidates WHERE hash=?", (cert["value"],)
                ).fetchone()
                if row:
                    self.finish(json.loads(row[0]), cert)
            if event == "error":
                self.last_error = item.get("error", str(item))
                self.awaiting = False

    def fetch(self, port, height):
        with closing(HTTPConnection("127.0.0.1", port, timeout=0.75)) as conn:
            conn.request("GET", f"/final/{height}")
            response = conn.getresponse()
            data = response.read(LIMIT + 1)
            if response.status == 200 and len(data) <= LIMIT:
                return json.loads(data)
        return None

    def tick(self):
        with self.lock:
            height = self.height + 1
            if not self.head or self.awaiting:
                return
            local = self.archived(height)
            if not local and self.sdk("/head", []) != "0x" + self.head:
                local = self.sdk("/archive", [height])
            if self.pending and self.proposals.height < height:
                row = self.db.execute(
                    "SELECT data FROM candidates WHERE hash=?", (self.pending,)
                ).fetchone()
                if row:
                    # The signer itself reported this durable pending hash. This exact block
                    # was independently executed and persisted before its first nomination.
                    self.proposals.accept(json.loads(row[0]), "restart", resume=True)
            if local:
                self.finish(*local)
                return
        if self.attendance and height > 400001 and self.open_round != height:
            window = self.attendance.local("open", height - 1, self.head)
            self.certify_after = window["certifyUntil"] / 1000
            self.open_round = height
        for port in self.args.peer_port:
            try:
                remote = self.fetch(port, height)
                if remote:
                    with self.lock:
                        if height == self.height + 1 and not self.awaiting:
                            self.finish(*remote)
                            self.fetched.append(height)
                    return
            except (OSError, ValueError) as exc:
                self.last_error = str(exc)
        with self.lock:
            if (
                height != self.height + 1
                or self.awaiting
                or self.proposals.height >= height
            ):
                return
            if self.attendance and time.time() <= self.certify_after:
                return
            rank = (self.ids.index(self.args.identity) - (height - 400001)) % len(
                self.ids
            )
            if time.monotonic() - self.proposed_at < rank * 4:
                return
            parent = self.head
        inherent = self.args.empty_attendance
        if self.attendance:
            queue = self.sdk("/queue", ["0x" + parent]) if height > 400001 else None
            inherent = self.attendance.build(height - 1, parent, queue)
        with self.lock:
            if (
                height != self.height + 1
                or self.awaiting
                or self.proposals.height >= height
            ):
                return
            result = self.sdk("/candidate", ["0x" + parent, inherent])
            candidate = dict(
                height=result["height"],
                parent=self.head,
                value=result["hash"][2:],
                header=base64.b64encode(bytes.fromhex(result["header"][2:])).decode(),
                block=result["block"],
            )
            self.accept(candidate, "local")
            self.produced.append(height)

    def run(self):
        while True:
            try:
                self.tick()
            except (OSError, ValueError, KeyError, TypeError) as exc:
                self.last_error = str(exc)
            time.sleep(0.25)

    def status(self):
        height, head = self.checkpoint
        return dict(height=height,head=head,fetched=self.fetched[-50:],produced=self.produced[-50:],
                    lastError=self.last_error)
