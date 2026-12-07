"""Offline account-key rotation transcript pinned to heights from the live rehearsal."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

OLD = "ML-DSA-65"
NEW = "SLH-DSA-SHA2-128s"
# Pin the complete DER SubjectPublicKeyInfo prefix, including the suite OID.
SPKI = {OLD: ("308207b2300b0609608648016503040312038207a100", 1952),
        NEW: ("3030300b0609608648016503040314032100", 32)}


def wire(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode("ascii")


def openssl(*args, data=None, check=True):
    return subprocess.run(["openssl", *args], input=data, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, check=check)


def identity(keys):
    return hashlib.sha384(b"silt-offline-rehearsal/account/v1\0" + keys[OLD]).hexdigest()[:64]


def keys_from_public(record):
    if set(record) != set(SPKI):
        raise ValueError("unexpected public key set")
    keys = {suite: base64.b64decode(record[suite], validate=True) for suite in SPKI}
    for suite, (prefix, size) in SPKI.items():
        raw = keys[suite]
        expected = bytes.fromhex(prefix)
        if len(raw) != len(expected) + size or not raw.startswith(expected):
            raise ValueError("public key uses the wrong scheme")
    return keys


def statements(live, keys):
    old_block = live["launchPayment"]["block"]
    new_block = live["finalizedHash"]
    common = dict(protocol="silt-offline-account-rehearsal-v1", genesis=live["genesis"],
                  account=identity(keys))
    update = dict(common, nonce=1, block=old_block, successor=NEW,
                  newPublicKeySha384=hashlib.sha384(keys[NEW]).hexdigest())
    pay = dict(common, nonce=2, block=new_block, purpose="payment-instruction",
               recipient="71" * 32, grains=10_000_000)
    return {
        "authorize": (OLD, dict(update, purpose="authorize-replacement")),
        "possess": (NEW, dict(update, purpose="prove-possession")),
        "pay": (NEW, pay),
        "stale": (OLD, pay),
    }


def create(path, live, temp):
    pub = {}
    for suite in SPKI:
        private = temp / (suite + ".pem")
        openssl("genpkey", "-algorithm", suite, "-out", private)
        raw = openssl("pkey", "-in", private, "-pubout", "-outform", "DER").stdout
        pub[suite] = base64.b64encode(raw).decode()
    keys = keys_from_public(pub)
    sigs = {}
    for name, (suite, msg) in statements(live, keys).items():
        source = temp / "message"
        source.write_bytes(wire(msg))
        sig = openssl("pkeyutl", "-sign", "-rawin", "-inkey", temp / (suite + ".pem"),
                      "-in", source).stdout
        sigs[name] = base64.b64encode(sig).decode()
    path.write_text(json.dumps({"publicKeys": pub, "signatures": sigs}, indent=2) + "\n")


def verify(path, live, temp):
    transcript = json.loads(path.read_text())
    keys = keys_from_public(transcript["publicKeys"])
    signatures = {k: base64.b64decode(v, validate=True) for k, v in transcript["signatures"].items()}
    expected = statements(live, keys)
    if set(signatures) != set(expected):
        raise ValueError("incomplete or unexpected signature set")

    def valid(suite, msg, sig):
        pub, body, signature = [temp / f for f in ("pub.der", "message", "sig")]
        pub.write_bytes(keys[suite])
        body.write_bytes(wire(msg))
        signature.write_bytes(sig)
        return openssl("pkeyutl", "-verify", "-rawin", "-inkey", pub, "-pubin", "-keyform",
                       "DER", "-in", body, "-sigfile", signature, check=False).returncode == 0

    for name, (suite, msg) in expected.items():
        if not valid(suite, msg, signatures[name]):
            raise ValueError(f"invalid {name} signature")
    suite, pay = expected["pay"]
    if (valid(suite, pay, signatures["stale"])
            or valid(OLD, pay, signatures["pay"])
            or valid(suite, dict(pay, nonce=1), signatures["pay"])
            or valid(suite, dict(pay, block=live["launchPayment"]["block"]), signatures["pay"])
            or valid(suite, dict(pay, genesis="0x" + "00" * 32), signatures["pay"])
            or valid(suite, expected["possess"][1], signatures["pay"])):
        raise ValueError("accepted an instruction under the wrong key, nonce, chain, block or purpose")
    print(f"Verified the old authorization, successor proof and payment instruction for {identity(keys)}.")
    print("Off-chain only. Signatures in bytes:", {k: len(v) for k,v in signatures.items()})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["create", "verify"])
    parser.add_argument("live_receipt", type=Path)
    parser.add_argument("transcript", type=Path)
    args = parser.parse_args()
    live = json.loads(args.live_receipt.read_text())
    with tempfile.TemporaryDirectory() as home:
        temp = Path(home)
        if args.mode == "create":
            create(args.transcript, live, temp)
        verify(args.transcript, live, temp)
