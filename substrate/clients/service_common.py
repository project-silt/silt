"""Public RPC and locally held wallet keys for the SILT echo service example."""

import argparse
import base64
import hashlib
import http.client
import json
import subprocess
import sys
import time
from pathlib import Path
from urllib.parse import urlsplit

TERMS = b"SILT echo service v1: return the exact requested bytes, up to 65536 bytes."
LIMIT = 65536
FRAME_LIMIT = 192 * 1024
IO_TIMEOUT = 10


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(data):
    return hashlib.sha384(data).digest()


def encoded(data):
    return base64.b64encode(data).decode("ascii")


def decoded(value):
    data = base64.b64decode(value, validate=True)
    require(len(data) <= LIMIT, "service payload too large")
    return data


def read_file(path):
    with open(path, "rb") as stream:
        data = stream.read(LIMIT + 1)
    require(len(data) <= LIMIT, "service file exceeds 65536 bytes")
    return data


def object_id(value):
    require(isinstance(value, str) and len(value) == 64, "expected 32-byte object ID")
    raw = bytes.fromhex(value)
    require(len(raw) == 32, "invalid object ID")
    return list(raw)


def base_endpoint(url):
    p = urlsplit(url)
    require(
        p.scheme in ("http", "https")
        and p.hostname
        and not p.username
        and not p.password
        and p.path in ("", "/")
        and not p.query
        and not p.fragment,
        "expected a service origin",
    )
    return p


def http_json(origin, path, payload=None, max_size=FRAME_LIMIT, timeout=IO_TIMEOUT):
    p = base_endpoint(origin)
    cls = (
        http.client.HTTPSConnection
        if p.scheme == "https"
        else http.client.HTTPConnection
    )
    conn = cls(p.hostname, p.port, timeout=timeout)
    try:
        wire = isinstance(payload, bytes)
        data = payload if wire or payload is None else json.dumps(payload).encode()
        conn.request(
            "GET" if data is None else "POST",
            path,
            data,
            {
                "Content-Type": "application/octet-stream"
                if wire
                else "application/json"
            },
        )
        res = conn.getresponse()
        raw = res.read(max_size + 1)
        require(len(raw) <= max_size, "response exceeds configured limit")
        body = json.loads(raw)
        require(
            res.status == 200,
            str(body.get("error", "remote call failed"))
            if isinstance(body, dict)
            else "remote call failed",
        )
        return body
    finally:
        conn.close()


def parser(description):
    p = argparse.ArgumentParser(description=description)
    p.add_argument(
        "--submit-peer",
        help="public HTTP(S) origin of a validator to receive signed transactions from a leaf observer",
    )
    p.add_argument("--node", type=Path, required=True, help="silt-node executable")
    p.add_argument(
        "--genesis", type=Path, required=True, help="trusted local genesis file"
    )
    p.add_argument("--port", type=int, required=True, help="local public node RPC port")
    p.add_argument(
        "--key", type=Path, required=True, help="this participant’s local wallet seed"
    )
    p.add_argument("--timeout", type=int, default=90, help="finality wait in seconds")
    return p


