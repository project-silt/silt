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
