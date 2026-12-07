"""Stocktensor's canonical forecast and epoch signatures using enrolled Silt work keys."""
import hashlib
from pathlib import Path

from sdk_wallet import local, require
from stocktensor.protocol import BUNDLE_DOMAIN, FORECAST_DOMAIN

# Archive attestations are never admissible as live jobs. Their typed transcript
# uses the native work context, a protocol-specific challenge and an expired deadline.
ARCHIVE = hashlib.sha256(b"silt/stocktensor/archive/v1").hexdigest()
PUBLIC_KEY_BYTES = 1952
SIGNATURE_BYTES = 3309


def transcript(scope, message, signer):
    forecast = message.startswith(FORECAST_DOMAIN)
    require(forecast or message.startswith(BUNDLE_DOMAIN), "unknown Stocktensor signature purpose")
    author = scope["miner"] if forecast else scope["validator"]
    require(author == signer, "wrong enrolled Stocktensor signer")
    digest = hashlib.sha256(message).hexdigest()
    return dict(genesis=scope["genesis"].removeprefix("0x"), netuid=scope["netuid"],
                validator=scope["validator"], miner=scope["miner"], challenge=ARCHIVE, expires=1,
                job_sha256=digest, result_sha256=digest if forecast else None)


class Signer:
    def __init__(self, scope, key):
        self.scope = scope
        self.key = Path(key)
        self.ss58_address = local("silt-wallet", "address", self.key)["account"]

    def sign(self, message):
        signed = local("silt-wallet", "work-sign", self.key, data={"message": transcript(self.scope, message, self.ss58_address)})
        return bytes.fromhex(signed["public_key"] + signed["signature"])


def verifier(scope):
    """The scope comes from the operator's authenticated directory, independently of the bundle."""
    def verify(message, signature, signer):
        if not isinstance(signature, str) or not signature.startswith("0x") or len(signature) != 2+2*(PUBLIC_KEY_BYTES+SIGNATURE_BYTES):
            return False
        try:
            wire = bytes.fromhex(signature[2:])
            proof = {"public_key": wire[:PUBLIC_KEY_BYTES].hex(), "signature": wire[PUBLIC_KEY_BYTES:].hex()}
            checked = local("silt-wallet", "work-verify", data={"message": transcript(scope, message, signer), "proof": proof})
            return checked["account"] == signer
        except (ValueError, KeyError, TypeError, RuntimeError):
            return False
    return verify
