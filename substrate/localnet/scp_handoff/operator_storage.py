"""Read the private runtime's oldest unpaid attendance page at a particular finalized parent."""

import ctypes
from ctypes.util import find_library

_lib = ctypes.CDLL(find_library("xxhash"))
_lib.XXH64.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint64]
_lib.XXH64.restype = ctypes.c_uint64


def twox(value, seed=0):
    return int(_lib.XXH64(value, len(value), seed)).to_bytes(8, "little")


def key(name):
    label = name.encode()
    return "0x" + ((twox(label) + twox(label, 1)) * 2).hex()


def queue_at(rpc, at):
    raw = rpc("state_getStorage", [key("ScpQueue"), at])
    if raw is None:
        return None
    ends = bytes.fromhex(raw[2:])
    if len(ends) != 8:
        raise ValueError("invalid attendance queue")
    h = ends[:4]
    record = rpc("state_getStorage", [key("ScpRound") + (twox(h) + h).hex(), at])
    data = bytes.fromhex(record[2:])
    if len(data) not in (81, 113):
        raise ValueError("invalid attendance round")
    return dict(
        height=int.from_bytes(h, "little"),
        parent=data[:32].hex(),
        count=int.from_bytes(data[40:44], "little"),
        offset=int.from_bytes(data[44:48], "little"),
        remaining=data[48:80].hex(),
    )
