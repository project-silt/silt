# Silt documentation

[Read the published handbook](https://siltnetwork.org/docs/) or [open the offline website](site/index.html) from the checkout. The offline copy includes the public guides and works without Docker. Links to supporting source files open on GitHub. The Markdown guides below can also be read on GitHub.

The launch and tokenomics guides describe the rules for a new network. The [audit record](review.md) identifies the software used in each rehearsal.

Already operating a Bittensor subnet? The [migration guide](bittensor-pilot.md) starts with the owner, miner, validator and staker roles. It includes a v11 worker example, the integration changes each SDK family needs, and the account and payout checks to make before inviting participants.

- [Why Silt chose SCP and how it works](silt-consensus.md)
- [How Silt works](network.md)
- [SILT tokenomics, halvings and the mining-to-staking handoff](tokenomics.md)
- [Nodes, network operation and mainnet launch](launch.md)
- [siltcli for miners, validators and nominators](siltcli.md)
- [Install, recover and use the browser wallet](browser-wallet.md)
- [The Alpha Market, trading pairs and fees](alpha-markets.md)
- [Subnet ownership, mining, validation and dividends](subnet-guide.md)
- [Pilot an existing Bittensor subnet on Silt](bittensor-pilot.md)
- [Developer guide to RPC, pallets, signing and Bittensor SDK migration](developers.md)
- [Audit findings and release work](review.md)

This workspace already contains the wallet sources in `tools/silt-wallet`. In a fresh public clone, `git submodule update --init --recursive` fetches the pinned wallet. To regenerate the local static site, run `uv run --script docs/build_site.py` from the checkout. With Python and the declared Markdown renderer already installed, `python3 docs/build_site.py` also works. Distribute the contents of `docs/site/` together. Preview just that directory when using an HTTP server. The site has no wallet connection and needs no RPC endpoint.
