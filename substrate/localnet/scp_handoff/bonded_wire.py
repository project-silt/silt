"""SCALE wire encoding for the private bonded-SCP SDK rehearsal."""

import base64


def compact(n):
    if n < 64:
        return bytes([4 * n])
    if n < 16384:
        return (4 * n + 1).to_bytes(2, "little")
    return (4 * n + 2).to_bytes(4, "little")


def vector(items):
    return compact(len(items)) + b"".join(items)


def blob(raw):
    return compact(len(raw)) + raw


def unpack(value):
    return base64.b64decode(value, validate=True)


def batch(first, ballots, window, checkins):
    body = (
        bytes([5, 2, 10])
        + (b"\x01" + blob(first) if first else b"\x00")
        + ballots
        + window
        + vector([blob(unpack(r["pk"])) + blob(unpack(r["sig"])) for r in checkins])
    )
    return "0x" + blob(body).hex()
