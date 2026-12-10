"""Off-chain post-quantum signatures: signed messages and btauth/1 with fixed ML-DSA-65 and
Falcon hotkeys (docs/design/pq-offchain-signatures.md). Silt accepts only post-quantum
signers, so these are the hotkeys subnets use. Test keys only."""

from __future__ import annotations

import base64
import hashlib

import pytest

from bittensor import http_auth
from bittensor.sp_core import (
    CRYPTO_FALCON512,
    CRYPTO_FALCON1024,
    CRYPTO_MLDSA65,
    CRYPTO_MLDSA65_FIXED,
    OFFCHAIN_HTTP_DOMAIN,
    OFFCHAIN_MESSAGE_DOMAIN,
    Keypair,
    verify_offchain,
)
from bittensor.wallets import sign_message_key, verify_message

FIXED = [CRYPTO_MLDSA65_FIXED, CRYPTO_FALCON512, CRYPTO_FALCON1024]


def dev(uri, crypto):
    seed = hashlib.blake2b(b"silt/dev-uri/v1" + uri.encode(), digest_size=32).digest()
    return Keypair.create_from_seed(seed, crypto)


def test_pinned_vectors_match_rust():
    """Same proofs, byte for byte, as sdk/bittensor-core/tests/offchain_signatures.rs."""
    cases = [
        (CRYPTO_MLDSA65_FIXED, OFFCHAIN_MESSAGE_DOMAIN,
         "b7e81f02fa9adef5e75bc06e402652820d0e3a3364607a1ece90436db42e47ce"),
        (CRYPTO_MLDSA65_FIXED, OFFCHAIN_HTTP_DOMAIN,
         "d79263011cb0258f76343f42958c6211c7f3249b3123f8243539c912590af2bb"),
        (CRYPTO_FALCON512, OFFCHAIN_MESSAGE_DOMAIN,
         "fdd6ca0dc4b939b28483ddfdef3253c7377400addb2d1d60b1edcb5bb4cebdbc"),
        (CRYPTO_FALCON1024, OFFCHAIN_MESSAGE_DOMAIN,
         "721d84bd75974a4e81c59e09bde39fd31e075fb6111fb5e83d7750d247fb5b5d"),
    ]
    for crypto, domain, digest in cases:
        key = dev("//Alice", crypto)
        proof = bytes(key.sign_offchain(domain, b"hello silt", bytes(32)))
        assert hashlib.sha256(proof).hexdigest() == digest
        assert verify_offchain(domain, key.ss58_address, b"hello silt", proof)


def _account_from_proof(proof: bytes) -> bytes:
    """Independent re-implementation of the doc's account derivation (hashlib only)."""
    profile = proof[1]
    pk_len = {5: 1952, 7: 897, 9: 1793}[profile]
    pk = proof[2 : 2 + pk_len]
    if profile == 5:
        commitment = hashlib.shake_256(b"silt/ms/v2/key" + bytes([2, 4]) + pk).digest(64)
        domain = b"silt/ms/v2/account"
    else:
        commitment = hashlib.shake_256(b"silt/falcon/v1/key" + bytes([2, profile]) + pk).digest(64)
        domain = b"silt/falcon/v1/account"
    return hashlib.blake2b(domain + bytes([2, profile]) + commitment, digest_size=32).digest()


@pytest.mark.parametrize("crypto", FIXED)
def test_documented_account_derivation(crypto):
    from bittensor.sp_core import ss58_decode

    key = dev("//Alice", crypto)
    proof = bytes(key.sign_offchain(OFFCHAIN_MESSAGE_DOMAIN, b"x"))
    decoded = ss58_decode(key.ss58_address)
    if isinstance(decoded, str):
        decoded = bytes.fromhex(decoded.removeprefix("0x"))
    assert _account_from_proof(proof) == bytes(decoded)


@pytest.mark.parametrize("crypto", FIXED)
def test_wallet_sign_and_verify_message(crypto):
    key = dev("//Bob", crypto)
    signed = sign_message_key("I own this hotkey", key)
    assert verify_message("I own this hotkey", signed["signature"], key.ss58_address)
    assert verify_message("I own this hotkey", signed["signature"], key.ss58_address, crypto)
    assert not verify_message("I own that hotkey", signed["signature"], key.ss58_address)
    other = dev("//Charlie", crypto).ss58_address
    assert not verify_message("I own this hotkey", signed["signature"], other)
    wrong = CRYPTO_FALCON512 if crypto == CRYPTO_MLDSA65_FIXED else CRYPTO_MLDSA65_FIXED
    assert not verify_message("I own this hotkey", signed["signature"], key.ss58_address, wrong)


def test_rotating_keys_cannot_sign_messages():
    with pytest.raises(ValueError, match="rotating"):
        sign_message_key("x", dev("//Alice", CRYPTO_MLDSA65))


@pytest.mark.parametrize("crypto", FIXED)
def test_http_auth_round_trip_with_post_quantum_hotkeys(crypto):
    sender, receiver = dev("//Miner", crypto), dev("//Validator", CRYPTO_MLDSA65_FIXED)
    body = b'{"prompt": "hello"}'
    headers = http_auth.sign(
        sender, method="POST", path="/generate", body=body, receiver_ss58=receiver.ss58_address
    )
    proof = base64.b64decode(headers[http_auth.HEADER_SIGNATURE])
    assert proof[0] == 1 and len(headers[http_auth.HEADER_SIGNATURE]) < 7_100
    caller = http_auth.verify(
        headers, body, method="POST", path="/generate",
        self_hotkey_ss58=receiver.ss58_address, expected_crypto_type=crypto,
        nonce_store=http_auth.InMemoryNonceStore(),
    )
    assert caller.hotkey_ss58 == sender.ss58_address
    with pytest.raises(http_auth.BadSignature):
        http_auth.verify(
            headers, body + b" ", method="POST", path="/generate",
            self_hotkey_ss58=receiver.ss58_address, expected_crypto_type=crypto,
            nonce_store=http_auth.InMemoryNonceStore(),
        )


def test_a_message_proof_is_not_an_http_proof():
    key = dev("//Miner", CRYPTO_MLDSA65_FIXED)
    proof = bytes(key.sign_offchain(OFFCHAIN_MESSAGE_DOMAIN, b"payload"))
    assert not verify_offchain(OFFCHAIN_HTTP_DOMAIN, key.ss58_address, b"payload", proof)
