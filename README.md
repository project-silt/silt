# Silt

Silt is a universal incentive layer for any kind of task. A subnet defines the work, chooses how to grade it and pays contributors in its own token, called **alpha**. The shared blockchain secures accounts, verifies payouts and settles trades. **SILT** pays the people who secure the chain and is the quote currency for every alpha trading pair. [Read the litepaper](OVERVIEW.md)

> **Upgrade notice: node operators must install v46 before block 300,000** (around December 15, 2026). At block 300,000 the chain installs the v46 runtime, and older nodes stop following the chain. [Download the signed v46 release](https://github.com/project-silt/silt/releases/tag/silt-mainnet-v46-linux)

**Public mainnet is in its mining phase.** You can sync a node, mine SILT, look up balances and transfer spendable SILT with siltcli. The explorer shows the latest mined block and finalized height. Subnet registration hasn’t launched on mainnet yet. [Join mainnet](docs/join.md) · [Live explorer](https://siltapp.io/#explorer)

**Try subnet payouts and trading on localnet.** The Stocktensor payout walkthrough and the VEC/SCI order books come from two separate test runs. The hosted demos replay those results with test tokens. [Stocktensor replay](https://localnet.siltapp.io/#subnets/recorded/SN1) · [Trading simulation](https://localnet.siltapp.io/#trade)

## Start here

| I want to… | Where to start |
| --- | --- |
| Run a mainnet node or mine SILT | [Verify the signed founding release, sync and start mining](docs/join.md) |
| Pilot a Bittensor subnet on a practice chain | [Port a miner and validator, stake alpha and verify a payout](docs/bittensor-pilot.md) |
| Review the founding launch procedure | [Prepare genesis and bring validators online](docs/launch.md) |
| Understand the supply and the handoff | [SILT issuance, burns and the planned SCP transition](docs/tokenomics.md) |
| Create an account, mine or check rewards | [Use siltcli](docs/siltcli.md) |
| Create a browser wallet or watch a mainnet address | [Set up Silt Wallet](docs/browser-wallet.md) |
| Learn how alpha trading and fees work after subnet registration opens | [Order books, lot sizes and fee quotes](docs/alpha-markets.md) |
| Check what has been verified | [Mainnet observations and local rehearsals](docs/review.md) |

## How the pieces fit together

**The Silt Consensus Protocol is the planned successor to proof-of-work mining.** Its validators would use the Stellar Consensus Protocol (SCP) to agree on blocks. Silt defines how participants earn SILT. Block 400,000 is the final mined block and block 400,001 requires SCP, regardless of validator count. One validator can finalize alone if configured as its own quorum. When quorum is unavailable, the chain waits. Each reward account would permanently bond 10 SILT. Accounts with verified, timely participation divide the full block subsidy equally, initially 0.25 SILT. The signed founding release implements the previous NPoS election and needs an upgrade for these rules. [Consensus and reward design](docs/tokenomics.md) [Why Silt chose SCP and how it works](docs/silt-consensus.md)

**Subnet registration hasn’t launched on mainnet yet.** Registration burns SILT and assigns a subnet ID. Each subnet has a ticker, work and payout rules, and its own alpha supply. A chain validator signs blocks for SILT. A subnet validator grades work for alpha. A person can do either or both.

**One Alpha Market serves the network.** Each alpha trades against SILT through funded bids and asks. A holder can keep free alpha, stake it with a subnet validator, unstake it or pay for a service. Only a currency conversion needs a willing counterparty. [Network overview](docs/network.md) · [Subnet participation](docs/subnet-guide.md)

## Source and builds

The production node is in [substrate/sdk-node](substrate/sdk-node). The [runtime](substrate/runtime), [finality protocol](substrate/consensus) and [elections](substrate/election) implement the chain rules. The Python [CLI and SDK](substrate/clients) use the native Silt wallet codec. The [browser extension](https://github.com/project-silt/wallet) is a separate repository pinned here as a Git submodule. To obtain the matching sources:

```sh
git clone --recurse-submodules https://github.com/project-silt/silt.git
cd silt
./siltcli --help
```

Use the [mainnet joining guide](docs/join.md) for the signed node release, raw chain specification and bootnodes. The JavaScript code in `src/` is an executable economic model. Run its tests with `npm test`. Run the Python client and operator tests with `python3 -B -m unittest discover -s test`. The [handbook](https://siltnetwork.org/docs/) is built from [docs](docs/README.md). [Report a security issue](SECURITY.md)

Silt's original code is licensed under [Apache-2.0](LICENSE). Retain the [third-party notices](NOTICE) when redistributing it. The wallet carries its own license and notices.
