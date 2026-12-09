#!/usr/bin/env python3
"""Silt v2 genesis builder (V2-MIGRATION.md, sections 6-9).

    python3 -I genesis.py build --export export.json --params params.json \
        --node /path/node-subtensor [--docker-image IMAGE] --out-dir out/
    python3 -I genesis.py hash out/silt-v2.raw.json

`build` turns an export and a params file into the v2 plain and raw chain specs and a
genesis report, and prints the genesis hash. The released v2 node is run once, offline,
to build the raw spec from the plain one. `hash` recomputes the genesis hash of any raw
spec without a node. Standard library only.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from siltstate import (  # noqa: E402
    Reader,
    account_hex,
    canonical_json,
    genesis_block_hash,
    h,
    sha256_hex,
    ss58_decode,
    ss58_encode,
    storage_prefix,
    trie_root,
    unhex,
)

EXPORT_FORMAT = "silt-v2-export/1"
PARAMS_FORMAT = "silt-v2-params/1"
REPORT_FORMAT = "silt-v2-genesis-report/1"

# v2 runtime constants (runtime/src/lib.rs, pallets/seats).
EXISTENTIAL_DEPOSIT = 500
SEAT_BOND = 10_000_000_000
MLDSA65_PUBLIC_KEY_LEN = 1952
POT_ACCOUNT = b"modl" + b"silt/sts" + b"\0" * 20  # PalletId(*b"silt/sts").into_account_truncating()
V2_STATE_VERSION = 1  # runtime system_version 1

SILT_MINTED_KEY = storage_prefix("SubtensorModule", "SiltMinted")
PREDECESSOR_KEY = b"silt:v2:predecessor"
PREDECESSOR_FORMAT = 1

SEAT_PARAM_FIELDS = (
    "epochLength", "checkInWindow", "probationWindows", "committeeSize", "certNoteInterval",
    "roundPeriodMs", "emergencyStallSlots", "recentProducerWindow", "emergencyKey",
)
PARAM_FIELDS = {
    "format", "network", "id", "name", "protocol_id", "boot_nodes", "expect",
    "runtime_code_sha256", "sudo", "ed_sponsor", "seats", "seat_keys", "rehearsal_bonds",
}


class GenesisError(Exception):
    pass


def _key(s: str, what: str) -> bytes:
    k = unhex(s)
    if len(k) != MLDSA65_PUBLIC_KEY_LEN:
        raise GenesisError(f"{what}: expected a {MLDSA65_PUBLIC_KEY_LEN}-byte ML-DSA-65 key, got {len(k)}")
    return k


# ----------------------------------------------------------------------------- validation


def check_export(export: dict) -> None:
    if export.get("format") != EXPORT_FORMAT:
        raise GenesisError(f"export format is {export.get('format')!r}, expected {EXPORT_FORMAT}")
    t = export["totals"]
    free = sum(int(a["free"]) for a in export["accounts"])
    imm = sum(int(a["immature"]) for a in export["accounts"])
    bonds = sum(int(b["amount"]) for b in export["bonds"])
    if (str(free), str(imm), str(bonds)) != (t["free"], t["immature"], t["bond_custody"]):
        raise GenesisError("export totals do not match its accounts and bonds")
    if free + imm + bonds != int(t["supply"]):
        raise GenesisError("export accounts and bonds do not add up to its supply")
    if int(t["minted"]) - int(t["native_burned"]) != int(t["supply"]):
        raise GenesisError("export supply != minted - burned")
    accts = [a["account"] for a in export["accounts"]]
    if accts != sorted(set(accts)) or [b["account"] for b in export["bonds"]] != sorted({b["account"] for b in export["bonds"]}):
        raise GenesisError("export lists must be sorted and unique")
    for a in accts:
        account_hex(a)


def check_params(params: dict, export: dict, export_sha256: str) -> None:
    unknown = set(params) - PARAM_FIELDS
    if unknown:
        raise GenesisError(f"unknown params fields: {sorted(unknown)}")
    if params.get("format") != PARAMS_FORMAT:
        raise GenesisError(f"params format is {params.get('format')!r}, expected {PARAMS_FORMAT}")
    for field in ("network", "id", "name", "protocol_id", "boot_nodes", "expect", "sudo",
                  "ed_sponsor", "seats"):
        if field not in params:
            raise GenesisError(f"params.{field} is required")
    network = params["network"]
    if network == "mainnet":
        if params.get("rehearsal_bonds"):
            raise GenesisError("rehearsal_bonds are not allowed on mainnet")
        if params["id"].startswith("silt-v2-rehearsal"):
            raise GenesisError("a mainnet chain id must not be a rehearsal id")
        if not params.get("runtime_code_sha256"):
            raise GenesisError("mainnet params must pin runtime_code_sha256")
        for field in ("block_hash", "export_sha256"):
            if not params["expect"].get(field):
                raise GenesisError(f"mainnet params must pin expect.{field}")
    elif network == "rehearsal":
        if not params["id"].startswith("silt-v2-rehearsal"):
            raise GenesisError("a rehearsal chain id must start with 'silt-v2-rehearsal'")
    else:
        raise GenesisError(f"params.network must be 'mainnet' or 'rehearsal', not {network!r}")

    src = export["source"]
    exp = params["expect"]
    pins = {
        "old_genesis": src["genesis_hash"],
        "block_number": src["block_number"],
        "block_hash": src["block_hash"],
        "export_sha256": export_sha256,
    }
    for field, actual in pins.items():
        if field in exp and exp[field] != actual:
            raise GenesisError(f"export does not match params.expect.{field}: {actual} != {exp[field]}")
    missing = [f for f in SEAT_PARAM_FIELDS if f not in params["seats"]]
    extra = set(params["seats"]) - set(SEAT_PARAM_FIELDS)
    if missing or extra:
        raise GenesisError(f"params.seats: missing {missing}, unknown {sorted(extra)}")
    _key(params["seats"]["emergencyKey"], "params.seats.emergencyKey")
    if params["sudo"] is not None:
        ss58_decode(params["sudo"])
    account_hex(params["ed_sponsor"])
    for a, k in params.get("seat_keys", {}).items():
        account_hex(a)
        _key(k, f"params.seat_keys[{a}]")


# ----------------------------------------------------------------------------- rules


def plan_genesis(export: dict, params: dict) -> dict:
    """Balances, founding seats and the report: V2-MIGRATION.md section 8, steps 1-4."""
    balance: dict[str, int] = {}
    for a in export["accounts"]:
        balance[a["account"]] = int(a["free"]) + int(a["immature"])
    bonds = [dict(b) for b in export["bonds"]]
    for b in bonds:
        balance[b["account"]] = balance.get(b["account"], 0) + int(b["amount"])

    # Rehearsal only: bond 10 SILT of an account's own balance, as BondScpParticipation would.
    for a in params.get("rehearsal_bonds", []):
        account_hex(a)
        if any(b["account"] == a for b in bonds):
            raise GenesisError(f"rehearsal bond for {a}, which already has a bond")
        if balance.get(a, 0) < SEAT_BOND:
            raise GenesisError(f"rehearsal bond for {a}, which holds less than 10 SILT")
        bonds.append({"account": a, "bonded_at": export["source"]["block_number"],
                      "amount": str(SEAT_BOND), "voting_key": None, "voting_key_source": None,
                      "rehearsal": True})
    bonds.sort(key=lambda b: (b["bonded_at"], b["account"]))
    seat_owners = {b["account"] for b in bonds}

    seat_keys = dict(params.get("seat_keys", {}))
    for a in seat_keys:
        if a not in seat_owners:
            raise GenesisError(f"params.seat_keys names {a}, which has no old-chain bond")
    seats, used_keys = [], set()
    for b in bonds:
        a = b["account"]
        exported, given = b.get("voting_key"), seat_keys.get(a)
        if exported and given and exported != given:
            raise GenesisError(f"seat {a}: params key differs from its exported voting key")
        key = exported or given
        if key:
            _key(key, f"seat key of {a}")
            if key in used_keys:
                raise GenesisError(f"seat key used twice ({a})")
            used_keys.add(key)
        if int(b["amount"]) != SEAT_BOND:
            raise GenesisError(f"bond of {a} is {b['amount']}, expected {SEAT_BOND}")
        seats.append({
            "owner": a, "bonded_at": b["bonded_at"], "key": key or "",
            "key_source": ("exported:" + b["voting_key_source"]) if exported else
                          ("params (unverified)" if given else None),
            "rehearsal": b.get("rehearsal", False),
        })
    if not any(s["key"] for s in seats):
        raise GenesisError("genesis needs at least one founding seat with a key "
                           "(the founder bonds before the halt; params.seat_keys gives its key)")

    # Dust: accounts without a seat below ED cannot exist on v2; their grains go to the pot.
    pot_hex = h(POT_ACCOUNT)
    if pot_hex in balance:
        raise GenesisError("the seat pot account already has an old-chain balance")
    dust = []
    for a in sorted(balance):
        if a not in seat_owners and 0 < balance[a] < EXISTENTIAL_DEPOSIT:
            dust.append({"account": a, "grains": balance[a]})
    for d in dust:
        del balance[d["account"]]
    balance = {a: v for a, v in balance.items() if v > 0}
    pot = sum(d["grains"] for d in dust)

    # ED shortfalls (pot, seat owners) are paid by the sponsor.
    sponsor = params["ed_sponsor"]
    sponsored = []
    if pot < EXISTENTIAL_DEPOSIT:
        sponsored.append({"to": pot_hex, "grains": EXISTENTIAL_DEPOSIT - pot})
        pot = EXISTENTIAL_DEPOSIT
    for s in seats:
        need = SEAT_BOND + EXISTENTIAL_DEPOSIT - balance.get(s["owner"], 0)
        if need > 0:
            if s["owner"] == sponsor:
                raise GenesisError("the ED sponsor's own seat lacks bond + ED")
            sponsored.append({"to": s["owner"], "grains": need})
            balance[s["owner"]] = balance.get(s["owner"], 0) + need
    total_sponsored = sum(x["grains"] for x in sponsored)
    if total_sponsored:
        floor = (SEAT_BOND if sponsor in seat_owners else 0) + EXISTENTIAL_DEPOSIT
        if balance.get(sponsor, 0) - total_sponsored < floor:
            raise GenesisError(f"ed_sponsor {sponsor} cannot cover {total_sponsored} grains")
        balance[sponsor] -= total_sponsored
    balance[pot_hex] = pot

    supply = int(export["totals"]["supply"])
    if sum(balance.values()) != supply:
        raise GenesisError(f"genesis balances sum to {sum(balance.values())}, not the supply {supply}")
    return {"balances": dict(sorted(balance.items())), "seats": seats, "dust": dust,
            "sponsored": sponsored, "supply": supply}


def make_patch(export: dict, params: dict, plan: dict) -> dict:
    seats_cfg = dict(params["seats"])
    seats_cfg["initialSeats"] = []
    seats_cfg["foundingSeats"] = [
        {"owner": ss58_encode(account_hex(s["owner"])), "key": s["key"]} for s in plan["seats"]
    ]
    return {
        "balances": {"balances": [[ss58_encode(account_hex(a)), v] for a, v in plan["balances"].items()]},
        "seats": seats_cfg,
        "subtensorModule": {
            "siltHeightOffset": export["source"]["block_number"],
            "subnetRegistrationStartBlock": 0,
            "balancesIssuance": plan["supply"],
        },
        "sudo": {"key": params["sudo"]},
    }


def make_plain_spec(params: dict, code_hex: str, patch: dict) -> dict:
    return {
        "name": params["name"],
        "id": params["id"],
        "chainType": "Live",
        "bootNodes": list(params["boot_nodes"]),
        "telemetryEndpoints": None,
        "protocolId": params["protocol_id"],
        "properties": {"ss58Format": 42, "tokenDecimals": 9, "tokenSymbol": "SILT"},
        "forkBlocks": None,
        "badBlocks": None,
        "codeSubstitutes": {},
        "genesis": {"runtimeGenesis": {"code": code_hex, "patch": patch}},
    }


def predecessor_record(export: dict, export_sha256: str, params_sha256: str) -> bytes:
    src = export["source"]
    return (
        bytes([PREDECESSOR_FORMAT])
        + unhex(src["genesis_hash"])
        + src["block_number"].to_bytes(4, "little")
        + unhex(src["block_hash"])
        + unhex(src["state_root"])
        + bytes.fromhex(export_sha256)
        + bytes.fromhex(params_sha256)
    )


def decode_predecessor(raw: bytes) -> dict:
    r = Reader(raw)
    out = {"format": r.u8(), "old_genesis": h(r.take(32)), "height": r.u32(),
           "block_hash": h(r.take(32)), "state_root": h(r.take(32)),
           "export_sha256": r.take(32).hex(), "params_sha256": r.take(32).hex()}
    r.done()
    return out


def raw_top(raw_spec: dict) -> dict[bytes, bytes]:
    g = raw_spec["genesis"]["raw"]
    if g.get("childrenDefault"):
        raise GenesisError("raw spec has child tries")
    return {unhex(k): unhex(v) for k, v in g["top"].items()}


def genesis_hash_of(raw_spec: dict) -> str:
    return h(genesis_block_hash(trie_root(raw_top(raw_spec), V2_STATE_VERSION)))


# ----------------------------------------------------------------------------- node


class Node:
    """Runs the v2 node binary directly or, from macOS, inside a Linux container."""

    def __init__(self, binary: str, docker_image: str | None):
        self.binary = os.path.abspath(binary)
        self.image = docker_image

    def build_spec(self, work_dir: str, args: list[str]) -> bytes:
        work_dir = os.path.abspath(work_dir)
        if self.image:
            inner = ["/work" + a[len(work_dir):] if a.startswith(work_dir + os.sep) else a for a in args]
            cmd = ["docker", "run", "--rm", "--network", "none",
                   "-v", f"{work_dir}:/work", "-v", f"{os.path.dirname(self.binary)}:/bin-v2:ro",
                   self.image, f"/bin-v2/{os.path.basename(self.binary)}", "build-spec", *inner]
        else:
            cmd = [self.binary, "build-spec", *args]
        out = subprocess.run(cmd, capture_output=True)
        if out.returncode != 0:
            raise GenesisError(f"node build-spec failed: {out.stderr.decode(errors='replace')[-2000:]}")
        return out.stdout


def runtime_code(node: Node, work_dir: str) -> str:
    plain = json.loads(node.build_spec(work_dir, ["--chain", "local", "--disable-default-bootnode"]))
    return plain["genesis"]["runtimeGenesis"]["code"]


# ----------------------------------------------------------------------------- build


def build(export_path: str, params_path: str, node: Node, out_dir: str) -> dict:
    with open(export_path, "rb") as f:
        export_bytes = f.read()
    export = json.loads(export_bytes)
    if canonical_json(export) != export_bytes:
        raise GenesisError("export.json is not in canonical form (was it edited?)")
    export_sha256 = sha256_hex(export_bytes)
    with open(params_path, "rb") as f:
        params_bytes = f.read()
    params = json.loads(params_bytes)
    params_sha256 = sha256_hex(params_bytes)

    check_export(export)
    check_params(params, export, export_sha256)
    plan = plan_genesis(export, params)

    os.makedirs(out_dir, exist_ok=True)
    code = runtime_code(node, out_dir)
    code_sha256 = sha256_hex(unhex(code))
    if params.get("runtime_code_sha256") and params["runtime_code_sha256"] != code_sha256:
        raise GenesisError(f"node's runtime code sha256 {code_sha256} != params.runtime_code_sha256")

    plain = make_plain_spec(params, code, make_patch(export, params, plan))
    plain_path = os.path.join(out_dir, "silt-v2.plain.json")
    with open(plain_path, "w") as f:
        json.dump(plain, f, indent=2, sort_keys=True)
        f.write("\n")
    raw = json.loads(node.build_spec(out_dir, ["--chain", os.path.abspath(plain_path), "--raw",
                                               "--disable-default-bootnode"]))

    top = raw["genesis"]["raw"]["top"]
    for key, value in ((SILT_MINTED_KEY, int(export["totals"]["minted"]).to_bytes(8, "little")),
                       (PREDECESSOR_KEY, predecessor_record(export, export_sha256, params_sha256))):
        if h(key) in top:
            raise GenesisError(f"runtime genesis already wrote {h(key)}")
        top[h(key)] = h(value)
    raw["genesis"]["raw"]["top"] = dict(sorted(top.items()))
    raw_bytes = (json.dumps(raw, indent=2, sort_keys=True) + "\n").encode()
    raw_path = os.path.join(out_dir, "silt-v2.raw.json")
    with open(raw_path, "wb") as f:
        f.write(raw_bytes)

    genesis_hash = genesis_hash_of(raw)
    report = {
        "format": REPORT_FORMAT,
        "genesis_hash": genesis_hash,
        "raw_spec_sha256": sha256_hex(raw_bytes),
        "export_sha256": export_sha256,
        "params_sha256": params_sha256,
        "runtime_code_sha256": code_sha256,
        "network": params["network"],
        "chain_id": params["id"],
        "old_chain": {k: export["source"][k] for k in ("genesis_hash", "block_number", "block_hash", "state_root")},
        "silt_height_offset": export["source"]["block_number"],
        "silt_minted": export["totals"]["minted"],
        "supply": str(plan["supply"]),
        "accounts": len(plan["balances"]),
        "seats": plan["seats"],
        "keyed_seats": sum(1 for s in plan["seats"] if s["key"]),
        "dust": plan["dust"],
        "sponsored": plan["sponsored"],
        "pot_account": h(POT_ACCOUNT),
    }
    with open(os.path.join(out_dir, "genesis-report.json"), "wb") as f:
        f.write(canonical_json(report))
    return report


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    b = sub.add_parser("build", help="build the v2 chain spec from an export")
    b.add_argument("--export", required=True)
    b.add_argument("--params", required=True)
    b.add_argument("--node", required=True, help="the released v2 node-subtensor binary")
    b.add_argument("--docker-image", help="run the (Linux) node binary in this image, offline")
    b.add_argument("--out-dir", required=True)
    hs = sub.add_parser("hash", help="genesis hash of a raw chain spec")
    hs.add_argument("raw_spec")
    args = ap.parse_args(argv)

    try:
        if args.cmd == "hash":
            with open(args.raw_spec) as f:
                raw = json.load(f)
            top = raw_top(raw)
            out = {"genesis_hash": genesis_hash_of(raw)}
            if PREDECESSOR_KEY in top:
                out["predecessor"] = decode_predecessor(top[PREDECESSOR_KEY])
            print(json.dumps(out, indent=2))
            return 0
        report = build(args.export, args.params, Node(args.node, args.docker_image), args.out_dir)
    except (GenesisError, ValueError, KeyError) as e:
        print(f"genesis FAILED: {e}", file=sys.stderr)
        return 1
    print(json.dumps({k: report[k] for k in (
        "genesis_hash", "export_sha256", "params_sha256", "runtime_code_sha256", "raw_spec_sha256",
        "supply", "accounts", "keyed_seats", "chain_id")}, indent=2))
    print(f"founding seats: {len(report['seats'])}, dust accounts: {len(report['dust'])}, "
          f"sponsored grains: {sum(x['grains'] for x in report['sponsored'])}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
