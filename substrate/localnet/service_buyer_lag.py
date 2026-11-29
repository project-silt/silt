"""Run the stock buyer twice against an RPC fixture that lags a provider acknowledgement."""

import argparse
import hashlib
import json
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from handoff import require

ROOT = Path(__file__).resolve().parents[2]


def run(binary, spec, folder):
    def wallet(*args):
        return json.loads(
            subprocess.check_output([binary, "wallet", *map(str, args)], text=True)
        )

    genesis = wallet("genesis", "--genesis", spec)

    def key(name):
        path = folder / (name + ".key")
        account = subprocess.check_output([binary, "keygen", path], text=True).strip()
        return path, account

    buyer_key, buyer = key("buyer")
    provider_key, provider = key("provider")
    order, offer, tx = "11" * 32, "22" * 32, "33" * 32
    artifact, attestation = folder / "file.bin", folder / "attestation.json"
    artifact.write_bytes(b"Previously delivered and downloaded.")
    result = hashlib.sha384(artifact.read_bytes()).hexdigest()
    vote = wallet(
        "attest-file",
        "--key",
        provider_key,
        "--genesis",
        spec,
        "--order",
        order,
        "--file",
        artifact,
    )["vote"]
    attestation.write_text(json.dumps(vote))
    purchase = {
        "buyer": list(bytes.fromhex(buyer)),
        "provider": list(bytes.fromhex(provider)),
        "offer": list(bytes.fromhex(offer)),
        "request": list(bytes.fromhex(result)),
        "deadline": 9,
    }
    state = {"head": 7, "posts": 0, "retriesBelowHeight": 0, "receiptBeforeFinality": 0}

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def send(self, body):
            raw = json.dumps(body).encode()
            self.send_response(200)
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self):
            if self.path == "/chain":
                if state["posts"] and state["head"] < 8:
                    state["retriesBelowHeight"] += 1
                self.send({"finalized": state["head"]})
            elif self.path in ("/block/7", "/block/8"):
                h = int(self.path[-1])
                self.send(
                    {"genesis": genesis, "hash": f"{h:064x}", "stateRoot": "00" * 32}
                )
            elif self.path == "/economy/7":
                self.send(
                    {
                        "purchases": [[list(bytes.fromhex(order)), purchase]],
                        "receipts": [],
                    }
                )
            elif self.path == "/economy/8":
                if state["head"] < 8:
                    state["receiptBeforeFinality"] += 1
                self.send(
                    {
                        "purchases": [],
                        "receipts": [
                            {
                                "tx": list(bytes.fromhex(tx)),
                                "error": None,
                                "account": list(bytes.fromhex(provider)),
                            }
                        ],
                    }
                )
            else:
                self.send_error(404)

        def do_POST(self):
            if self.path != "/settle":
                self.send_error(404)
                return
            request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            wallet(
                "verify-acceptance",
                "--genesis",
                spec,
                "--order",
                order,
                "--buyer",
                buyer,
                "--result",
                result,
                "--vote",
                json.dumps(request["acceptance"]),
            )
            state["posts"] += 1
            self.send({"height": 8, "tx": tx})

        def log_message(self, fmt, *args):
            pass

    httpd = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    try:
        port = httpd.server_port
        record = folder / "order.json"
        record.write_text(
            json.dumps(
                {
                    "genesis": genesis,
                    "buyer": buyer,
                    "provider": provider,
                    "offer": offer,
                    "order": order,
                    "request": result,
                    "endpoint": f"http://127.0.0.1:{port}",
                    "purchase": {"height": 7},
                }
            )
        )
        cmd = [
            sys.executable,
            ROOT / "substrate/clients/service_buyer.py",
            "--node",
            binary,
            "--genesis",
            spec,
            "--port",
            str(port),
            "--key",
            buyer_key,
            "--timeout",
            "1",
            "accept",
            "--record",
            record,
            "--file",
            artifact,
            "--attestation",
            attestation,
        ]
        first = subprocess.run(cmd, capture_output=True, text=True, timeout=8)
        require(
            first.returncode != 0
            and "waiting for local finality at 8" in first.stderr
            and tx in first.stderr,
            "buyer did not report a recoverable timeout with the provider transaction",
        )
        sidecar = json.loads((folder / "order.json.settlement.json").read_bytes())
        require(
            sidecar == {"genesis": genesis, "order": order, "height": 8, "tx": tx},
            "incorrect saved acknowledgement",
        )
        state["head"] = 8
        resumed = json.loads(subprocess.check_output(cmd, text=True, timeout=8))
        require(
            resumed["tx"] == tx
            and resumed["order"] == order
            and resumed["height"] == 8,
            "receipt verification failed",
        )
        require(
            state["posts"] == 1
            and state["receiptBeforeFinality"] == 0
            and state["retriesBelowHeight"] >= 2,
            "buyer resubmitted to the provider or queried a receipt before finality",
        )
        return {
            "scope": "lagged loopback RPC fixture; stock buyer CLI and native ML-DSA signatures",
            "genesis": genesis,
            "providerAcknowledgedHeight": 8,
            "buyerFinalizedAtTimeout": 7,
            "buyerFinalizedAtRetry": 8,
            "providerSubmissions": state["posts"],
            "prematureReceiptLookups": state["receiptBeforeFinality"],
            "pollsWhileBehind": state["retriesBelowHeight"],
            "resumedReceipt": resumed,
        }
    finally:
        httpd.shutdown()
        httpd.server_close()
        thread.join()


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--node", type=Path, required=True)
    p.add_argument("--report", type=Path, required=True)
    p.add_argument(
        "--spec", type=Path, default=ROOT / "packages/silt-testnet/testnet-spec.json"
    )
    a = p.parse_args()
    if a.report.exists():
        p.error("choose a fresh report")
    with tempfile.TemporaryDirectory(prefix="silt-lagged-buyer-") as tmp:
        outcome = run(
            a.node.resolve(strict=True), a.spec.resolve(strict=True), Path(tmp)
        )
    with a.report.open("x") as f:
        json.dump(outcome, f, indent=2)
        f.write("\n")
    print("Buyer resumed the saved receipt with one provider submission.")
