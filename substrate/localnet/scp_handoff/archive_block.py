"""Convert SDK archive bodies and detached SCP certificates to private import packets."""

import base64
import json


def encode_block(block):
    def raw(value):
        return (
            bytes.fromhex(value.removeprefix("0x"))
            if isinstance(value, str)
            else bytes(value)
        )

    def compact(n):
        if n < 64:
            return bytes([n << 2])
        if n < 1 << 14:
            return ((n << 2) | 1).to_bytes(2, "little")
        if n < 1 << 30:
            return ((n << 2) | 2).to_bytes(4, "little")
        return bytes([3]) + n.to_bytes(4, "little")

    h = block["header"]
    logs, body = h["digest"]["logs"], block["extrinsics"]
    encoded = b"".join(
        [
            raw(h["parentHash"]),
            compact(int(h["number"], 16)),
            raw(h["stateRoot"]),
            raw(h["extrinsicsRoot"]),
            compact(len(logs)),
            *map(raw, logs),
            compact(len(body)),
            *map(raw, body),
        ]
    )
    return "0x" + encoded.hex()


def checkpoint(rpc, height):
    block_hash = rpc("chain_getBlockHash", [height])
    if not block_hash:
        return None
    finalized = rpc("chain_getFinalizedHead", [])
    if int(rpc("chain_getHeader", [finalized])["number"], 16) < height:
        return None
    record = rpc("chain_getBlock", [block_hash])

    def raw(value):
        return (
            bytes.fromhex(value.removeprefix("0x"))
            if isinstance(value, str)
            else bytes(value)
        )

    certs = [
        json.loads(raw(data))
        for engine, data in record["justifications"]
        if raw(engine) == b"SSCP"
    ]
    if len(certs) != 1:
        raise ValueError("expected one archived SCP certificate")
    block = record["block"]
    encoded = bytes.fromhex(encode_block(block)[2:])
    # The body length prefix and its extrinsics follow the SCALE header.
    n = len(block["extrinsics"])
    width = 1 if n < 64 else (2 if n < 16384 else 4)
    body = width + sum(len(raw(xt)) for xt in block["extrinsics"])
    candidate = dict(
        height=height,
        parent=block["header"]["parentHash"][2:],
        value=block_hash[2:],
        header=base64.b64encode(encoded[:-body]).decode(),
        block="0x" + encoded.hex(),
    )
    return [candidate, certs[0]]
