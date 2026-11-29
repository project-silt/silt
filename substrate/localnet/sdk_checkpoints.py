"""Audit a finalized SDK checkpoint by parent hash independently of the height index."""

import hashlib
import json
import re
import sys


def check(ok, reason):
    if not ok:
        raise ValueError(reason)


def verify_workload_checkpoint(report):
    final = report["final"]
    workload = report["workload"]
    custody = report["custody_after_workload"]
    height, block, root = final["height"], final["hash"], final["stateRoot"]
    genesis = report["genesis"]
    check(type(height) is int and height > 0 and
          all(isinstance(value, str) and re.fullmatch(r"0x[0-9a-f]{64}", value)
              for value in (block, root, genesis)), "invalid final workload checkpoint")
    check(workload["genesis"] == custody["genesis"] == genesis,
          "workload or custody genesis differs from the peers")
    check(workload["finalized"] == [height, block],
          "workload finalized block differs from the peers")
    check((custody["height"], custody["block"]) == (height, block),
          "custody block differs from the peers")
    check(custody["state_root"] == root, "custody state root differs from the peers")


def observe(call):
    # Pin each head once; subsequent chain advancement cannot alter its ancestors.
    final = call("chain_getFinalizedHead")
    best = call("chain_getBlockHash")
    cache = {}

    def walk(tip):
        block = tip
        path = {}
        expected = None
        while True:
            if block not in cache:
                cache[block] = call("chain_getHeader", block)
            header = cache[block]
            check(header, f"missing ancestry header {block}")
            height = int(header["number"], 16)
            check(expected is None or expected == height, "parent height discontinuity")
            path[str(height)] = {
                "hash": block,
                "parent": header["parentHash"],
                "state_root": header["stateRoot"],
            }
            if height <= 23:
                return path
            expected, block = height - 1, header["parentHash"]

    ancestors = {"final": walk(final), "best": walk(best)}
    heights = sorted(
        {int(n) for path in ancestors.values() for n in path if 23 <= int(n) <= 49}
    )
    indexes = {str(h): call("chain_getBlockHash", h) for h in heights}
    header32 = ancestors["final"].get("32")
    header33 = ancestors["final"].get("33")
    return {
        "final": final,
        "best": best,
        "paths": ancestors,
        "indexes": indexes,
        "terminal_header": cache[header32["hash"]] if header32 else None,
        "staking_header": cache[header33["hash"]] if header33 else None,
    }


def verify_mining_seal(genesis, terminal, header):
    def raw(value):
        check(isinstance(value, str) and value.startswith("0x"), "expected SDK hex")
        return bytes.fromhex(value[2:])

    check(int(header["number"], 16) == 32, "wrong terminal height")
    logs = [raw(x) for x in header["digest"]["logs"]]
    # DigestItem::PreRuntime(SILT, (timestamp_ms:u64, difficulty:u32))
    # and DigestItem::Seal(SILT, nonce:u64), including SCALE vector lengths.
    check(len(logs) == 2, "missing terminal mining digests")
    pre, seal = logs
    check(
        len(pre) == 18
        and pre[:6] == b"\x06SILT\x30"
        and len(seal) == 14
        and seal[:6] == b"\x05SILT\x20",
        "incorrect mining digest framing",
    )
    timestamp = int.from_bytes(pre[6:14], "little")
    difficulty = int.from_bytes(pre[14:18], "little")
    nonce = int.from_bytes(seal[6:], "little")
    check(difficulty > 0, "zero terminal mining difficulty")
    parent = raw(header["parentHash"])
    # SCALE Compact(32), the two 32-byte roots, compact digest count and items.
    fixed = parent + b"\x80" + raw(header["stateRoot"]) + raw(header["extrinsicsRoot"])
    check(
        hashlib.blake2b(fixed + b"\x08" + pre + seal, digest_size=32).digest()
        == raw(terminal),
        "terminal header hash differs",
    )
    payload = hashlib.blake2b(fixed + b"\x04" + pre, digest_size=32).digest()
    work = hashlib.sha384(
        b"silt-sdk-localnet-v1/pow\0"
        + raw(genesis)
        + parent
        + (32).to_bytes(8, "big")
        + payload
        + nonce.to_bytes(8, "big")
    ).digest()
    check(
        int.from_bytes(work[:8], "big") < (1 << 64) // difficulty,
        "invalid terminal mining work",
    )
    return {
        "timestamp_ms": timestamp,
        "difficulty": difficulty,
        "nonce": nonce,
        "work_sha384": work.hex(),
    }


def verify_paths(observations, shared23, groups, allow_extra, genesis):
    check(len(observations) == 5 and {item["node"] for item in observations} == set(range(5)),
          "expected four distinct validators and one observer")
    selected = None
    initial24 = [g["24"] for g in groups]
    initial32 = [g["32"] for g in groups]
    for result in observations:
        where = f"node {result['node']}"
        check("error" not in result, f"{where} ancestry unavailable")
        final = result["paths"]["final"]
        best = result["paths"]["best"]
        for h in range(23, 50):
            n = str(h)
            check(
                n in final and n in best,
                f"{where} incomplete finalized/best ancestry at {h}",
            )
            check(
                final[n]["hash"] == best[n]["hash"] == result["indexes"].get(n),
                f"{where} canonical height index or best ancestry differs from finalized ancestry at {h}",
            )
            if h > 23:
                check(
                    final[n]["parent"] == final[str(h - 1)]["hash"],
                    f"{where} discontinuous ancestry at {h}",
                )
        chain = [final[str(h)]["hash"] for h in range(23, 50)]
        if selected is None:
            selected = chain
        check(chain == selected, f"{where} disagrees on finalized history")
    snap, terminal, first = selected[1], selected[9], selected[10]
    check(
        selected[0] == shared23 and snap in initial24,
        "finalized branch does not descend through a captured partition snapshot",
    )
    check(
        terminal not in initial32 or groups[initial32.index(terminal)]["24"] == snap,
        "terminal belongs to different isolated snapshot",
    )
    relation = (
        "isolated_terminal" if terminal in initial32 else "additional_mined_terminal"
    )
    check(
        allow_extra or relation == "isolated_terminal",
        "unexpected additional mined terminal in quiesced rehearsal",
    )
    hdr = observations[0]["terminal_header"]
    staking = observations[0]["staking_header"]
    check(
        all(
            r["terminal_header"] == hdr and r["staking_header"] == staking
            for r in observations
        ),
        "checkpoint headers differ",
    )
    proof = verify_mining_seal(genesis, terminal, hdr)
    check(
        int(staking["number"], 16) == 33
        and staking["parentHash"] == terminal
        and staking["digest"]["logs"] == [],
        "first staking header does not extend selected mining terminal",
    )
    staking_bytes = (
        bytes.fromhex(terminal[2:])
        + b"\x84"
        + bytes.fromhex(staking["stateRoot"][2:])
        + bytes.fromhex(staking["extrinsicsRoot"][2:])
        + b"\x00"
    )
    check(
        "0x" + hashlib.blake2b(staking_bytes, digest_size=32).hexdigest() == first,
        "first staking header hash differs",
    )
    return {
        "terminal": terminal,
        "first_pos": first,
        "snapshot": snap,
        "terminal_relation": relation,
        "selected_observed_terminal": terminal in initial32,
        "mining_proof": proof,
    }


if __name__ == "__main__":
    sys.path.insert(0, sys.argv[1])
    from sdk_wallet import rpc

    print(
        json.dumps(observe(lambda method, *args: rpc(sys.argv[2], method, list(args))))
    )
