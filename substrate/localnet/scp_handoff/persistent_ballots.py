"""A live private signer mesh that certifies one caller-approved header at a time."""

from pathlib import Path
from types import SimpleNamespace
from queue import Queue, Empty
from threading import Event, Thread
import json
import tempfile
import time

from ballot_mesh import mesh


class PersistentBallots:
    def __init__(
        self,
        *,
        binary,
        anchor,
        seeds,
        prior_checkpoints=(),
        offline=(),
        sdk_links=None,
        gateway="silt-test:transport",
        app="python:3.12-slim-bookworm",
    ):
        self.opts = SimpleNamespace(
            binary=Path(binary),
            anchor=Path(anchor),
            seeds=Path(seeds),
            offline=list(offline),
            gateway=gateway,
            app=app,
            prior_checkpoints=None,
            sdk_links=sdk_links,
        )
        self.prior = list(prior_checkpoints)
        self.input = Queue()
        self.output = Queue()
        self.error = None
        self.receipt = None
        self.ready = Event()

    def __enter__(self):
        self.temp = tempfile.TemporaryDirectory(prefix="silt-live-ballots-")
        work = Path(self.temp.name)
        if self.prior:
            self.opts.prior_checkpoints = work / "prior.json"
            self.opts.prior_checkpoints.write_text(json.dumps(self.prior))

        def run():
            try:
                self.receipt = mesh(
                    self.opts,
                    work,
                    iter(self.input.get, None),
                    self.output.put,
                    self.ready.set,
                )
            except BaseException as error:
                self.error = error
                self.ready.set()

        self.worker = Thread(target=run)
        self.worker.start()
        if not self.ready.wait(100) or self.error is not None:
            self.input.put(None)
            self.worker.join()
            self.temp.cleanup()
            if self.error is not None:
                raise self.error
            raise TimeoutError("private signer mesh did not become ready")
        return self

    def certify(self, height, parent, value, header=None, block=None):
        """Wait until the configured quorum has externalized. Header is base64 SCALE."""
        if self.error is not None:
            raise self.error
        c = dict(height=height, parent=parent, value=value)
        if header is not None:
            c["header"] = header
        if self.opts.sdk_links:
            if not block:
                raise ValueError("the signers require the complete candidate")
            c["block"] = block
        self.input.put(c)
        deadline = time.monotonic() + 120
        while self.worker.is_alive() and time.monotonic() < deadline:
            try:
                certificate = self.output.get(timeout=0.2)
            except Empty:
                continue
            if certificate["slot"] != height or certificate["value"] != value:
                raise RuntimeError("mesh returned a different certificate")
            return certificate
        if self.error is not None:
            raise self.error
        raise RuntimeError("private signer mesh did not certify the candidate")

    def __exit__(self, kind, value, traceback):
        self.input.put(None)
        self.worker.join()
        self.temp.cleanup()
        if kind is None and self.error is not None:
            raise self.error
