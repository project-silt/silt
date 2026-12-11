"""Network presets and chain constants.

This is the single place that knows about networks and chain-wide magic numbers.
Everything else takes an explicit endpoint or a network name resolved here.
"""

import os
from typing import Optional

SS58_FORMAT = 42

TAO_SYMBOL = "\u03c4"  # τ
ALPHA_SYMBOL = "\u03b1"  # α

RAO_PER_TAO = 10**9
GAMMA_UNITS = 10**9

# Max value of a u16 weight, used for on-chain weight normalization.
U16_MAX = 65535

BLOCKTIME = 12.0

DEFAULT_ERA_PERIOD = 128

# MEV-shielded extrinsics must use a short-lived era: the inner extrinsic has to
# stay valid only until the block author reveals and executes it. The chain's
# CheckMortality extension rejects shielded submissions with an era period
# above 8 blocks (MAX_SHIELD_ERA_PERIOD in the runtime), so this must not
# exceed 8.
MEV_SHIELD_ERA_PERIOD = 8

GLOBAL_MAX_SUBNET_COUNT = 4096

# W7 I-9 (Dec 10): this SDK knows only Silt networks. Upstream's finney/test/archive/devnet
# presets and their opentensor/latent pools are gone, so no default can reach a Bittensor node.
# Ported from siltcli v2 (branch silt/siltcli-v2, commits 3ff3e6b2b and 57172bce7).
def _env(name: str) -> Optional[str]:
    """Read ``SILT_<name>``. Upstream's ``BT_<name>`` is NOT read (W7, Dec 10): a Bittensor
    user's ``BT_CHAIN_ENDPOINT`` would otherwise point ``local`` and ``dev`` at finney."""
    return os.getenv("SILT_" + name)


NETWORKS: dict[str, Optional[str]] = {
    # A node on this machine, e.g. your own synced node or `node-subtensor --dev --one --tmp`.
    "local": _env("CHAIN_ENDPOINT") or "ws://127.0.0.1:9944",
    "dev": _env("CHAIN_ENDPOINT") or "ws://127.0.0.1:9944",
    # The public Silt v2 testnet (chain id `silt-testnet`). Its DNS name,
    # testnet-rpc.siltnetwork.org, is the fallback until it resolves.
    "silt-testnet": _env("TESTNET_ENDPOINT") or "wss://157-245-5-251.sslip.io/",
    # Silt v2 mainnet, from block 400,001. Same accounts and balances as v1.
    "silt-mainnet": _env("MAINNET_ENDPOINT"),
}
# Short names accepted for --network.
NETWORK_ALIASES = {"testnet": "silt-testnet", "mainnet": "silt-mainnet", "silt": "silt-mainnet"}

# The only published Silt network.
DEFAULT_NETWORK = "silt-testnet"

# Genesis hash each named network must have: Client.connect refuses a chain with any other,
# so a wrong endpoint (or a Bittensor node) under a Silt name is caught before any read or
# signature. silt-testnet's was read from its node on Dec 10, 2026. Silt v2 mainnet continues
# the v1 chain; its hash is added when its v2 endpoint is published.
GENESIS_HASHES: dict[str, str] = {
    "silt-testnet": "0x7e6233535948db78e956e2ff6954a51198e17a98a03eed03629d764c7962a534",
}

# Bittensor chains, refused on every network (W7, Dec 10): finney, its testnet and devnet.
# A node with one of these genesis hashes is never a Silt node, whatever the endpoint says.
BITTENSOR_GENESIS_HASHES: dict[str, str] = {
    "0x2f0555cc76fc2840a25a6ea3b9637146806f1f44b090c175ffde2a7e5ab36c03": "Bittensor finney",
    "0x8f9cf856bf558a14440e75569c9e58594757048d7b3a84b5d25f6bd978263105": "Bittensor testnet",
    "0x077899043eb684c5277b6814a39161f4ce072b45e782e12c81a521c63fb4f3e5": "Bittensor devnet",
}

# Polkadot Vault address QRs carry a genesis hash. Silt v2 mainnet's is not published yet,
# so the check is skipped until then.
FINNEY_GENESIS_HASH: Optional[str] = None
VAULT_GUIDE_URL = "https://siltnetwork.org/docs/"

# Public fallback and archive pools, keyed by network label. Only Silt's own nodes.
FALLBACK_ENDPOINTS: dict[str, list[str]] = {
    "silt-testnet": ["wss://testnet-rpc.siltnetwork.org"],
}
ARCHIVE_ENDPOINTS: dict[str, list[str]] = {}


def default_fallback_endpoints(network: str) -> list[str]:
    """Default fallback endpoints for a network label (or a known endpoint URL)."""
    label = _REVERSE_NETWORKS.get(network, network)
    primary = NETWORKS.get(label)
    return [url for url in FALLBACK_ENDPOINTS.get(label, []) if url != primary]


def default_archive_endpoints(network: str) -> list[str]:
    """Default archive endpoints for a network label (or a known endpoint URL)."""
    label = _REVERSE_NETWORKS.get(network, network)
    return list(ARCHIVE_ENDPOINTS.get(label, []))


