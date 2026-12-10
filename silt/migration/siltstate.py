"""Shared helpers for the Silt v2 migration tools (V2-MIGRATION.md).

Standard library only, so every party can run the exporter and the genesis builder
without building anything: hashing (blake2, twox, SHA-384 account IDs), SCALE,
ss58, the Substrate state trie root (layouts V0 and V1), canonical JSON and a
JSON-RPC client.
"""

from __future__ import annotations

import hashlib
import json
import urllib.request

# ----------------------------------------------------------------------------- hashing


def blake2_256(data: bytes) -> bytes:
    return hashlib.blake2b(data, digest_size=32).digest()


def blake2_128(data: bytes) -> bytes:
    return hashlib.blake2b(data, digest_size=16).digest()


_M = (1 << 64) - 1
_P1, _P2, _P3, _P4, _P5 = (
    11400714785074694791,
    14029467366897019727,
    1609587929392839161,
    9650029242287828579,
    2870177450012600261,
)


def _rotl(x: int, r: int) -> int:
    return ((x << r) | (x >> (64 - r))) & _M


def _round(acc: int, lane: int) -> int:
    acc = (acc + lane * _P2) & _M
    return (_rotl(acc, 31) * _P1) & _M


def _merge(acc: int, val: int) -> int:
    acc ^= _round(0, val)
    return (acc * _P1 + _P4) & _M


def xxh64(data: bytes, seed: int = 0) -> int:
    """XXH64, as used by Substrate's twox hashers."""
    n, i = len(data), 0
    if n >= 32:
        v = [(seed + _P1 + _P2) & _M, (seed + _P2) & _M, seed, (seed - _P1) & _M]
        while i + 32 <= n:
            for j in range(4):
                v[j] = _round(v[j], int.from_bytes(data[i + 8 * j : i + 8 * j + 8], "little"))
            i += 32
        h = (_rotl(v[0], 1) + _rotl(v[1], 7) + _rotl(v[2], 12) + _rotl(v[3], 18)) & _M
        for x in v:
            h = _merge(h, x)
    else:
        h = (seed + _P5) & _M
    h = (h + n) & _M
    while i + 8 <= n:
        h ^= _round(0, int.from_bytes(data[i : i + 8], "little"))
        h = (_rotl(h, 27) * _P1 + _P4) & _M
        i += 8
    if i + 4 <= n:
        h ^= (int.from_bytes(data[i : i + 4], "little") * _P1) & _M
        h = (_rotl(h, 23) * _P2 + _P3) & _M
        i += 4
    while i < n:
        h ^= (data[i] * _P5) & _M
        h = (_rotl(h, 11) * _P1) & _M
        i += 1
    h ^= h >> 33
    h = (h * _P2) & _M
    h ^= h >> 29
    h = (h * _P3) & _M
    h ^= h >> 32
    return h


def twox64(data: bytes) -> bytes:
    return xxh64(data, 0).to_bytes(8, "little")


def twox128(data: bytes | str) -> bytes:
    if isinstance(data, str):
        data = data.encode()
    return xxh64(data, 0).to_bytes(8, "little") + xxh64(data, 1).to_bytes(8, "little")


def storage_prefix(pallet: str, item: str) -> bytes:
    return twox128(pallet) + twox128(item)


def old_account_id(mldsa_public_key: bytes) -> bytes:
    """Old Silt ML-DSA-65 account ID (substrate/consensus/src/lib.rs, `account_id`)."""
    return hashlib.sha384(b"silt-ml-dsa-65-account-v9\0" + mldsa_public_key).digest()[:32]


def sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


# ----------------------------------------------------------------------------- SCALE


