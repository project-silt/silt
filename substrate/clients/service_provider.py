"""Publish a one-file echo service, operate its HTTP endpoint, or close the offer."""

import json
import secrets
import tempfile
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from service_common import (
    FRAME_LIMIT,
    IO_TIMEOUT,
    TERMS,
    Wallet,
    base_endpoint,
    decoded,
    digest,
    encoded,
    invoke,
    object_id,
    parser,
    require,
)


class Provider:
    def __init__(self, wallet, offer):
        self.wallet = wallet
        self.offer = object_id(offer)
        _, record = wallet.row("offers", offer)
        require(
            bytes(record["provider"]).hex() == wallet.account
            and bytes(record["terms"]) == digest(TERMS),
            "offer does not belong to this echo provider",
        )
        self.challenges = {}

    def handle(self, path, body):
        w = self.wallet
        order = body["order"]
        height, p = w.row("purchases", order)
        require(
            p["offer"] == self.offer
            and bytes(p["provider"]).hex() == w.account
            and height < p["deadline"],
            "order is unavailable or too late for delivery",
        )
        buyer = bytes(p["buyer"]).hex()
        if path == "/challenge":
            now = time.monotonic()
            self.challenges = {k: v for k, v in self.challenges.items() if v[1] > now}
            require(len(self.challenges) < 128, "challenge capacity reached")
            challenge = secrets.token_hex(32)
            self.challenges[challenge] = (order, now + 30)
            return {"order": order, "challenge": challenge, "ttl_seconds": 30}
        if path == "/file":
            challenge = body["challenge"]
            pending = self.challenges.get(challenge)
            require(
                pending and pending[0] == order and pending[1] > time.monotonic(),
                "unknown or expired download challenge",
            )
            file = decoded(body["request"])
            require(
                digest(file) == bytes(p["request"]),
                "request differs from buyer commitment",
            )
            w.run(
                "verify-access",
                "--genesis",
                w.args.genesis,
                "--order",
                order,
                "--buyer",
                buyer,
                "--challenge",
                challenge,
                "--vote",
                json.dumps(body["authorization"]),
            )
            del self.challenges[challenge]
            with tempfile.TemporaryDirectory() as d:
                path = Path(d) / "result"
                path.write_bytes(file)
                attestation = w.run(
                    "attest-file",
                    "--key",
                    w.args.key,
                    "--genesis",
                    w.args.genesis,
                    "--order",
                    order,
                    "--file",
                    path,
                )
            return {
                "order": order,
                "file": encoded(file),
                "attestation": attestation["vote"],
            }
        if path == "/settle":
            # Published echo terms determine the result commitment in advance.
            result = bytes(p["request"]).hex()
            acceptance = body["acceptance"]
            w.run(
                "verify-acceptance",
                "--genesis",
                w.args.genesis,
                "--order",
                order,
                "--buyer",
                buyer,
                "--result",
                result,
                "--vote",
                json.dumps(acceptance),
            )
            return w.paid(
                {
                    "Deliver": {
                        "order": object_id(order),
                        "result": list(bytes.fromhex(result)),
                        "buyer_acceptance": acceptance,
                    }
                }
            )
        raise ValueError("unknown service route")


def serve(provider, bind, port):
    class Handler(BaseHTTPRequestHandler):
        def setup(self):
            super().setup()
            self.connection.settimeout(IO_TIMEOUT)

        def do_POST(self):
            try:
                length = int(self.headers.get("Content-Length", "0"))
                require(0 < length <= FRAME_LIMIT, "invalid message size")
                body = json.loads(self.rfile.read(length))
                require(isinstance(body, dict), "invalid service message")
                response = provider.handle(self.path, body)
                code = 200
            except Exception as exc:
                response = {"error": str(exc)[:512]}
                code = 400
            data = json.dumps(response).encode()
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, fmt, *args):
            pass

    with HTTPServer((bind, port), Handler) as server:
        print(json.dumps({"ready": True, "port": server.server_port}), flush=True)
        server.serve_forever()


def main():
    p = parser(__doc__)
    commands = p.add_subparsers(dest="command", required=True)
    pub = commands.add_parser("publish")
    pub.add_argument("--asset", required=True)
    pub.add_argument("--price-grains", type=int, required=True)
    pub.add_argument("--window", type=int, default=32)
    pub.add_argument("--sponsorship-grains", type=int, default=2_000_000)
    pub.add_argument("--endpoint", required=True)
    run = commands.add_parser("serve")
    run.add_argument("--offer", required=True)
    run.add_argument("--bind", default="127.0.0.1")
    run.add_argument("--listen", type=int, required=True)
    close = commands.add_parser("close")
    close.add_argument("--offer", required=True)
    args = p.parse_args()
    w = Wallet(args)
    if args.command == "serve":
        serve(Provider(w, args.offer), args.bind, args.listen)
    elif args.command == "publish":
        base_endpoint(args.endpoint)
        receipt = w.paid(
            {
                "Publish": {
                    "asset": list(args.asset.encode()),
                    "terms": list(digest(TERMS)),
                    "endpoint": list(args.endpoint.encode()),
                    "price": args.price_grains,
                    "window": args.window,
                    "sponsorship": args.sponsorship_grains,
                }
            }
        )
        print(
            json.dumps({"offer": w.id(receipt["nonce"], "offer"), "receipt": receipt})
        )
    else:
        print(json.dumps(w.paid({"Close": {"offer": object_id(args.offer)}})))


if __name__ == "__main__":
    invoke(main)
