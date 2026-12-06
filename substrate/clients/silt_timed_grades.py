"""Quicknet-encrypted subnet grades and an independently funded reveal relayer."""
import json
import math
import secrets
import struct
import subprocess
import sys
import time
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.request import urlopen

from sdk_wallet import PQ_SPEC_NAMES, check_targets, require, uid_limits
from silt_weight_commits import reveal_fields, wallet_hotkey, weight_hash

QUICKNET_GENESIS = 1692803367
QUICKNET_PERIOD = 3
QUICKNET_HASH = "52db9ba70e0cc0f6eaf7803dd07447a1f5477735fd3f661792ba94600c84e971"
HEADER = struct.Struct("<4s32sQ32sQ32sH")
PAIR = struct.Struct("<HH")


def drand():
    try:
        import bittensor_core
        return bittensor_core
    except ImportError:
        # Existing v9/v10 worker environments already include the same Quicknet primitives.
        try:
            import bittensor_drand
            return bittensor_drand
        except ImportError as exc:
            binding = "bittensor-drand==1.3.0" if sys.version_info < (3, 10) else "bittensor-core==0.1.14"
            raise ValueError(f"install {binding} in the Python environment running siltcli "
                             "for encrypted grade submission or relay") from exc


def seal(genesis, netuid, hotkey, uids, weights, version_key, reveal_round, mechanism=0):
    salt = secrets.token_bytes(32)
    fields = reveal_fields(hotkey, uids, weights, struct.unpack("<16H", salt), version_key)
    network = bytes.fromhex(genesis.removeprefix("0x"))
    require(len(network) == 32 and 1 <= reveal_round < 2**64, "invalid genesis or Quicknet round")
    plain = HEADER.pack(b"SGW1", network, netuid, bytes(hotkey), version_key, salt, len(uids))
    plain += b"".join(PAIR.pack(uid, weight) for uid, weight in zip(fields["uids"], fields["values"]))
    if mechanism:
        plain = b"SGM1" + bytes([mechanism]) + plain
    ciphertext, received = drand().encrypt_at_round(plain, reveal_round)
    require(received == reveal_round and len(ciphertext) <= 4096, "encrypted grade exceeds the envelope limit")
    return dict(round=reveal_round, commit_hash=list(weight_hash(netuid, fields, mechanism)), ciphertext=list(ciphertext))


def open_grade(genesis, netuid, envelope, signature, mechanism=0):
    encrypted = bytes(envelope["ciphertext"])
    pulse = bytes.fromhex(signature)
    require(len(pulse) == 48 and 0 < len(encrypted) <= 4096, "invalid timed grade or beacon signature length")
    # A faulty native decoder or malformed ciphertext must not take the daemon down with it.
    try:
        decoded = subprocess.run(
            [sys.executable, __file__, "--decode"],
            input=pulse + encrypted, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=8,
        )
    except subprocess.TimeoutExpired as error:
        raise ValueError("Quicknet grade decoder timed out") from error
    require(decoded.returncode == 0, "Quicknet grade could not be decrypted with that signature")
    raw = decoded.stdout
    if mechanism:
        require(raw.startswith(b"SGM1"+bytes([mechanism])),"decrypted grade is for another mechanism")
        raw = raw[5:]
    require(len(raw) >= HEADER.size, "short decrypted grade")
    tag, network, target_netuid, hotkey, version, salt, n = HEADER.unpack_from(raw)
    require(tag == b"SGW1" and network.hex() == genesis.removeprefix("0x") and netuid == target_netuid,
            "decrypted grade is for another chain or subnet")
    require(len(raw) == HEADER.size + n * PAIR.size and n <= 513, "malformed decrypted UID row")
    pairs = list(PAIR.iter_unpack(raw[HEADER.size:]))
    fields = reveal_fields(hotkey, [i for i, _ in pairs], [w for _, w in pairs], struct.unpack("<16H", salt), version)
    require(weight_hash(netuid, fields, mechanism) == bytes(envelope["commit_hash"]), "decrypted grade differs from signed hash")
    return fields


def encrypted_submission(chain, asset, key, uids, weights, version_key, height, block, mechanism=0, policy=None):
    runtime = chain.call("state_getRuntimeVersion", block)
    require(runtime.get("specName") not in PQ_SPEC_NAMES, "new Quicknet timelocks are disabled on silt-pq. "
            "Use weights set --save-reveal PATH or commit_weights and reveal_weights.")
    version = runtime["specVersion"]
    require(version >= 18, "encrypted weights require SDK v18")
    check_targets(uids, uid_limits(chain, asset, block, version)["current"])
    netuid = chain.query({"Netuid": {"asset": asset}}, block)
    epoch = chain.query({"SubnetEpoch": {"asset": asset}}, block)
    if policy is None:
        policy = chain.query({"WeightCommitments": {"asset": asset, "validator": [0] * 32}}, block)["policy"]
    minimum = chain.query({"WeightsVersion": {"asset": asset}}, block)["minimum"]
    require(epoch and policy["period"], "owner must enable a reveal period before encrypted submissions")
    require(policy["pending"] is None and version_key >= minimum, "reveal policy changing or weights version too old")
    # Use the expected start of the commit's reveal window, taking next-block inclusion into account.
    # The epoch enforces the actual lower bound even if chain time and the beacon diverge.
    tempo = epoch["config"]["tempo"]
    until = tempo - ((height - epoch["through"] + 1) % tempo) + 1 + (policy["period"] - 1) * tempo
    seconds = time.time() + until * 3
    pulse = max(1, math.ceil((seconds - QUICKNET_GENESIS) / QUICKNET_PERIOD) + 1)
    return seal(chain.genesis, netuid, wallet_hotkey(chain.wallet, key, runtime), uids, weights, version_key, pulse, mechanism)


