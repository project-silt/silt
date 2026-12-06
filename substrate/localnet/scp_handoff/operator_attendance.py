"""Collect independently checked attendance manifests through each peer's existing PQ gateway."""

import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import hashlib
from http.client import HTTPConnection
import json
from proposal_relay import LIMIT


def request(port, route, data, timeout=2):
    with closing(HTTPConnection("127.0.0.1", port, timeout=timeout)) as conn:
        conn.request("POST", route, json.dumps(data, separators=(",", ":")))
        reply = conn.getresponse()
        raw = reply.read(LIMIT + 1)
        if reply.status != 200 or len(raw) > LIMIT:
            raise ValueError("witness unavailable for " + route)
        return json.loads(raw)


class Attendance:
    def __init__(self, peer_ports, threshold, keys):
        self.ports = [30331, *peer_ports]
        self.required = max(threshold, 2 * len(keys) // 3 + 1)
        self.keys = set(keys.values())

    def local(self, route, height, parent, args=None):
        return request(
            30331, "/" + route, {**(args or {}), "height": height, "parent": parent}
        )

    def responses(self, route, height, parent, args=None):
        def call(port):
            try:
                path = "/" + route if port == 30331 else "/attendance/" + route
                return True, request(
                    port,
                    path,
                    {**(args or {}), "height": height, "parent": parent},
                    timeout=5 if args and args.get("items") else 2,
                )
            except (ValueError, OSError):
                return False, None

        with ThreadPoolExecutor(len(self.ports)) as pool:
            return [result for ok, result in pool.map(call, self.ports) if ok]

    def build(self, height, parent, queued):
        if height == 400000:
            return self.local("first", height, parent)
        by_account = {}
        for view in self.responses("inventory", height, parent):
            for item in view:
                pk = base64.b64decode(item["vote"]["pk"], validate=True)
                owner = hashlib.sha384(b"silt-ml-dsa-65-account-v9\0" + pk).digest()[
                    :32
                ]
                by_account[owner] = item
        items = [by_account[k] for k in sorted(by_account)]
        signatures = self.responses("seal", height, parent, {"items": items})
        valid = {
            s["pk"]: s
            for s in signatures
            if isinstance(s, dict)
            and s.get("pk") in self.keys
            and isinstance(s.get("signature"), str)
        }
        if len(valid) < self.required:
            raise ValueError("waiting for timely attendance quorum")
        old = None
        if queued:
            pages = self.responses("oldPage", height, parent)
            old = next((v for v in pages if v), None)
            if not old:
                raise ValueError("waiting for the certified attendance page")
        return self.local(
            "build",
            height,
            parent,
            dict(items=items, approvals=list(valid.values()), oldPage=old),
        )