class Wallet:
    def __init__(self, args):
        self.args = args
        # A Path parsed from "./silt-node" loses its leading "./". Prefer the
        # explicitly supplied file and still support executables found on PATH.
        self.binary = (
            str(args.node.resolve(strict=True))
            if args.node.is_file()
            else str(args.node)
        )
        require(1 <= args.timeout <= 3600, "timeout must be 1–3600 seconds")
        self.addr = self.run("address", "--key", args.key)
        self.account = self.addr["account"]
        self.genesis = self.run("genesis", "--genesis", args.genesis)
        self.rpc = f"http://127.0.0.1:{args.port}"
        self.height()

    def run(self, *args):
        result = subprocess.run(
            [self.binary, "wallet", *map(str, args)],
            text=True,
            capture_output=True,
            timeout=IO_TIMEOUT,
        )
        if result.returncode:
            raise ValueError(result.stderr.strip()[:512] or "wallet operation failed")
        return json.loads(result.stdout)

    def get(self, path):
        return http_json(self.rpc, path, max_size=16 * 1024 * 1024)

    def height(self):
        height = self.get("/chain")["finalized"]
        require(
            self.get(f"/block/{height}")["genesis"] == self.genesis,
            "public node has another genesis",
        )
        return height

    def row(self, kind, id_):
        h = self.height()
        target = object_id(id_)
        for k, v in self.get(f"/economy/{h}")[kind]:
            if k == target:
                return h, v
        raise ValueError(f"{kind} entry unavailable at finalized height {h}")

    def paid(self, service, fee="Native"):
        return self.send_call({"Service": service}, fee)

    def send_call(self, call, fee="Native", expected_nonce=None):
        action = {"Paid": {"fee": fee, "call": call}}
        try:
            preview = self.run(
                "preflight",
                "--port",
                self.args.port,
                "--account",
                self.account,
                "--genesis",
                self.args.genesis,
                "--action",
                json.dumps(action),
            )
        except ValueError as err:
            if isinstance(fee, dict) and "Grant" in fee:
                raise ValueError(
                    f"Sponsored preflight failed before signing. Check for a missing fee grant, changed nonce or expiry. {err}"
                ) from err
            raise
        require(
            preview["action"] == action and preview["genesis"] == self.genesis,
            "wallet preview changed the authorized action",
        )
        print(json.dumps({"preflight": preview}), file=sys.stderr, flush=True)
        nonce = preview["nonce"]
        if expected_nonce is not None:
            require(nonce == expected_nonce, "request nonce changed before signing")
        signed = self.run(
            "sign",
            "--key",
            self.args.key,
            "--genesis",
            self.args.genesis,
            "--nonce",
            nonce,
            "--action",
            json.dumps(action),
        )
        if self.args.submit_peer:
            pool = http_json(self.args.submit_peer, "/pool")
            require(
                pool["genesis"] == self.genesis,
                "submission peer advertises another genesis",
            )
            http_json(
                self.args.submit_peer, "/transaction", bytes.fromhex(signed["scale"])
            )
        else:
            self.run("submit", "--port", self.args.port, "--scale", signed["scale"])
        stop = time.monotonic() + self.args.timeout
        h = preview["finalized_height"] + 1
        while time.monotonic() < stop:
            top = self.height()
            while h <= top:
                receipts = self.get(f"/economy/{h}")["receipts"]
                if any(bytes(r["tx"]).hex() == signed["tx_id"] for r in receipts):
                    proof = self.run(
                        "receipt",
                        "--port",
                        self.args.port,
                        "--height",
                        h,
                        "--tx-id",
                        signed["tx_id"],
                    )
                    require(
                        proof["receipt"]["error"] is None,
                        "on-chain error: "
                        + bytes(proof["receipt"]["error"] or []).decode(),
                    )
                    return {
                        "height": h,
                        "hash": proof["block_hash"],
                        "nonce": nonce,
                        "tx": signed["tx_id"],
                        "fee": proof["receipt"]["fee"],
                        "fee_preview": preview["fee"],
                        "payment_preview": preview["payment"],
                    }
                h += 1
            time.sleep(0.25)
        raise TimeoutError(
            f"finality wait expired for submitted transaction {signed['tx_id']}"
        )

    def id(self, nonce, kind):
        return self.run(
            "service-id",
            "--genesis",
            self.args.genesis,
            "--account",
            self.account,
            "--nonce",
            nonce,
            "--kind",
            kind,
        )


def invoke(main):
    try:
        main()
    except (
        ValueError,
        OSError,
        subprocess.TimeoutExpired,
        http.client.HTTPException,
    ) as err:
        print(str(err), file=sys.stderr)
        raise SystemExit(1)
