"""siltcli talks only to Silt networks, and checks it is the right one (W7 I-9, Dec 10)."""

from __future__ import annotations

import asyncio

import pytest

from bittensor import settings
from bittensor.client import Client
from bittensor.result import BittensorError
from tests.harness.fake_substrate import FakeSubstrate

TESTNET_GENESIS = "0x7e6233535948db78e956e2ff6954a51198e17a98a03eed03629d764c7962a534"


def test_the_default_is_the_silt_testnet_and_no_bittensor_network_is_known():
    assert settings.DEFAULT_NETWORK == "silt-testnet"
    assert settings.GENESIS_HASHES["silt-testnet"] == TESTNET_GENESIS
    known = " ".join(
        [
            *settings.NETWORKS,
            *(url or "" for url in settings.NETWORKS.values()),
            *settings.NETWORK_ALIASES,
            *(u for urls in settings.FALLBACK_ENDPOINTS.values() for u in urls),
            *(u for urls in settings.ARCHIVE_ENDPOINTS.values() for u in urls),
        ]
    ).lower()
    for name in ("finney", "opentensor", "latent", "bittensor", "test.finney"):
        assert name not in known
    assert settings.FALLBACK_ENDPOINTS["silt-testnet"] == ["wss://testnet-rpc.siltnetwork.org"]


class _Chain(FakeSubstrate):
    def __init__(self, genesis: str):
        super().__init__()
        self.genesis = genesis
        self.closed = False

    async def block_hash(self, block=None):
        return self.genesis if block == 0 else await super().block_hash(block)

    async def close(self):
        self.closed = True


def test_connect_refuses_another_chain_under_a_silt_name():
    bittensor_like = _Chain("0x" + "2f" * 32)
    client = Client("silt-testnet", substrate=bittensor_like)
    with pytest.raises(BittensorError, match="is not silt-testnet: its genesis hash is 0x2f2f"):
        asyncio.run(client.connect())
    assert bittensor_like.closed


def test_connect_accepts_the_silt_testnet():
    client = Client("silt-testnet", substrate=_Chain(TESTNET_GENESIS.upper().replace("0X", "0x")))
    assert asyncio.run(client.connect()) is client


def test_unpinned_networks_are_not_checked():
    client = Client("local", substrate=_Chain("0x" + "00" * 32))
    assert asyncio.run(client.connect()) is client


def test_bittensor_chains_are_refused_on_every_network():
    # W7 (Dec 10): even `local` or a raw endpoint must not be a Bittensor node.
    for genesis in settings.BITTENSOR_GENESIS_HASHES:
        chain = _Chain(genesis)
        with pytest.raises(BittensorError, match="not a Silt network"):
            asyncio.run(Client("local", substrate=chain).connect())
        assert chain.closed


def test_bittensor_environment_variables_are_not_read(monkeypatch):
    monkeypatch.delenv("SILT_CHAIN_ENDPOINT", raising=False)
    monkeypatch.setenv("BT_CHAIN_ENDPOINT", "wss://entrypoint-finney.opentensor.ai:443")
    assert settings._env("CHAIN_ENDPOINT") is None
    monkeypatch.setenv("SILT_CHAIN_ENDPOINT", "ws://127.0.0.1:9955")
    assert settings._env("CHAIN_ENDPOINT") == "ws://127.0.0.1:9955"


def test_silt_mainnet_is_refused_until_its_genesis_is_pinned(monkeypatch):
    monkeypatch.setitem(settings.NETWORKS, "silt-mainnet", "wss://example.org")
    with pytest.raises(ValueError, match="silt-mainnet is not available"):
        settings.resolve_endpoint("silt-mainnet")
    with pytest.raises(ValueError, match="silt-mainnet is not available"):
        settings.resolve_endpoint("mainnet")


def test_wallet_history_sends_no_address_anywhere(monkeypatch):
    # W7: upstream sent the coldkey to api.taomarketcap.com. Silt refuses without a request.
    import urllib.request

    from typer.testing import CliRunner

    from bittensor.cli.main import app

    def no_network(*_a, **_k):
        raise AssertionError("wallet history made a network request")

    monkeypatch.setattr(urllib.request, "urlopen", no_network)
    result = CliRunner().invoke(app, ["wallet", "history"])
    assert result.exit_code == 1
    assert "not available on Silt yet" in result.output
