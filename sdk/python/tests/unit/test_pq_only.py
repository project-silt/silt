"""Silt v2 accepts only post-quantum signers (Lee, Dec 10).

The SDK makes fixed ML-DSA-65 wallets by default, refuses to create or restore a
classical wallet, and refuses to sign with a classical key before anything is sent.
Every PQ type still signs.
"""

from __future__ import annotations

import asyncio
import json
from types import SimpleNamespace

import pytest

from bittensor import wallets
from bittensor._transport.extrinsics import create_signed_extrinsic
from bittensor.sp_core import (
    CLASSICAL_SIGNERS_ENV,
    CRYPTO_ECDSA,
    CRYPTO_ED25519,
    CRYPTO_HASHED,
    CRYPTO_HASHED_ED25519,
    CRYPTO_MLDSA65_FIXED,
    CRYPTO_SR25519,
    DEFAULT_CRYPTO_TYPE,
    PQ_CRYPTO_TYPES,
    ClassicalSignerError,
    Keypair,
    require_silt_signer,
)
from bittensor.wallet import Wallet
from tests.unit.test_wallet_crypto_types import invoke
from tests.unit.test_wallet_crypto_types import wallet_path as wallet_path

CLASSICAL = [CRYPTO_SR25519, CRYPTO_ED25519, CRYPTO_ECDSA, CRYPTO_HASHED, CRYPTO_HASHED_ED25519]
CREATABLE_CLASSICAL = [CRYPTO_SR25519, CRYPTO_ED25519, CRYPTO_HASHED, CRYPTO_HASHED_ED25519]


@pytest.fixture(autouse=True)
def strict(monkeypatch):
    """This file tests the real policy: no unit-suite opt-out."""
    monkeypatch.delenv(CLASSICAL_SIGNERS_ENV, raising=False)


def test_new_wallets_are_fixed_mldsa65(wallet_path):
    assert DEFAULT_CRYPTO_TYPE == CRYPTO_MLDSA65_FIXED
    wallet = wallets.create("pq", "default", str(wallet_path), use_password=False)
    assert wallet.coldkey.crypto_type == CRYPTO_MLDSA65_FIXED
    assert wallet.hotkey.crypto_type == CRYPTO_MLDSA65_FIXED


def test_cli_create_defaults_to_mldsa65(wallet_path):
    result = invoke("create", "--no-password")
    assert result.exit_code == 0, result.output
    wallet = Wallet("schemes", path=str(wallet_path))
    assert wallet.coldkey.crypto_type == CRYPTO_MLDSA65_FIXED
    assert wallet.hotkey.crypto_type == CRYPTO_MLDSA65_FIXED


@pytest.mark.parametrize("scheme", ["sr", "sr25519", "ed", "ed25519"])
@pytest.mark.parametrize("mode", ["standard", "hashed"])
def test_cli_refuses_classical_wallets_before_writing(wallet_path, scheme, mode):
    result = invoke("create", "--crypto-type", scheme, "--type", mode, "--no-password")
    assert result.exit_code != 0
    assert "Silt v2 does not accept" in json.dumps(result.output)
    assert not any(wallet_path.rglob("coldkey"))


@pytest.mark.parametrize("crypto_type", CREATABLE_CLASSICAL)
def test_sdk_refuses_to_create_or_restore_classical_keys(tmp_path, crypto_type):
    wallet = Wallet("classic", path=str(tmp_path))
    with pytest.raises(ClassicalSignerError, match="Silt v2 does not accept"):
        wallet.create_new_coldkey(use_password=False, suppress=True, crypto_type=crypto_type)
    with pytest.raises(ClassicalSignerError):
        wallet.regenerate_coldkey(
            seed=bytes([7]) * 32, crypto_type=crypto_type, use_password=False, suppress=True
        )
    with pytest.raises(ClassicalSignerError):
        wallet.create_new_hotkey(use_password=False, suppress=True, crypto_type=crypto_type)
    assert not any(tmp_path.rglob("coldkey")) and not any(tmp_path.rglob("default"))


def test_watch_only_classical_addresses_stay_allowed(tmp_path):
    """A public key signs nothing; listing or receiving to it is not signing."""
    wallet = Wallet("watch", path=str(tmp_path))
    public = Keypair.create_from_uri("//Alice")
    wallet.regenerate_coldkeypub(
        ss58_address=public.ss58_address, overwrite=True, crypto_type=CRYPTO_SR25519
    )
    assert wallet.coldkeypub.ss58_address == public.ss58_address


@pytest.mark.parametrize("crypto_type", CLASSICAL)
def test_classical_signers_are_refused_before_signing(crypto_type):
    keypair = SimpleNamespace(crypto_type=crypto_type, ss58_address="5Fake")
    with pytest.raises(ClassicalSignerError, match="cannot sign a transaction"):
        # Refused before the codec is touched: nothing is built, signed or sent.
        asyncio.run(
            create_signed_extrinsic(
                None,
                None,
                keypair,
                era="00",
                nonce=0,
                genesis_hash="0x00",
                era_block_hash="0x00",
            )
        )


def test_fee_estimate_for_a_classical_signer_is_refused_too():
    keypair = SimpleNamespace(crypto_type=CRYPTO_SR25519, ss58_address="5Fake")
    with pytest.raises(ClassicalSignerError):
        asyncio.run(
            create_signed_extrinsic(
                None,
                None,
                keypair,
                era="00",
                nonce=0,
                genesis_hash="0x00",
                era_block_hash="0x00",
                signature=b"\x01" + b"\x00" * 64,
            )
        )


@pytest.mark.parametrize("crypto_type", PQ_CRYPTO_TYPES)
def test_post_quantum_signers_pass(crypto_type):
    require_silt_signer(SimpleNamespace(crypto_type=crypto_type))


def test_external_classical_signature_is_refused():
    with pytest.raises(ClassicalSignerError, match="attach an external signature"):
        require_silt_signer(CRYPTO_ED25519, action="attach an external signature")