def compact(n: int) -> bytes:
    if n < 0:
        raise ValueError("negative compact")
    if n < 1 << 6:
        return bytes([n << 2])
    if n < 1 << 14:
        return ((n << 2) | 1).to_bytes(2, "little")
    if n < 1 << 30:
        return ((n << 2) | 2).to_bytes(4, "little")
    raw = n.to_bytes((n.bit_length() + 7) // 8, "little")
    return bytes([((len(raw) - 4) << 2) | 3]) + raw


class Reader:
    """A strict SCALE reader: `done()` fails on trailing bytes."""

    def __init__(self, data: bytes):
        self.data, self.pos = data, 0

    def take(self, n: int) -> bytes:
        if self.pos + n > len(self.data):
            raise ValueError("SCALE: input too short")
        out = self.data[self.pos : self.pos + n]
        self.pos += n
        return out

    def u8(self) -> int:
        return self.take(1)[0]

    def u32(self) -> int:
        return int.from_bytes(self.take(4), "little")

    def u64(self) -> int:
        return int.from_bytes(self.take(8), "little")

    def u128(self) -> int:
        return int.from_bytes(self.take(16), "little")

    def compact(self) -> int:
        b = self.data[self.pos] if self.pos < len(self.data) else None
        if b is None:
            raise ValueError("SCALE: input too short")
        mode = b & 3
        if mode == 0:
            return self.u8() >> 2
        if mode == 1:
            return int.from_bytes(self.take(2), "little") >> 2
        if mode == 2:
            return int.from_bytes(self.take(4), "little") >> 2
        n = (self.u8() >> 2) + 4
        return int.from_bytes(self.take(n), "little")

    def bytes_vec(self) -> bytes:
        return self.take(self.compact())

    def done(self) -> None:
        if self.pos != len(self.data):
            raise ValueError(f"SCALE: {len(self.data) - self.pos} trailing bytes")


def decode_exact(data: bytes, fn):
    r = Reader(data)
    out = fn(r)
    r.done()
    return out


# ----------------------------------------------------------------------------- ss58

_B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"


def _b58encode(data: bytes) -> str:
    n = int.from_bytes(data, "big")
    out = ""
    while n:
        n, r = divmod(n, 58)
        out = _B58[r] + out
    pad = len(data) - len(data.lstrip(b"\0"))
    return "1" * pad + out


def _b58decode(s: str) -> bytes:
    n = 0
    for c in s:
        n = n * 58 + _B58.index(c)
    raw = n.to_bytes((n.bit_length() + 7) // 8, "big") if n else b""
    pad = len(s) - len(s.lstrip("1"))
    return b"\0" * pad + raw


def ss58_encode(account: bytes, prefix: int = 42) -> str:
    if len(account) != 32 or not 0 <= prefix < 64:
        raise ValueError("ss58: 32-byte account and a simple prefix only")
    payload = bytes([prefix]) + account
    check = hashlib.blake2b(b"SS58PRE" + payload, digest_size=64).digest()[:2]
    return _b58encode(payload + check)


def ss58_decode(address: str, prefix: int = 42) -> bytes:
    raw = _b58decode(address)
    if len(raw) != 35 or raw[0] != prefix:
        raise ValueError(f"ss58: not a prefix-{prefix} account: {address}")
    check = hashlib.blake2b(b"SS58PRE" + raw[:33], digest_size=64).digest()[:2]
    if check != raw[33:]:
        raise ValueError(f"ss58: bad checksum: {address}")
    return raw[1:33]


# ----------------------------------------------------------------------------- hex


def h(b: bytes) -> str:
    return "0x" + b.hex()


def unhex(s: str) -> bytes:
    if not isinstance(s, str) or not s.startswith("0x"):
        raise ValueError(f"expected 0x-prefixed hex, got {s!r}")
    return bytes.fromhex(s[2:])


def account_hex(s: str) -> bytes:
    b = unhex(s)
    if len(b) != 32 or s != s.lower():
        raise ValueError(f"expected a lowercase 32-byte account, got {s!r}")
    return b


# ----------------------------------------------------------------------------- state trie
#
# Substrate's trie (sp-trie `LayoutV0`/`LayoutV1`, trie-db's NodeCodec without extension
# nodes). V1 stores values of 33 bytes or more as separate value nodes, referenced by hash.

_EMPTY_TRIE = b"\x00"
_LEAF = (0b01 << 6, 2)
_BRANCH_NO_VALUE = (0b10 << 6, 2)
_BRANCH_VALUE = (0b11 << 6, 2)
_HASHED_LEAF = (0b001 << 5, 3)
_HASHED_BRANCH = (0b0001 << 4, 4)
_VALUE_THRESHOLD = 33


def _header(kind: tuple[int, int], nibbles: int) -> bytes:
    prefix, bits = kind
    max_value = 255 >> bits
    size = min(nibbles, 65535)
    if size < max_value:
        return bytes([prefix | size])
    out = bytearray([prefix | max_value])
    remaining = size - max_value
    while remaining >= 255:
        out.append(255)
        remaining -= 255
    out.append(remaining)
    return bytes(out)


def _partial(nibbles: bytes) -> bytes:
    out = bytearray()
    start = 0
    if len(nibbles) % 2:
        out.append(nibbles[0])
        start = 1
    for i in range(start, len(nibbles), 2):
        out.append((nibbles[i] << 4) | nibbles[i + 1])
    return bytes(out)


def _nibbles(key: bytes) -> bytes:
    out = bytearray()
    for b in key:
        out += bytes([b >> 4, b & 15])
    return bytes(out)


def _value(value: bytes, version: int) -> tuple[bool, bytes]:
    if version == 1 and len(value) >= _VALUE_THRESHOLD:
        return True, blake2_256(value)
    return False, compact(len(value)) + value


def _node(items: list[tuple[bytes, bytes]], depth: int, version: int) -> bytes:
    first = items[0][0]
    last = items[-1][0]
    # Keys are sorted, so the common prefix of all of them is that of the first and last.
    limit = min(len(first), len(last))
    d = depth
    while d < limit and first[d] == last[d]:
        d += 1
    partial = first[depth:d]
    if len(items) == 1 and len(first) == d:
        hashed, enc = _value(items[0][1], version)
        return _header(_HASHED_LEAF if hashed else _LEAF, len(partial)) + _partial(partial) + enc
    value = None
    rest = items
    if len(first) == d:
        value, rest = items[0][1], items[1:]
    groups: dict[int, list] = {}
    for k, v in rest:
        groups.setdefault(k[d], []).append((k, v))
    bitmap = 0
    children = b""
    for nib in range(16):
        if nib not in groups:
            continue
        bitmap |= 1 << nib
        child = _node(groups[nib], d + 1, version)
        ref = child if len(child) < 32 else blake2_256(child)
        children += compact(len(ref)) + ref
    if value is None:
        kind, venc = _BRANCH_NO_VALUE, b""
    else:
        hashed, venc = _value(value, version)
        kind = _HASHED_BRANCH if hashed else _BRANCH_VALUE
    return (
        _header(kind, len(partial))
        + _partial(partial)
        + bitmap.to_bytes(2, "little")
        + venc
        + children
    )


def trie_root(pairs: dict[bytes, bytes] | list[tuple[bytes, bytes]], version: int = 1) -> bytes:
    """The state root of `pairs` (key -> value) under trie layout V0 or V1."""
    if version not in (0, 1):
        raise ValueError("trie version must be 0 or 1")
    items = sorted(pairs.items() if isinstance(pairs, dict) else pairs)
    if not items:
        return blake2_256(_EMPTY_TRIE)
    import sys

    sys.setrecursionlimit(max(sys.getrecursionlimit(), 10_000))
    nib = [(_nibbles(k), v) for k, v in items]
    return blake2_256(_node(nib, 0, version))


EMPTY_TRIE_ROOT = blake2_256(_EMPTY_TRIE)


def header_hash(header: dict) -> bytes:
    """Block hash of a JSON-RPC header (`chain_getHeader`), blake2-256 of its SCALE form."""
    logs = header["digest"]["logs"]
    enc = (
        unhex(header["parentHash"])
        + compact(int(header["number"], 16))
        + unhex(header["stateRoot"])
        + unhex(header["extrinsicsRoot"])
        + compact(len(logs))
        + b"".join(unhex(x) for x in logs)
    )
    return blake2_256(enc)


def genesis_block_hash(state_root: bytes) -> bytes:
    """Hash of block 0: zero parent, number 0, no extrinsics, empty digest."""
    return blake2_256(b"\0" * 32 + compact(0) + state_root + EMPTY_TRIE_ROOT + compact(0))


# ----------------------------------------------------------------------------- JSON


# ----------------------------------------------------------------------------- curve checks
#
# `subtensor_hashed::mldsa::rejects_legacy_public_keys`: an account ID that neither
# curve25519-dalek 4.1.3 decoder accepts (permissive Edwards decompression, canonical
# Ristretto decoding). Used by the "safe" multisig derivation (`subtensor_hashed::safe`).

_P = 2**255 - 19
_D = (-121665 * pow(121666, _P - 2, _P)) % _P
_SQRT_M1 = pow(2, (_P - 1) // 4, _P)


def _is_negative(x: int) -> bool:
    return (x % _P) & 1 == 1


def _sqrt_ratio_i(u: int, v: int) -> tuple[bool, int]:
    u %= _P
    v %= _P
    v3 = v * v * v % _P
    v7 = v3 * v3 * v % _P
    r = (u * v3) * pow(u * v7, (_P - 5) // 8, _P) % _P
    check = v * r * r % _P
    correct = check == u
    flipped = check == (-u) % _P
    flipped_i = check == (-u * _SQRT_M1) % _P
    if flipped or flipped_i:
        r = r * _SQRT_M1 % _P
    if _is_negative(r):
        r = (-r) % _P
    return correct or flipped, r


def edwards_decompresses(b: bytes) -> bool:
    y = int.from_bytes(b, "little") & ((1 << 255) - 1)
    yy = y * y % _P
    ok, _ = _sqrt_ratio_i(yy - 1, _D * yy + 1)
    return ok


def ristretto_decompresses(b: bytes) -> bool:
    s_raw = int.from_bytes(b, "little")
    if s_raw >= _P or s_raw & 1:  # non-canonical (incl. the high bit) or negative
        return False
    s = s_raw
    ss = s * s % _P
    u1 = (1 - ss) % _P
    u2 = (1 + ss) % _P
    u2_sqr = u2 * u2 % _P
    v = (-(_D * u1 * u1) - u2_sqr) % _P
    ok, inv = _sqrt_ratio_i(1, v * u2_sqr)
    dx = inv * u2 % _P
    dy = inv * dx * v % _P
    x = 2 * s * dx % _P
    if _is_negative(x):
        x = (-x) % _P
    y = u1 * dy % _P
    t = x * y % _P
    return ok and not _is_negative(t) and y != 0


def rejects_legacy_public_keys(account: bytes) -> bool:
    return not edwards_decompresses(account) and not ristretto_decompresses(account)


SAFE_MULTISIG_DOMAIN = b"subtensor/safe-multisig/v1"


def safe_derived_account(domain: bytes, manifest: bytes) -> bytes:
    """`subtensor_hashed::safe::safe_derived_account` for an already SCALE-encoded manifest."""
    base = compact(len(domain)) + domain + manifest
    for attempt in range(64):
        account = blake2_256(base + bytes([attempt]))
        if rejects_legacy_public_keys(account):
            return account
    raise ValueError("safe derivation exhausted")


def safe_multisig_account(signatories: list[bytes], threshold: int) -> bytes:
    """`pallet_multisig::safe_multi_account_id`: sorted, distinct signatories (2..=100)."""
    who = sorted(signatories)
    if len(who) < 2 or len(who) > 100 or len(set(who)) != len(who):
        raise ValueError("a multisig needs 2..=100 distinct signatories")
    if not 0 < threshold <= len(who):
        raise ValueError("threshold must be in 1..=signatories")
    return safe_derived_account(
        SAFE_MULTISIG_DOMAIN, compact(len(who)) + b"".join(who) + threshold.to_bytes(2, "little")
    )


def canonical_json(obj) -> bytes:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode()


class Rpc:
    """Minimal JSON-RPC over HTTP. `host` overrides the Host header (a node that only
    accepts `localhost` behind a port forward)."""

    def __init__(self, url: str, host: str | None = None, timeout: float = 120):
        self.url, self.host, self.timeout, self._id = url, host, timeout, 0

    def __call__(self, method: str, *params):
        self._id += 1
        headers = {"Content-Type": "application/json"}
        if self.host:
            headers["Host"] = self.host
        body = json.dumps({"id": self._id, "jsonrpc": "2.0", "method": method, "params": list(params)})
        req = urllib.request.Request(self.url, data=body.encode(), headers=headers)
        with urllib.request.urlopen(req, timeout=self.timeout) as resp:
            out = json.load(resp)
        if "error" in out:
            raise RuntimeError(f"{method}: {out['error']}")
        return out["result"]