def resolve_endpoint(network: str) -> tuple[str, str]:
    """Resolve a network name or raw ws(s):// URL into (network_label, endpoint_url).

    A bare ``ws://`` or ``wss://`` string is treated as a direct endpoint.
    """
    if network.startswith("ws://") or network.startswith("wss://"):
        label = _REVERSE_NETWORKS.get(network, network)
        return label, network
    network = NETWORK_ALIASES.get(network, network)
    if network not in NETWORKS:
        raise ValueError(
            f"Unknown network {network!r}. Known networks: {sorted(NETWORKS)}, "
            "or pass a ws:// / wss:// endpoint directly."
        )
    if network == "silt-mainnet" and network not in GENESIS_HASHES:
        # W7 (Dec 10): nothing could check that an endpoint given for silt-mainnet is Silt v2
        # mainnet, so it is refused until its genesis hash is published and pinned above.
        raise ValueError(
            "silt-mainnet is not available in this SDK yet: its genesis hash is pinned when "
            "Silt v2 mainnet's spec is published. Use silt-testnet, or pass a ws(s):// endpoint."
        )
    endpoint = NETWORKS[network]
    if endpoint is None:
        variable = "SILT_" + network.removeprefix("silt-").upper() + "_ENDPOINT"
        raise ValueError(
            f"{network} has no published endpoint in this SDK yet. Pass a "
            f"wss://<node> endpoint or set {variable}."
        )
    return network, endpoint


_REVERSE_NETWORKS = {url: name for name, url in NETWORKS.items() if url}

# The published SDK/CLI documentation site (docs pages referenced from CLI
# output link here).
DOCS_URL = "https://www.bittensor.com/docs"


def error_docs_url(code_value: str) -> str:
    """Docs explainer page for a semantic error code (e.g. insufficient_balance)."""
    return f"{DOCS_URL}/errors/{code_value.replace('_', '-')}"


def chain_error_docs_url(name: str) -> str:
    """Docs explainer page for an exact chain error name (e.g. SlippageTooHigh).

    The docs keep the on-chain CamelCase name in the URL, so no mangling."""
    return f"{DOCS_URL}/errors/chain/{name}"


def tx_docs_url(op: str) -> str:
    """Docs page for a transaction intent (e.g. add_stake). The page carries
    the parameters, CLI/Python forms, and the on-chain implementation with
    source links."""
    return f"{DOCS_URL}/tx/{op.replace('_', '-')}"


def query_docs_url(name: str) -> str:
    """Docs page for a read (e.g. subnet_hyperparameters), including the
    storage items and runtime APIs it hits with source links."""
    return f"{DOCS_URL}/query/{name.replace('_', '-')}"


def guide_docs_url(slug: str) -> str:
    """Docs guide page (e.g. staking, conviction, mining/collateral).
    Command groups link their topic guide from --help."""
    return f"{DOCS_URL}/guides/{slug}"


# Public block-explorer pages for an extrinsic, keyed by network label. ``{id}``
# is the on-chain extrinsic identifier "block_number-index" (index zero-padded
# to 4 digits), the format both taostats and taomarketcap use. taomarketcap is
# preferred because taostats renders 404s for recent extrinsics. Networks that
# no public explorer indexes (test, local) get no link.
# Silt: no Bittensor explorer is linked (W7); Silt's explorer is added when it has stable URLs.
EXPLORER_EXTRINSIC_URLS: dict[str, str] = {}


def explorer_extrinsic_url(network: str, extrinsic_id: str) -> Optional[str]:
    """Explorer page for an extrinsic, or None when the network is not indexed.

    ``network`` may be a network label or an endpoint URL (mapped back to its
    label when it is a known preset).
    """
    label = _REVERSE_NETWORKS.get(network, network)
    template = EXPLORER_EXTRINSIC_URLS.get(label)
    return template.format(id=extrinsic_id) if template else None


# Public explorer pages for accounts, keyed by network label then key kind.
# Hotkeys land on the validator page (stake, APY, take); coldkeys on the
# account page (balance, transfers). Same indexing caveat as extrinsics:
# test/local get no link.
EXPLORER_ACCOUNT_URLS: dict[str, dict[str, str]] = {}


def explorer_account_url(network: str, kind: str, ss58: str) -> Optional[str]:
    """Explorer page for an account, or None when the network is not indexed.

    ``kind`` is ``"hotkey"`` (validator page) or ``"coldkey"`` (account page).
    """
    label = _REVERSE_NETWORKS.get(network, network)
    template = EXPLORER_ACCOUNT_URLS.get(label, {}).get(kind)
    return template.format(ss58=ss58) if template else None


# Public explorer pages for a block, keyed by network label. Same indexing
# caveat as extrinsics: test/local get no link.
EXPLORER_BLOCK_URLS: dict[str, str] = {}


def explorer_block_url(network: str, number: int) -> Optional[str]:
    """Explorer page for a block, or None when the network is not indexed."""
    label = _REVERSE_NETWORKS.get(network, network)
    template = EXPLORER_BLOCK_URLS.get(label)
    return template.format(number=number) if template else None


# Public explorer pages for a subnet, keyed by network label. Same indexing
# caveat as extrinsics: test/local get no link.
EXPLORER_SUBNET_URLS: dict[str, str] = {}


def explorer_subnet_url(network: str, netuid: int) -> Optional[str]:
    """Explorer page for a subnet, or None when the network is not indexed."""
    label = _REVERSE_NETWORKS.get(network, network)
    template = EXPLORER_SUBNET_URLS.get(label)
    return template.format(netuid=netuid) if template else None
