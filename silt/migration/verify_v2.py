#!/usr/bin/env python3
"""Check a running v2 node against the export it was built from (V2-MIGRATION.md 11-12).

    python3 -I verify_v2.py --rpc http://127.0.0.1:9944 --export export.json \
        --params params.json --report out/genesis-report.json

Reads the node's state at block 0 and checks every rule: the genesis hash, every account's
balance (free + held), that no other account exists, the seat bonds and keys, the total
issuance, `SiltMinted`, `SiltHeightOffset` and the predecessor record. Then reports the best
and finalized heights and the SILT minted since genesis. Standard library only.
"""

from __future__ import annotations

import argparse
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from genesis import (  # noqa: E402
    PREDECESSOR_KEY,
    SEAT_BOND,
    SILT_MINTED_KEY,
    decode_predecessor,
    plan_genesis,
)
from siltstate import Reader, Rpc, account_hex, blake2_128, h, storage_prefix, unhex  # noqa: E402


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--rpc", required=True)
    ap.add_argument("--rpc-host")
    ap.add_argument("--export", required=True)
    ap.add_argument("--params", required=True)
    ap.add_argument("--report", required=True)
    args = ap.parse_args(argv)
    rpc = Rpc(args.rpc, args.rpc_host)
    export = json.load(open(args.export))
    params = json.load(open(args.params))
    report = json.load(open(args.report))
    plan = plan_genesis(export, params)
    failures: list[str] = []

    def check(ok: bool, what: str) -> None:
        print(("ok    " if ok else "FAIL  ") + what)
        if not ok:
            failures.append(what)

    g = rpc("chain_getBlockHash", 0)
    check(g == report["genesis_hash"], f"genesis hash {g}")

    def get(key: bytes, at: str = g):
        v = rpc("state_getStorage", h(key), at)
        return None if v is None else unhex(v)

    def keys(prefix: bytes, at: str = g) -> list[bytes]:
        out, start = [], None
        while True:
            got = rpc("state_getKeysPaged", h(prefix), 1000, start, at)
            out += [unhex(k) for k in got]
            if len(got) < 1000:
                return out
            start = got[-1]

    # Balances: every account, and nothing else.
    acct_prefix = storage_prefix("System", "Account")
    on_chain = {}
    for k in keys(acct_prefix):
        a = k[len(acct_prefix) + 16:]
        r = Reader(get(k))
        r.take(16)  # nonce, consumers, providers, sufficients
        rest = r.data[r.pos:]
        width = (len(rest) - 16) // 3  # free, reserved, frozen + u128 flags
        free = int.from_bytes(rest[:width], "little")
        reserved = int.from_bytes(rest[width:2 * width], "little")
        on_chain[h(a)] = (free, reserved)
    expected = plan["balances"]
    check(set(on_chain) == set(expected),
          f"account set: {len(on_chain)} on chain, {len(expected)} expected"
          + ("" if set(on_chain) == set(expected) else
             f" (extra {sorted(set(on_chain) - set(expected))}, missing {sorted(set(expected) - set(on_chain))})"))
    owners = {s["owner"] for s in plan["seats"]}
    bad = []
    for a, want in expected.items():
        free, reserved = on_chain.get(a, (0, 0))
        held = SEAT_BOND if a in owners else 0
        if free + reserved != want or reserved != held:
            bad.append(f"{a}: free {free} + held {reserved} != {want} (held should be {held})")
    check(not bad, f"every balance matches the export ({len(expected)} accounts, {len(owners)} with a 10 SILT seat hold)"
          + ("" if not bad else ": " + "; ".join(bad[:5])))

    supply = plan["supply"]
    ti = get(storage_prefix("Balances", "TotalIssuance"))
    check(ti is not None and int.from_bytes(ti, "little") == supply, f"Balances::TotalIssuance == supply {supply}")
    sti = get(storage_prefix("SubtensorModule", "TotalIssuance"))
    check(sti is not None and int.from_bytes(sti, "little") == supply, "SubtensorModule::TotalIssuance == supply")
    minted = get(SILT_MINTED_KEY)
    check(minted is not None and int.from_bytes(minted, "little") == int(export["totals"]["minted"]),
          f"SiltMinted == {export['totals']['minted']}")
    off = get(storage_prefix("SubtensorModule", "SiltHeightOffset"))
    check(off is not None and int.from_bytes(off, "little") == export["source"]["block_number"],
          f"SiltHeightOffset == {export['source']['block_number']}")
    pred = get(PREDECESSOR_KEY)
    p = decode_predecessor(pred) if pred else {}
    check(p.get("old_genesis") == export["source"]["genesis_hash"]
          and p.get("block_hash") == export["source"]["block_hash"]
          and p.get("state_root") == export["source"]["state_root"]
          and p.get("height") == export["source"]["block_number"]
          and p.get("export_sha256") == report["export_sha256"]
          and p.get("params_sha256") == report["params_sha256"],
          "predecessor record names the old block, state root, export and params")

    # Seats.
    seat_of = storage_prefix("Seats", "SeatOf")
    missing = [s["owner"] for s in plan["seats"]
               if get(seat_of + blake2_128(account_hex(s["owner"])) + account_hex(s["owner"])) is None]
    check(not missing, f"every founding seat exists ({len(plan['seats'])})" + (f": missing {missing}" if missing else ""))
    elig = get(storage_prefix("Seats", "EligibleCount"))
    keyed = sum(1 for s in plan["seats"] if s["key"])
    check(elig is not None and int.from_bytes(elig, "little") == keyed, f"EligibleCount == keyed seats ({keyed})")
    key_values = [get(k) for k in keys(storage_prefix("Seats", "SeatKeys"))]
    lost = [s["owner"] for s in plan["seats"] if s["key"] and not any(unhex(s["key"]) in v for v in key_values)]
    check(not lost, "every keyed seat holds its key" + (f": {lost}" if lost else ""))

    best = rpc("chain_getHeader")
    fin = rpc("chain_getHeader", rpc("chain_getFinalizedHead"))
    best_n, fin_n = int(best["number"], 16), int(fin["number"], 16)
    now_minted = int.from_bytes(get(SILT_MINTED_KEY, rpc("chain_getBlockHash", best_n)), "little")
    print(f"best #{best_n}, finalized #{fin_n}, SILT minted since genesis: "
          f"{(now_minted - int(export['totals']['minted'])) / 1e9:.9f} (0.25 per block at heights "
          f"{export['source']['block_number'] + 1}..{export['source']['block_number'] + best_n})")
    if failures:
        print(f"{len(failures)} check(s) FAILED")
        return 1
    print("all checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
