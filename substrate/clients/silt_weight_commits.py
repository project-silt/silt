"""Subtensor-compatible commitments over the original emitted u16 weights."""
import hashlib
import json
import operator
from pathlib import Path

from sdk_wallet import PQ_SPEC_NAME, local, require


def compact(n):
    if n < 64:
        return bytes([n << 2])
    if n < 16384:
        return ((n << 2) | 1).to_bytes(2, 'little')
    return ((n << 2) | 2).to_bytes(4, 'little')


def integers(items, limit):
    values = [operator.index(i) for i in items]
    require(len(values) <= limit and all(0 <= i <= 65535 for i in values), 'expected a bounded vector of u16 integers')
    return values


def reveal_fields(hotkey, uids, weights, salt, version_key):
    uids, weights, salt = integers(uids, 65535), integers(weights, 65535), integers(salt, 256)
    version_key = operator.index(version_key)
    require(len(uids) == len(weights) and len(set(uids)) == len(uids), 'expected paired, distinct target UIDs')
    require(len(hotkey) == 32 and 0 <= version_key < 2**64, 'invalid hotkey or weights version')
    return dict(hotkey=list(hotkey), uids=uids, values=weights, salt=salt, version_key=version_key)


def weight_hash(netuid, fields, mechanism=0):
    require(not isinstance(netuid, bool), 'expected a registered netuid')
    netuid = operator.index(netuid)
    require(0 < netuid < 2**64, 'expected a registered netuid')
    data = bytearray()
    require(type(mechanism) is int and 0 <= mechanism < 8, "invalid grading mechanism")
    wide_lane = mechanism and netuid >= 4096
    if wide_lane:
        domain = b'silt/weight-commit/mechanism/v18'
        data += compact(len(domain)) + domain + netuid.to_bytes(8,'little') + bytes([mechanism])
        data += bytes(fields['hotkey'])
    else:
        netuid += 4096 * mechanism
    domain = b'silt/weight-commit/u64/v1'
    if not wide_lane and netuid > 65535:
        data += compact(len(domain)) + domain
    if not wide_lane:
        data += bytes(fields['hotkey']) + netuid.to_bytes(2 if netuid <= 65535 else 8, 'little')
    for name in ('uids', 'values', 'salt'):
        vector = fields[name]
        data += compact(len(vector)) + b''.join(x.to_bytes(2, 'little') for x in vector)
    data += fields['version_key'].to_bytes(8, 'little')
    return hashlib.blake2b(data, digest_size=32).digest()


def wallet_hotkey(wallet_bin, wallet, runtime=None):
    if isinstance(wallet, (str, Path)) or hasattr(wallet, 'wallet_command'):
        ident = local(wallet_bin, 'address', wallet)
        if runtime and runtime.get("specName") == PQ_SPEC_NAME:
            require(ident.get("scheme", "ml-dsa-65").lower() == "ml-dsa-65", "Silt requires an ML-DSA-65 work key file")
        return bytes.fromhex(ident['public_key'] if ident.get('scheme') == 'sr25519' else ident['account'])
    require(not runtime or runtime.get("specName") != PQ_SPEC_NAME, "Silt requires an ML-DSA-65 work key file")
    key = wallet.hotkey.public_key
    return bytes.fromhex(key.removeprefix('0x')) if isinstance(key, str) else bytes(key)


def fields_from_file(file, hotkey):
    with Path(file).open('rb') as f:
        data = f.read(65_537)
    require(len(data) <= 65_536, 'reveal file exceeds 64 KiB')
    doc = json.loads(data)
    require(isinstance(doc,dict) and set(doc) == {'uids','weights','salt','version_key'},
            'reveal JSON requires uids, weights, salt, version_key')
    return reveal_fields(hotkey, doc['uids'], doc['weights'], doc['salt'], doc['version_key'])
