"""View finalized Silt SDK order books in the local market UI."""
import argparse
import json
import subprocess
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Lock
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent.parent / "substrate" / "clients"))
from sdk_wallet import Chain

UNIT = 1_000_000_000
FILES = {"/": ("index.html", "text/html"), "/index.html": ("index.html", "text/html"),
         "/app.js": ("app.js", "application/javascript"), "/styles.css": ("styles.css", "text/css")}


def units(grains):
    whole, part = divmod(grains, UNIT)
    return f"{whole}.{part:09d}".rstrip("0").rstrip(".")


def levels(orders, lot, descending):
    quantities = {}
    for order in orders:
        price, quantity = order["price"], order["remaining"]
        if price <= 0 or quantity <= 0 or quantity % lot:
            raise ValueError("node returned an invalid resting order")
        quantities[price] = quantities.get(price, 0) + quantity
    return [{"price": units(price * (UNIT // lot)), "quantity": units(quantities[price]),
             "total": units((quantities[price] // lot) * price)}
            for price in sorted(quantities, reverse=descending)]


class NativeMarkets:
    def __init__(self, chain, tickers=()):
        self.chain = chain
        self.tickers = tuple(dict.fromkeys(tickers))
        self.last = None
        self.lock = Lock()

    def symbols(self, block):
        if self.tickers:
            return self.tickers
        symbols, cursors, after = [], set(), None
        while True:
            page = self.chain.query({"Subnets": {"after": after, "limit": 64}}, block)
            symbols.extend(bytes(asset).decode("ascii") for asset in page["ids"])
            after = page["next_after"]
            if after is None:
                return sorted(symbols)
            cursor = bytes(after)
            if cursor in cursors:
                raise ValueError("node repeated the subnet pagination cursor")
            cursors.add(cursor)

    def state(self):
        with self.lock:
            height, block = self.chain.head()
            if self.last and self.last["finalizedHash"] == block:
                return self.last
            version = self.chain.call("state_getRuntimeVersion", block)["specVersion"]
            markets = []
            for symbol in self.symbols(block):
                arg = {"asset": list(symbol.encode("ascii"))}
                lot = self.chain.query({"Subnet": arg}, block)["subnet"]["lot_size"]
                if lot <= 0 or UNIT % lot:
                    raise ValueError("node returned an invalid lot size")
                coverage = {}
                if version >= 22:
                    book = {}
                    totals = {}
                    for side, key in (("Buy", "bids"), ("Sell", "asks")):
                        page = self.chain.query({"BookPage": {**arg, "side": side, "after": None, "limit": 64}}, block)
                        rows = page["orders"]
                        if len(rows) != min(64, page["total"]) or (page["next"] is not None) != (page["total"] > 64):
                            raise ValueError("inconsistent market depth page")
                        book[key], totals[key] = rows, page["total"]
                    if max(totals.values()) > 64:
                        coverage = {"visibleOrdersPerSide": 64, "bidOrders": str(totals["bids"]),
                                    "askOrders": str(totals["asks"])}
                else:
                    book = self.chain.query({"Book": arg}, block)
                markets.append({**coverage, "symbol": symbol, "name": symbol, "lotSize": units(lot),
                                "priceTick": units(UNIT // lot),
                                "bids": levels(book["bids"], lot, True),
                                "asks": levels(book["asks"], lot, False), "trades": [], "orders": []})
            self.last = {"readOnly": True, "tradeHistoryAvailable": False, "network": "Silt SDK", "finalizedHeight": height,
                         "finalizedHash": block, "revision": height, "account": None,
                         "fee": units(self.chain.query("Supply", block)["fee"]), "markets": markets}
            return self.last


class Viewer(BaseHTTPRequestHandler):
    def send_body(self, status, mime, data):
        self.send_response(status)
        self.send_header("Content-Type", mime + "; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("Content-Security-Policy", "default-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'")
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        port = self.server.server_port
        if self.headers.get("Host") not in (f"127.0.0.1:{port}", f"localhost:{port}"):
            self.send_error(403)
            return
        path = urlsplit(self.path).path
        if path == "/api/state":
            try:
                state = self.server.markets.state()
            except (OSError, ValueError, KeyError, subprocess.TimeoutExpired, RuntimeError) as exc:
                self.send_body(502, "application/json", json.dumps({"error": str(exc)}).encode())
                return
            self.send_body(200, "application/json", json.dumps(state).encode())
        elif path in FILES:
            name, mime = FILES[path]
            self.send_body(200, mime, (HERE / name).read_bytes())
        else:
            self.send_error(404)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rpc", default="http://127.0.0.1:9944")
    parser.add_argument("--genesis", required=True, help="expected Silt genesis hash")
    parser.add_argument("--wallet", default="silt-wallet", help="local SCALE codec executable")
    parser.add_argument("--ticker", action="append", default=[], help="limit view to these tickers (repeatable)")
    parser.add_argument("--port", type=int, default=8788)
    args = parser.parse_args()
    chain = Chain(args.wallet, args.rpc, args.genesis)
    with ThreadingHTTPServer(("127.0.0.1", args.port), Viewer) as server:
        server.markets = NativeMarkets(chain, args.ticker)
        print(f"Silt SDK market viewer at http://127.0.0.1:{server.server_port}/", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass
