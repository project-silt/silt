"""Post-quantum wallet keys and arbitrary messages / HTTP authentication.

Silt: fixed ML-DSA-65 and Falcon keys (8, 9, 11) sign off-chain proofs
(docs/design/pq-offchain-signatures.md, round trips in test_pq_offchain_signatures.py).
Rotating keys (7, 10, 12) change with every transaction, so they still fail closed, and a
transaction proof is never accepted as a message signature."""

import pytest

from bittensor import http_auth, wallets
from bittensor.sp_core import (
    CRYPTO_ED25519,
    CRYPTO_HASHED,
    CRYPTO_HASHED_ED25519,
    CRYPTO_SR25519,
    Keypair,
)

ROTATING = [7, 10, 12]
FIXED = [8, 9, 11]


@pytest.fixture(params=ROTATING)
def key(request):
    return Keypair.create_from_seed(bytes([82]) * 32, request.param)


@pytest.fixture(params=FIXED)
def fixed_key(request):
    return Keypair.create_from_seed(bytes([82]) * 32, request.param)


def test_rotating_pq_message_signing_is_unsupported(key):
    with pytest.raises(ValueError, match="rotating post-quantum keys cannot sign messages"):
        wallets.sign_message_key("hello", key)


def test_rotating_pq_http_signing_is_unsupported(key):
    with pytest.raises(ValueError, match="rotating post-quantum keys cannot sign HTTP requests"):
        http_auth.sign(key, method="POST", path="/infer", body=b"request")


async def test_rotating_pq_http_signer_preparation_is_unsupported(key):
    with pytest.raises(ValueError, match="rotating post-quantum keys cannot sign HTTP requests"):
        await http_auth.prepare_signer(key, client=None)


def test_rotating_pq_http_verification_is_unsupported(key):
    with pytest.raises(ValueError, match="rotating post-quantum keys cannot authenticate"):
        http_auth.verify(
            {},
            b"request",
            method="POST",
            path="/infer",
            self_hotkey_ss58=key.ss58_address,
            expected_crypto_type=key.crypto_type,
        )


def test_message_verification_does_not_accept_transaction_proofs(fixed_key):
    proof = bytes(fixed_key.sign_mldsa(b"hello"))
    assert wallets.verify_message("hello", proof.hex(), fixed_key.ss58_address, fixed_key.crypto_type) is False
    with pytest.raises(ValueError, match="trusted crypto_type"):
        wallets.verify_message("hello", proof.hex(), fixed_key.ss58_address)


def test_rotating_message_verification_is_unsupported(key):
    proof = bytes(key.sign_mldsa(b"hello"))
    with pytest.raises(ValueError, match="rotating post-quantum keys have no message signatures"):
        wallets.verify_message("hello", proof.hex(), key.ss58_address, key.crypto_type)


@pytest.mark.parametrize("crypto_type", ROTATING)
def test_pq_receiving_address_message_verification_is_unsupported(crypto_type):
    from bittensor.receiving import receiving_address

    key = Keypair.create_from_seed(bytes([82]) * 32, crypto_type)
    proof = bytes(key.sign_mldsa(b"hello"))
    with pytest.raises(ValueError, match="rotating post-quantum keys have no message signatures"):
        wallets.verify_message("hello", proof.hex(), receiving_address(key))


@pytest.mark.parametrize("crypto_type", ROTATING)
@pytest.mark.parametrize("bad_signature", ["not-hex", "0x123"])
def test_pq_receiving_address_malformed_hex_still_raises_unsupported(crypto_type, bad_signature):
    from bittensor.receiving import receiving_address

    key = Keypair.create_from_seed(bytes([82]) * 32, crypto_type)
    with pytest.raises(ValueError, match="rotating post-quantum keys have no message signatures"):
        wallets.verify_message("hello", bad_signature, receiving_address(key))


@pytest.mark.parametrize("pq_crypto_type", ROTATING)
@pytest.mark.parametrize(
    "trusted_classical",
    [CRYPTO_ED25519, CRYPTO_SR25519, CRYPTO_HASHED, CRYPTO_HASHED_ED25519],
)
def test_pq_receiving_address_returns_false_for_trusted_classical_crypto_type(
    pq_crypto_type, trusted_classical
):
    from bittensor.receiving import receiving_address

    key = Keypair.create_from_seed(bytes([82]) * 32, pq_crypto_type)
    proof = bytes(key.sign_mldsa(b"hello"))
    address = receiving_address(key)
    assert wallets.verify_message("hello", proof.hex(), address, trusted_classical) is False
    assert wallets.verify_message("hello", "not-hex", address, trusted_classical) is False


@pytest.mark.parametrize("bad_signature", ["not-hex", "0x123"])
def test_cli_pq_receiving_address_malformed_signature_is_unsupported(bad_signature):
    from typer.testing import CliRunner

    from bittensor.cli.main import app
    from bittensor.receiving import receiving_address

    key = Keypair.create_from_seed(bytes([82]) * 32, 7)
    result = CliRunner().invoke(
        app,
        ["--json", "wallet", "verify", "--message", "hello", "--signature", bad_signature,
         "--ss58", receiving_address(key)],
    )
    assert result.exit_code == 1, result.output
    assert "rotating post-quantum keys have no message signatures" in result.output


def test_cli_pq_message_sign_and_verify_round_trip(fixed_key, tmp_path, monkeypatch):
    import json

    from typer.testing import CliRunner

    from bittensor.cli.context import AppContext
    from bittensor.cli.main import app
    from bittensor.wallet import Wallet

    wallet = Wallet("pq", path=str(tmp_path))
    wallet.coldkey_file.set_keypair(fixed_key, encrypt=False)
    wallet.coldkeypub_file.set_keypair(fixed_key.public_only(), encrypt=False)
    monkeypatch.setattr(AppContext, "run", lambda *_: pytest.fail("must not query the chain"))
    signed = CliRunner().invoke(
        app,
        ["--yes", "--json", "--wallet-path", str(tmp_path), "--wallet", "pq",
         "wallet", "sign", "--message", "hello"],
    )
    assert signed.exit_code == 0, signed.output
    signature = json.loads(signed.output)["signed_message"]
    verified = CliRunner().invoke(
        app,
        ["--json", "wallet", "verify", "--message", "hello", "--signature", signature,
         "--ss58", fixed_key.ss58_address],
    )
    assert verified.exit_code == 0, verified.output


def test_cli_pq_message_signing_fails_without_querying_chain(key, tmp_path, monkeypatch):
    from typer.testing import CliRunner

    from bittensor.cli.context import AppContext
    from bittensor.cli.main import app
    from bittensor.wallet import Wallet

    wallet = Wallet("pq", path=str(tmp_path))
    wallet.coldkey_file.set_keypair(key, encrypt=False)
    wallet.coldkeypub_file.set_keypair(key.public_only(), encrypt=False)
    monkeypatch.setattr(AppContext, "run", lambda *_: pytest.fail("must not query the chain"))
    result = CliRunner().invoke(
        app,
        ["--yes", "--json", "--wallet-path", str(tmp_path), "--wallet", "pq",
         "wallet", "sign", "--message", "hello"],
    )
    assert result.exit_code == 1, result.output
    assert "rotating post-quantum keys cannot sign messages" in result.output