def from_file(file):
    with Path(file).open("rb") as source:
        raw = source.read(65537)
    require(len(raw) <= 65536, "score file exceeds 64 KiB")
    doc = json.loads(raw)
    require(isinstance(doc, dict) and set(doc) == {"uids", "weights", "version_key"},
            "score JSON requires uids, weights and version_key")
    return doc["uids"], doc["weights"], doc["version_key"]


def pulse_signature(number, directory=None):
    if directory:
        source = (Path(directory) / f"{number}.json").open("rb")
    else:
        source = urlopen(f"https://api.drand.sh/{QUICKNET_HASH}/public/{number}", timeout=5)
    with source:
        payload = source.read(4097)
    require(len(payload) <= 4096, "Quicknet pulse too large")
    doc = json.loads(payload)
    require(doc["round"] == number and isinstance(doc["signature"], str)
            and len(doc["signature"]) == 96 and len(bytes.fromhex(doc["signature"])) == 48,
            "wrong Quicknet pulse or signature")
    return doc["signature"]


def relay_one(chain, key, asset, netuid, operator, fee_action, signature_at=pulse_signature, mechanism=0):
    height, block = chain.head()
    query = {"asset": asset, "operator": operator}
    scoped = chain.query({"MechanismCommitments":dict(query, mechanism=mechanism)},block) if mechanism else None
    if mechanism and scoped is None:
        return None
    envelope = scoped["envelope"] if scoped is not None else chain.query({"TimedGrade":query},block)
    if envelope is None:
        return None
    epoch = (scoped if scoped is not None else chain.query({"WeightCommitments": {"asset": asset, "validator": operator}}, block))["policy"]["epoch"]
    if epoch != envelope["reveal_epoch"]:
        return None
    try:
        signature = signature_at(envelope["round"])
    except HTTPError as error:
        # Quicknet reports 425 if Silt opens its reveal window before the pulse is published.
        if error.code == 425:
            return None
        raise ValueError(f"Quicknet round {envelope['round']} returned HTTP {error.code}") from error
    except URLError as error:
        raise ValueError(f"could not fetch Quicknet round {envelope['round']} ({error.reason})") from error
    fields = open_grade(chain.genesis, netuid, envelope, signature, mechanism)
    relay = {**query, **fields}
    if mechanism:
        scoped_relay=dict(asset=asset,mechanism=mechanism,operator=operator,data=fields)
        preview={"CheckMechanismRelay":scoped_relay}
        call={"MechanismGrade":dict(asset=asset,mechanism=mechanism,grade={"Relay":dict(operator=operator,data=fields)})}
    else:
        preview={"CheckTimedGrade":relay}
        call={"RelayTimedWeights":relay}
    reason = chain.query(preview, block)
    require(reason is None, f"chain declined the timed grade preview: {reason}")
    return chain.send(key, fee_action(height, call))


def serve(chain, key, asset, operators, fee_action, once=False, poll=3, pulse_directory=None, mechanism=0):
    require(len(set(bytes(o) for o in operators)) == len(operators) and 1 <= len(operators) <= 512,
            "select distinct validator staking addresses")
    require(1 <= poll <= 60, "choose a poll interval between 1 and 60 seconds")
    netuid = chain.query({"Netuid": {"asset": asset}})
    require(netuid, "unknown subnet")
    # Restarting rebuilds work from finalized envelopes. Backoff is per operator.
    retry = {}
    while True:
        finalized = []
        for operator in operators:
            oid = bytes(operator)
            until, wait = retry.get(oid, (0, poll))
            if time.monotonic() < until:
                continue
            try:
                result = relay_one(chain, key, asset, netuid, operator, fee_action,
                                   lambda r: pulse_signature(r, pulse_directory), mechanism)
                if result:
                    brief = {k: result[k] for k in ("height", "block", "extrinsic_hash")}
                    finalized.append(brief)
                    if not once:
                        print(f"Relayed timed grade at finalized block {brief['height']}", flush=True)
                retry.pop(oid, None)
            except Exception as error:
                if once:
                    raise
                print(f"Timed relay for {oid.hex()[:12]} will retry: {error}", file=sys.stderr, flush=True)
                retry[oid] = (time.monotonic() + wait, min(wait * 2, 30))
        if once:
            return {"relayed": finalized}
        time.sleep(poll)


if __name__ == "__main__" and sys.argv[1:] == ["--decode"]:
    if sys.platform.startswith(("linux", "darwin")):
        import resource
        resource.setrlimit(resource.RLIMIT_CPU, (5, 5))
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
        if sys.platform.startswith("linux"):
            _, hard = resource.getrlimit(resource.RLIMIT_AS)
            cap = 512 * 1024 * 1024 if hard == resource.RLIM_INFINITY else min(hard, 512 * 1024 * 1024)
            resource.setrlimit(resource.RLIMIT_AS, (cap, cap))
    data = sys.stdin.buffer.read(4096 + 49)
    require(48 < len(data) <= 4096 + 48, "invalid decoder input")
    raw = drand().decrypt_with_signature(data[48:], data[:48].hex())
    require(len(raw) <= HEADER.size + 5 + 513 * PAIR.size, "decrypted grade exceeds the row limit")
    sys.stdout.buffer.write(raw)
