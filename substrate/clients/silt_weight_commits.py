"""Subtensor-compatible commitments over the original emitted u16 weights."""
import hashlib
import json
import operator
import os
import secrets
import tempfile
from pathlib import Path

from sdk_wallet import PQ_SPEC_NAMES, local, require, supports_runtime


def compact(n):
    if n < 64:
        return bytes([n << 2])
    if n < 16384:
        return ((n << 2) | 1).to_bytes(2, 'little')
    return ((n << 2) | 2).to_bytes(4, 'little')


def current_delegate(chain, asset, mechanism, hotkey, block, version):
    require(supports_runtime(version, 36), "this runtime does not support delegated grading")
    require(type(mechanism) is int and 0 <= mechanism < 8, "invalid grading mechanism")
    return chain.query({"MechWeightDelegate": dict(asset=asset, mechanism=mechanism, hotkey=hotkey)}, block)


def effective_hotkey(chain, asset, mechanism, signer, for_hotkey, block, version):
    if for_hotkey is None:
        return signer
    require(isinstance(for_hotkey, str) and for_hotkey, "provide a validator work address for delegated grading")
    target = chain.account(for_hotkey)
    require(current_delegate(chain, asset, mechanism, target, block, version) == signer,
            "the signing work key is not the current weight delegate for that hotkey and mechanism")
    return target


def manual_weight_call(operation, fields, mechanism, grantor=None):
    """Encode a manual commitment or reveal for its actual validator and lane."""
    if grantor is not None:
        return operation + "MechanismWeightsFor", {**fields, "hotkey": grantor, "mechanism": mechanism}
    if mechanism:
        return "MechanismGrade", {"mechanism": mechanism, "grade": {operation: fields}}
    return operation + "Weights", fields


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
    if isinstance(wallet, (dict, str, Path)) or hasattr(wallet, 'wallet_command'):
        ident = wallet if isinstance(wallet, dict) else local(wallet_bin, 'address', wallet)
        if runtime and runtime.get("specName") in PQ_SPEC_NAMES:
            require(ident.get("scheme", "ml-dsa-65").lower() == "ml-dsa-65", "Silt requires an ML-DSA-65 work key file")
        return bytes.fromhex(ident['public_key'] if ident.get('scheme') == 'sr25519' else ident['account'])
    require(not runtime or runtime.get("specName") not in PQ_SPEC_NAMES, "Silt requires an ML-DSA-65 work key file")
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


def prepare_reveal_file(scores_file, output):
    """Persist a complete, private preimage before a validator can commit its hash."""
    with Path(scores_file).open("rb") as source:
        raw = source.read(65_537)
    require(len(raw) <= 65_536, "scores file exceeds 64 KiB")
    scores = json.loads(raw)
    require(isinstance(scores, dict) and set(scores) == {"uids", "weights", "version_key"}
            and type(scores["version_key"]) is int and all(
                isinstance(scores[k], list) and all(type(v) is int for v in scores[k])
                for k in ("uids", "weights")), "scores JSON requires integer uids, weights and version_key")
    save_reveal(output, bytes(32), scores["uids"], scores["weights"], scores["version_key"])
    return {"file": str(Path(output))}


def save_reveal(output, hotkey, uids, weights, version_key):
    """Create an owner-only, non-overwriting reveal before returning its commitment inputs."""
    salt = [secrets.randbits(16) for _ in range(16)]
    fields = reveal_fields(hotkey, uids, weights, salt, version_key)
    record = dict(uids=fields["uids"], weights=fields["values"], version_key=fields["version_key"], salt=salt)
    data = json.dumps(record, separators=(",", ":")).encode("ascii")
    require(len(data) <= 65_536, "prepared reveal exceeds 64 KiB")
    target = Path(output)
    with tempfile.NamedTemporaryFile(dir=target.parent, prefix=".silt-reveal-") as staged:
        staged.write(data)
        staged.flush()
        os.fsync(staged.fileno())
        os.link(staged.name, target)
        directory = os.open(target.parent, os.O_RDONLY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
    return fields


def require_reveal_window(queued, digest):
    """Check the finalized queue before any network request includes the secret row."""
    policy = queued["policy"]
    require(policy["period"], "manual commit/reveal is disabled")
    windows = [c["epoch"] + policy["period"] for c in queued["commits"] if c["hash"] == list(digest)]
    require(windows, "no finalized commitment matches this wallet and reveal file")
    current = policy["epoch"]
    require(max(windows) >= current, f"weight commitment expired after epoch {max(windows)} (current epoch {current})")
    if current not in windows:
        upcoming = min(w for w in windows if w > current)
        raise ValueError(f"wait for reveal epoch {upcoming} (current epoch {current})")
