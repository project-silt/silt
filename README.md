# Silt

Silt is a universal incentive layer for any kind of task. A subnet defines the work, chooses how to grade it and pays contributors in its own token, called **alpha**. The shared blockchain secures accounts, verifies payouts and settles trades. **SILT** pays the people who secure the chain and is the quote currency for every alpha trading pair. [Read the litepaper](OVERVIEW.md)

## Start here

| I want to… | Where to start |
| --- | --- |
| Join mainnet and mine SILT | [Verify the signed founding release, sync and start mining](docs/join.md) |
| Bring a Bittensor subnet to Silt | [Port a miner and validator, stake alpha and verify a payout](docs/bittensor-pilot.md) |
| Launch the network or run a node | [Prepare genesis, mine, and bring validators online](docs/launch.md) |
| Understand the supply and the handoff | [SILT issuance, burns and election requirements](docs/tokenomics.md) |
| Create an account, mine or nominate a chain validator | [Use siltcli](docs/siltcli.md) |
| Hold tokens, stake or trade in a browser | [Set up Silt Wallet](docs/browser-wallet.md) |
| Buy alpha or pay a chain fee with it | [Order books, lot sizes and fee quotes](docs/alpha-markets.md) |
| Check what has been tested before launch | [Audit and release conditions](docs/review.md) |

## How the pieces fit together

**The chain starts with mining.** Anyone can mine to a Silt receiving address. Mining distributes the first SILT. Holders can bond coins to stand for election or nominate someone else. The handoff requires a funded four-validator election, a mining and finality overlap, and a certified checkpoint. Block 400,000 is the earliest end of mining. A late fourth validator moves the handoff later. Once nominated proof of stake takes over, each elected seat has one vote. Rewards follow the backing of validators whose signatures qualify for payment.

**Subnets open after the first finalized staking block.** Registration burns SILT and assigns a subnet ID. Each subnet has a ticker, work and payout rules, and its own alpha supply. A chain validator signs blocks for SILT. A subnet validator grades work for alpha. A person can do either or both.

**One Alpha Market serves the network.** Each alpha trades against SILT through funded bids and asks. A holder can keep free alpha, stake it with a subnet validator, unstake it or pay for a service. Only a currency conversion needs a willing counterparty. [Network overview](docs/network.md) · [Subnet participation](docs/subnet-guide.md)

## Source and builds

The production node is in [substrate/sdk-node](substrate/sdk-node). The [runtime](substrate/runtime), [finality protocol](substrate/consensus) and [elections](substrate/election) implement the chain rules. The Python [CLI and SDK](substrate/clients) use the native Silt wallet codec. The [browser extension](https://github.com/project-silt/wallet) is a separate repository pinned here as a Git submodule. To obtain the matching sources:

```sh
git clone --recurse-submodules https://github.com/project-silt/silt.git
cd silt
./siltcli --help
```

Follow the launch guide for node binaries and network parameters. The JavaScript code in `src/` is an executable economic model. Run its tests with `npm test`. Run the Python client and operator tests with `python3 -B -m unittest discover -s test`. The [handbook](https://project-silt.github.io/docs/) is built from [docs](docs/README.md). [Report a security issue](SECURITY.md)

Silt's original code is licensed under [Apache-2.0](LICENSE). Retain the [third-party notices](NOTICE) when redistributing it. The wallet carries its own license and notices.
