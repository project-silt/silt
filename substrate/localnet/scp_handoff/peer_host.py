"""Run one private SCP signer. Only authenticated gateway traffic can deliver peer votes."""

import argparse
from collections import Counter
from contextlib import closing
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import queue
import subprocess
import threading
import time


def run(args):
    witness_pin = Path("/keys/witness-id")
    signer = subprocess.Popen(
        [
            "/bin/silt-scp-slots",
            "-handoff-config",
            "/keys/anchor.json",
            "-handoff-id",
            args.identity,
            "-handoff-seed",
            "/keys/seed",
            "-handoff-state",
            "/state/signer.json",
            *(["-handoff-witness-dir", "/witness"] if args.autonomous else []),
            *(["-handoff-existing-witness", witness_pin.read_text().strip()] if args.autonomous else []),
        ],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
        bufsize=1,
    )
    lock = threading.Lock()
    inbox = queue.Queue(maxsize=2048)
    enabled = threading.Event()
    outbound = {port: queue.Queue(maxsize=256 if args.autonomous else 0) for port in args.peer_port}
    events, errors = [], []
    received, delivered, phase_counts = Counter(), Counter(), Counter()
    proposal_channels = {port: queue.Queue(maxsize=16) for port in args.peer_port}

    def command(obj):
        try:
            inbox.put_nowait(json.dumps(obj, separators=(",", ":")) + "\n")
        except queue.Full as exc:
            raise OSError("signer input queue is busy") from exc

    def write_to_signer():
        try:
            while True:
                signer.stdin.write(inbox.get())
                signer.stdin.flush()
        except (BrokenPipeError, OSError):
            return

    threading.Thread(target=write_to_signer, daemon=True).start()

    proposals = None
    if args.sdk_socket:
        from proposal_relay import Proposals

        def forward(candidate):
            for channel in proposal_channels.values():
                if args.autonomous:
                    try:
                        channel.put_nowait(candidate)
                    except queue.Full:
                        continue  # The offline peer will pull certified blocks when it returns.
                else:
                    channel.put(candidate, timeout=3)

        proposals = Proposals(args.sdk_socket, command, forward)

    operator = None
    if args.autonomous:
        from operator_service import Operator
        operator = Operator(args, proposals, command)
        enabled.set()

    journal = None
    if args.retain_signer_log:
        journal = Path("/state/signer-events.jsonl").open("a", buffering=1)

        def heartbeat():
            with Path("/state/health.jsonl").open("a", buffering=1) as stream:
                while True:
                    with lock:
                        summary = dict(received=dict(received), delivered=dict(delivered),
                                       phases=dict(phase_counts), errors=errors[-8:])
                    summary.update(timeNs=time.time_ns(), signerExit=signer.poll(),
                                   inbox=inbox.qsize(), outbound={p:q.qsize() for p,q in outbound.items()})
                    if operator:
                        snapshot = operator.status()
                        summary.update({k:snapshot[k] for k in ("height", "head", "lastError")})
                    stream.write(json.dumps(summary, separators=(",", ":")) + "\n")
                    time.sleep(5)

        threading.Thread(target=heartbeat, daemon=True).start()

    def events_from_signer():
        for line in signer.stdout:
            item = json.loads(line)
            if journal:
                journal.write(json.dumps({"timeNs":time.time_ns(), "message":item}, separators=(",", ":")) + "\n")
            with lock:
                if item.get("event") == "started":
                    events[:] = [
                        e
                        for e in events
                        if e.get("event") in {"error", "ready"}
                        or e.get("height", 0) >= item["height"] - 1
                    ]
                if item.get("phase"):
                    phase_counts[item["phase"]] += 1
                # The controller needs the signed final vote and simple phase counts.
                # Transient nomination/ballot bytes are delivered only to other voters.
                summary = dict(item)
                if item.get("phase") != "externalize":
                    summary.pop("envelope", None)
                events.append(summary)
                if operator:
                    del events[:-128]
            if item.get("event") == "envelope":
                for channel in outbound.values():
                    try:
                        channel.put_nowait(item["envelope"])
                    except queue.Full:
                        continue
            if operator:
                try:
                    operator.event(item)
                except (ValueError, OSError) as exc:
                    with lock:
                        errors.append(str(exc))
            elif item.get("event") == "certificate":
                # This signer assembled its quorum from ballots received on its own
                # authenticated connections. Commit it locally before the next slot.
                command({"op": "advance", "certificate": item["certificate"]})

    def send_to_peer(port, proposal=False):
        while True:
            data = (proposal_channels if proposal else outbound)[port].get()
            if not proposal:
                enabled.wait()
            payload = json.dumps(data).encode()
            for attempt in range(25):
                try:
                    with closing(HTTPConnection("127.0.0.1", port, timeout=2)) as conn:
                        conn.request(
                            "POST", "/proposal" if proposal else "/votes", body=payload
                        )
                        response = conn.getresponse()
                        if response.status != 200:
                            raise OSError(f"peer returned {response.status}")
                        response.read()
                    if not proposal:
                        with lock:
                            delivered[port] += 1
                    break
                except (OSError, ValueError) as exc:
                    if attempt == 24:
                        with lock:
                            errors.append(str(exc))
                            del errors[:-64]
                    time.sleep(0.1)

    def handler(control):
        class PeerHTTP(BaseHTTPRequestHandler):
            def answer(self, status, obj):
                payload = json.dumps(obj, separators=(",", ":")).encode()
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)

            def do_GET(self):
                if operator and not control and self.path.startswith("/final/"):
                    number = self.path.removeprefix("/final/")
                    if number.isascii() and number.isdigit() and len(number) <= 10:
                        checkpoint = operator.archived(int(number))
                        return self.answer(200 if checkpoint else 404, checkpoint)
                if not control or self.path != "/status":
                    return self.answer(404, {})
                with lock:
                    result = dict(
                        events=([e for e in events if e.get("event") in {"ready","error"}][-8:] if operator else list(events)),
                        phaseCounts=dict(phase_counts),
                        received=dict(received),
                        sent=dict(delivered),
                        errors=list(errors),
                        approvedProposals=dict(proposals.counts) if proposals else {},
                    )
                if operator:
                    result["operator"] = operator.status()
                self.answer(200, result)

            def do_POST(self):
                try:
                    length = int(self.headers.get("Content-Length", "-1"))
                    limit = (
                        9_000_000
                        if (self.path == "/proposal" and proposals) or (operator and self.path.startswith("/attendance/"))
                        else 1_000_000
                    )
                    if not 0 <= length <= limit:
                        return self.answer(400, {})
                    data = json.loads(self.rfile.read(length))
                    if self.path == "/proposal" and proposals:
                        if operator:
                            if control:
                                return self.answer(404, {})
                            operator.accept(data, "peer")
                        else:
                            proposals.accept(data, "local" if control else "peer")
                    elif operator and operator.attendance and self.path.startswith("/attendance/"):
                        route = self.path.split("/")[-1]
                        if route not in {"inventory", "seal", "oldPage", "ack", "protect", "ackBatch", "protectBatch"}:
                            return self.answer(404,{})
                        if data.get("height") != operator.height or data.get("parent") != operator.head:
                            return self.answer(409,{})
                        return self.answer(200, operator.attendance.local(route,operator.height,operator.head,data))
                    elif (
                        control and not operator
                        and self.path == "/command"
                        and data.get("op")
                        in (
                            {"observe"}
                            if proposals
                            else {"start", "approve", "advance", "observe"}
                        )
                    ):
                        command(data)
                    elif control and self.path == "/hold":
                        enabled.clear()
                    elif control and self.path == "/enable":
                        enabled.set()
                    elif (
                        not control
                        and self.path == "/votes"
                        and set(data) == {"statement", "signature"}
                    ):
                        command(dict(op="deliver", envelope=data))
                        with lock:
                            received["envelopes"] += 1
                    else:
                        return self.answer(404, {})
                    self.answer(200, {})
                except (ValueError, TypeError, OSError) as exc:
                    self.answer(400, {"error": str(exc)})

            def log_message(self, *args):
                pass

        return PeerHTTP

    threading.Thread(target=events_from_signer, daemon=True).start()
    for port in outbound:
        threading.Thread(target=send_to_peer, args=(port,), daemon=True).start()
        if proposals:
            threading.Thread(
                target=send_to_peer, args=(port, True), daemon=True
            ).start()
    for port, control in ((30332, True), (30333, False)):
        server = ThreadingHTTPServer(("127.0.0.1", port), handler(control))
        threading.Thread(target=server.serve_forever, daemon=True).start()
    if operator:
        threading.Thread(target=operator.run, daemon=True).start()
    raise SystemExit(signer.wait())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("identity")
    parser.add_argument("--retain-signer-log", action="store_true")
    parser.add_argument("--peer-port", type=int, action="append", default=[])
    parser.add_argument("--sdk-socket")
    parser.add_argument("--empty-attendance", help="enable autonomous private outage rehearsal")
    parser.add_argument("--paged-witness", action="store_true")
    args = parser.parse_args()
    args.autonomous = bool(args.paged_witness or args.empty_attendance)
    run(args)
