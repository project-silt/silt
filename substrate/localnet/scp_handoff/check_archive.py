"""Compare a stopped PoW backup served on loopback with a new full-sync archive."""

import argparse
import hashlib
import json
from urllib.request import ProxyHandler, build_opener, Request


def batch(port, method, parameters):
    opener = build_opener(ProxyHandler({}))
    calls = [
        dict(jsonrpc="2.0", id=i, method=method, params=p)
        for i, p in enumerate(parameters)
    ]
    request = Request(
        f"http://127.0.0.1:{port}/",
        json.dumps(calls).encode(),
        {"Content-Type": "application/json"},
    )
    with opener.open(request, timeout=45) as response:
        replies = json.load(response)
    ordered = sorted(replies, key=lambda reply: reply["id"])
    if [r["id"] for r in ordered] != list(range(len(calls))):
        raise ValueError(f"incomplete {method} batch")
    return [r["result"] for r in ordered]


def check(source, archive, genesis, tip):
    if source == archive:
        raise ValueError("two independently opened databases are required")
    height = int(batch(source, "chain_getHeader", [[tip]])[0]["number"], 16)
    previous = "0x" + "00" * 32
    digest = hashlib.sha256()
    body_count = 0
    for start in range(0, height + 1, 48):
        numbers = range(start, min(height + 1, start + 48))
        params = [[n] for n in numbers]
        hashes = batch(source, "chain_getBlockHash", params)
        if hashes != batch(archive, "chain_getBlockHash", params):
            raise ValueError(f"canonical histories differ from height {start}")
        for n, block_hash, signed in zip(
            numbers, hashes, batch(archive, "chain_getBlock", [[h] for h in hashes])
        ):
            header = signed["block"]["header"]
            if (
                (n == 0 and block_hash != genesis)
                or int(header["number"], 16) != n
                or header["parentHash"] != previous
            ):
                raise ValueError(f"history is discontinuous at {n}")
            if not isinstance(signed["block"]["extrinsics"], list):
                raise ValueError(f"missing block body at {n}")
            body_count += len(signed["block"]["extrinsics"])
            digest.update(bytes.fromhex(block_hash[2:]))
            previous = block_hash
    if previous != tip:
        raise ValueError("tip differs from pinned source")
    for n in (0, height // 2, height):
        block_hash = batch(archive, "chain_getBlockHash", [[n]])[0]
        if not batch(archive, "state_getStorageHash", [["0x3a636f6465", block_hash]])[
            0
        ]:
            raise ValueError(f"missing historical runtime state at {n}")
    return dict(
        genesis=genesis,
        through=height,
        bestPowHash=tip,
        blocksChecked=height + 1,
        extrinsicsInArchivedBodies=body_count,
        canonicalHashSequenceSha256=digest.hexdigest(),
        tipStateRoot=header["stateRoot"],
        archivedStateSamples=[0, height // 2, height],
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-port", type=int, required=True)
    parser.add_argument("--archive-port", type=int, required=True)
    parser.add_argument("--genesis", required=True)
    parser.add_argument("--tip", required=True)
    args = parser.parse_args()
    print(
        json.dumps(
            check(args.source_port, args.archive_port, args.genesis, args.tip), indent=2
        )
    )
