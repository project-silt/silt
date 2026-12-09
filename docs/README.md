# Silt documentation

[Read the published handbook](https://siltnetwork.org/docs/) or [open the offline website](site/index.html) from the checkout. The Markdown guides below can also be read on GitHub. Every page starts with a short summary and a **Key facts** table, so it reads well for people and for AI agents. Agents can start from [llms.txt](llms.txt), a plain-text index with the main facts.

**Where Silt is today:** mainnet is a live CPU-mined chain. Anyone can mine SILT on Linux (x86-64 or ARM64) or through Docker with the signed v47 release (required before block 300,000). Mining ends at block 400,000, after about 100,000 SILT. Silt v2, a fork of Bittensor's Subtensor with open seats and a 150-seat finality committee, takes over at block 400,001. The only way to get SILT now is to mine it.

## Use an AI agent

FYI: you can have an AI coding agent, such as [Claude Code](https://claude.com/claude-code), work through these guides with you. It can run the commands, read the output and fix problems as they come up. Point it at [siltnetwork.org/llms.txt](https://siltnetwork.org/llms.txt) first.

**Never paste a seed phrase, password or key file into an agent**, or into any chat. When a step asks for a password, type it yourself at the prompt in your own terminal. An agent never needs your secrets to help, and anything you paste can be stored or logged.

## Understand Silt

- [How Silt works, and why](network.md)
- [SILT supply and rewards](tokenomics.md)
- [Silt v2 consensus: seats and the finality committee](silt-consensus.md)
- [The plan: from mining to Silt v2](roadmap.md)

## Take part

- [Mine SILT on mainnet, step by step](join.md)
- [Bond a founding seat (from block 300,000)](join.md#bond-a-founding-seat-from-block-300000)
- [Run a node](launch.md)
- [Founding seat grants: 11 SILT to run a founding seat](founding-seat-grants.md)

## Use Silt

- [Install, recover and use the browser wallet](browser-wallet.md)
- [siltcli: accounts, balances and transfers](siltcli.md)
- [The Alpha Market, trading pairs and fees](alpha-markets.md)

## Build

- [Subnet ownership, mining, validation and dividends (practice network)](subnet-guide.md)
- [Pilot an existing Bittensor subnet on Silt](bittensor-pilot.md)
- [Developer guide to RPC, pallets, signing and Bittensor SDK migration](developers.md)
- [Exchange integration guide for Silt v2: nodes, addresses, deposits, finality, withdrawals](exchange-integration.md)

## Trust and governance

- [Governance: who controls Silt's future?](../GOVERNANCE.md)
- [Security model: protections and trust assumptions](security.md)
- [Audit findings and release work](review.md)

## Build the site

To regenerate the static site, run `uv run --script docs/build_site.py` from the checkout. With Python and `markdown-it-py` 3.0.0 installed, `python3 docs/build_site.py` also works. Distribute the contents of `docs/site/` together. The site needs no wallet connection and no RPC endpoint. To fetch the pinned wallet sources the handbook links to, run `git submodule update --init --recursive`.

The online Mac install guide and handbook version search read the public GitHub releases for `project-silt/silt`. Publish a Mac CLI with the tag `siltcli-VERSION-macos-arm64`, one matching Apple Silicon wheel, and the usual `release.json`, `release.sig` and `release-public.pem` assets. The guide picks the highest complete version, including release candidates.
