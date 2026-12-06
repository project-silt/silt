"""Validate proposals against the signer's own SDK database over a private Unix socket."""

import base64
from collections import Counter
from contextlib import closing
import hashlib
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler
import json
import socket
from socketserver import UnixStreamServer
import sys
import threading

LIMIT = 8 * 1024 * 1024


def serve_sdk(path, operator=False):
    # This process shares only the local SDK's network namespace. Its socket
    # volume is mounted in precisely one signer. The unattended mode also allows
    # building and importing blocks through the local SDK verifier.
    class Handler(BaseHTTPRequestHandler):
        def do_POST(self):
            try:
                size = int(self.headers["Content-Length"])
                methods = {"/validate": "silt_privateScpValidateCandidate"}
                if operator:
                    methods.update({"/candidate": "silt_privateScpCandidate", "/import": "silt_privateScpImport",
                                    "/head": "chain_getFinalizedHead", "/archive": "certifiedArchive", "/queue": "attendanceQueue", "/wallet": "SiltScpApi_wallet_state"})
                if self.path not in methods or not 0 < size <= LIMIT:
                    raise ValueError("invalid candidate request")
                block = json.loads(self.rfile.read(size))
                def rpc(method, params):
                    with closing(HTTPConnection("127.0.0.1", 9944, timeout=8)) as conn:
                        conn.request("POST", "/", json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params)),
                                     {"Content-Type":"application/json"})
                        answer = json.loads(conn.getresponse().read())
                    if "error" in answer:
                        raise ValueError(answer["error"]["message"])
                    return answer["result"]
                if self.path == "/archive":
                    from archive_block import checkpoint
                    result = checkpoint(rpc, block[0])
                elif self.path == "/queue":
                    from operator_storage import queue_at
                    result = queue_at(rpc, block[0])
                elif self.path == "/wallet":
                    account, at = block
                    result = rpc("state_call", ["SiltScpApi_wallet_state",account,at])
                else:
                    result = rpc(methods[self.path], [block] if self.path == "/validate" else block)
                data, status = (result.encode() if self.path == "/validate" else json.dumps(result).encode()), 200
            except (ValueError, KeyError, OSError, TypeError):
                data, status = b"candidate validation failed", 400
            self.send_response(status)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *args):
            pass

    with UnixStreamServer(path, Handler) as server:
        server.serve_forever()


class LocalSDK(HTTPConnection):
    def __init__(self, socket_path):
        super().__init__("localhost", timeout=8)
        self.socket_path = socket_path

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(self.timeout)
        self.sock.connect(self.socket_path)


class Proposals:
    def __init__(self, socket_path, command, forward):
        self.socket_path = socket_path
        self.command, self.forward = command, forward
        self.lock = threading.Lock()
        self.height = 0
        self.known = set()
        self.counts = Counter()

    @staticmethod
    def check(candidate):
        if set(candidate) != {"height", "parent", "value", "header", "block"}:
            raise ValueError("incomplete proposal")
        height, value = candidate["height"], candidate["value"]
        raw = candidate["block"]
        if (
            not isinstance(height, int)
            or not isinstance(raw, str)
            or not raw.startswith("0x")
            or len(raw) > LIMIT
        ):
            raise ValueError("invalid proposal encoding")
        header = base64.b64decode(candidate["header"], validate=True)
        if (
            len(header) < 100
            or candidate["parent"] != header[:32].hex()
            or hashlib.blake2b(header, digest_size=32).hexdigest() != value
            or not raw.startswith("0x" + header.hex())
        ):
            raise ValueError("header disagrees with full proposal")
        prefix = header[32]
        mode = prefix & 3
        if mode == 3:
            width = (prefix >> 2) + 4
            header_height = (
                int.from_bytes(header[33 : 33 + width], "little")
                if width == 4
                else None
            )
        else:
            header_height = int.from_bytes(header[32 : 32 + (1 << mode)], "little") >> 2
        if height != header_height:
            raise ValueError("height disagrees with full proposal")
        return height, value, raw

    def accept(self, candidate, source, persist=None, resume=False):
        height, value, raw = self.check(candidate)
        with self.lock:
            if height < self.height:
                return
            if height == self.height and value in self.known:
                return
            if height == self.height and len(self.known) >= 16:
                raise ValueError("candidate limit reached")
            if not resume:
                with closing(LocalSDK(self.socket_path)) as sdk:
                    sdk.request("POST", "/validate", json.dumps(raw))
                    response = sdk.getresponse()
                    if response.status != 200 or response.read() != ("0x" + value).encode():
                        raise ValueError("proposal failed independent execution")
            if persist is not None:
                persist(candidate)
            if height != self.height:
                self.known.clear()
                self.height = height
            first = not self.known
            # The signer checks the height, parent and canonical header again.
            fields = {k: candidate[k] for k in ("height", "parent", "value", "header")}
            self.command(
                dict(
                    op="start" if first else "approve",
                    collectCertificate=True,
                    **fields,
                )
            )
            self.known.add(value)
            self.counts[source] += 1
        self.forward(candidate)


if __name__ == "__main__":
    serve_sdk(sys.argv[1], sys.argv[2:] == ["--operator"])
