"""Observe integer alpha credited to a named coldkey/hotkey pair on the reference chain."""
import hashlib

ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"


def account(address):
    value = 0
    for char in address:
        value = value * 58 + ALPHABET.index(char)
    raw = value.to_bytes(35, "big")
    if raw[0] != 42 or hashlib.blake2b(b"SS58PRE" + raw[:-2]).digest()[:2] != raw[-2:]:
        raise ValueError("expected a Substrate development account")
    return raw[1:33]


def compact(view):
    tag = view[0] & 3
    if tag == 3:
        size = 4 + (view[0] >> 2)
        return int.from_bytes(view[1:1 + size], "little"), view[1 + size:]
    size = 1 << tag
    return int.from_bytes(view[:size], "little") >> 2, view[size:]


def position(rpc, netuid, hot, cold, block):
    pair = account(hot) + account(cold)
    encoded = "0x" + (pair + netuid.to_bytes(2, "little")).hex()
    data = bytes.fromhex(rpc("state_call", "StakeInfoRuntimeApi_get_stake_info_for_hotkey_coldkey_netuid", encoded, block)[2:])
    if data == b"\0":
        return 0
    if data[:65] != b"\1" + pair:
        raise ValueError("reference returned a different owner or hotkey")
    subnet, tail = compact(data[65:])
    if subnet != netuid:
        raise ValueError("reference returned a different subnet")
    amount, _ = compact(tail)
    return amount


def first_increase(rpc, netuid, hot, cold, start, end):
    """Search the interval with no withdrawals for the first credited increase."""
    def read(height):
        block = rpc("chain_getBlockHash", height)
        return dict(height=height, block=block, stake=position(rpc, netuid, hot, cold, block))
    baseline = read(start)
    if read(end)["stake"] <= baseline["stake"]:
        return None
    lo, hi = start, end
    while hi - lo > 1:
        mid = (lo + hi) // 2
        if read(mid)["stake"] > baseline["stake"]:
            hi = mid
        else:
            lo = mid
    before, after = read(lo), read(hi)
    assert before["stake"] == baseline["stake"] < after["stake"]
    return dict(before=before, after=after, creditedAlphaAtomic=after["stake"] - before["stake"])
