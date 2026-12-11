# Silt

Silt is a universal incentive layer for any kind of work. Anyone can create a **subnet** that pays people for a task in its own token, called **alpha**. A shared blockchain secures accounts, checks payouts and settles trades. **SILT**, the native token, pays the people who secure that chain, and every alpha trades against it on an order book. Silt is inspired by and built on Bittensor's Subtensor, and its order book is modelled on Stellar's. [Read the litepaper](OVERVIEW.md)

> **Upgrade notice: v47 is required before block 300,000** (around December 15, 2026). Every node and miner must install it. v47 replaces v46: a node still on v46 or older at block 300,000 stops following the chain. Don't install v46. [Download the signed v47 release](https://github.com/project-silt/silt/releases/tag/silt-mainnet-v47-linux) · [How to install it](docs/join.md#upgrade-an-existing-node)

## Use an AI agent

You can have an AI coding agent, such as [Claude Code](https://claude.com/claude-code), walk you through mining or running a node. It can run the commands and fix problems as they come up. Point it at [siltnetwork.org/llms.txt](https://siltnetwork.org/llms.txt) first. That file has Silt's key facts and pages in plain text. **Never paste a seed phrase, password or key file into an agent.** Type secrets yourself at the prompt in your own terminal.

## Today: a live CPU-mined chain

Mainnet opened on December 4, 2026 with zero SILT. There was no presale and there is no founder allocation. **Anyone can mine** with an ordinary CPU on Linux (x86-64 or ARM64), or with Docker on a Mac or Windows PC. Each block pays 0.25 SILT. **Mining is the only way to get SILT right now.** [Mine SILT, step by step](docs/join.md) · [Live explorer](https://siltapp.io/#explorer)

## The plan

| Block | Around | What happens |
| --- | --- | --- |
| 300,000 | December 15, 2026 | The chain installs v47. Nodes on v46 or older stop following it. |
| 400,000 | December 19, 2026 | The last mined block. About 100,000 SILT mined in total. |
| 400,001 | right after | **Silt v2** begins. Mining never resumes. |

**Before Silt v2: nothing to do.** Balances and accounts carry over unchanged. Don't bond on the current chain and don't use `siltcli participate`: it isn't needed and won't carry over as anything special. Stake or nominate after Silt v2 launches.

**v47** is the safety release for the current chain, required before block 300,000. Mining still ends at 400,000, when supply reaches 100,000 SILT. If Silt v2 isn't live at block 400,001, the founding validator finalizes blocks as a bridge, with no block reward paid, so supply stays at 100,000 SILT until v2 arrives. v47 also refuses reorganizations deeper than 100 blocks and adds checkpoints at blocks 100,000 and 105,000. [The full plan and the reasons behind it](docs/roadmap.md)

## Silt v2

Silt v2 is a fork of [Subtensor](https://github.com/opentensor/subtensor), the chain behind Bittensor. It keeps all of Silt's mainnet history, and every address and balance carries over.

- **Nominated proof of stake.** Modeled closely on Polkadot's current staking, after its 2026 reforms. Chain validators run nodes and bond at least 1,000 SILT of their own (being finalized), anyone can nominate them with their SILT, and Phragmén elections pick the chain validator set. Nominators aren't slashable and unstake instantly; a chain validator's own stake is slashed for double-signing. Silt v2 starts with one chain validator, run by the founder; more are added after multi-validator testing, target early January. *Why:* anyone can help secure the chain, with or without running a node, and it's a model with years of real-world use. Being built. [Consensus](docs/silt-consensus.md)
- **Rewards for securing the chain.** All new SILT, 0.25 per block (about 7,200 a day), goes to chain validators and nominators, paid per 24-hour era and shared by stake after the chain validator's commission (0–100%). Early issuance is high by design, like early Bitcoin and Bittensor. Fees are paid in SILT only. *Why:* the people who secure the network should earn the new coins.
- **No pools: an order book per alpha.** Alpha is held free or staked (staked by default) and trades against SILT on its own order book, modelled on Stellar's. *Why:* buyers and sellers set the prices, instead of a protocol pool that falls apart when many holders sell. [How Silt works](docs/network.md)
- **Permanent subnets.** No deregistration, no pruning and no cap on the number. Registration is paced at one new subnet per day across the network, and it burns SILT: 1 SILT at first, doubling with each registration. After a registration the price starts at twice the last price paid, is back at the last price paid after 7 days (201,600 blocks), and reaches the 1 SILT floor after at most 14 days (being built). *Why:* real work takes time, and contributors should be able to trust that their subnet will still exist.
- **Post-quantum throughout.** Accounts and consensus use ML-DSA-65. No EVM. *Why:* a future quantum computer shouldn't be able to forge blocks or take over accounts.
- **Halvings by block height.** SILT keeps its 21M cap and its 0.25-per-block, 4-year halving schedule. Each subnet's alpha has the same schedule, counted from its own registration. *Why:* anyone can work out the supply at any block, and burns never delay a halving. [Supply and rewards](docs/tokenomics.md)

The v2 code is in development and not yet public. It will be released, signed and tested, before it runs on mainnet.

## Start here

| I want to… | Where to start |
| --- | --- |
| Mine SILT | [Step-by-step mining guide](docs/join.md) |
| Upgrade or run a node | [Run a node](docs/launch.md) |
| Understand the plan | [From mining to Silt v2](docs/roadmap.md) |
| Understand staking and finality | [Silt v2 consensus](docs/silt-consensus.md) |
| Understand the supply | [SILT supply and rewards](docs/tokenomics.md) |
| Use a wallet | [siltcli](docs/siltcli.md) · [Browser wallet](docs/browser-wallet.md) |
| Try subnets and trading on a practice network | [Subnet guide](docs/subnet-guide.md) · [Alpha Market](docs/alpha-markets.md) · [Bring a Bittensor subnet](docs/bittensor-pilot.md) |

The full handbook is at [siltnetwork.org/docs](https://siltnetwork.org/docs/). For AI agents, [docs/llms.txt](docs/llms.txt) gives the key facts and page index in plain text.

## Source and builds

The mainnet node is in [substrate/sdk-node](substrate/sdk-node), and the chain rules are in [substrate/runtime](substrate/runtime). The Python [CLI and SDK](substrate/clients) use the native Silt wallet format. The [browser extension](https://github.com/project-silt/wallet) is a separate repository, pinned here as a Git submodule.

```sh
git clone --recurse-submodules https://github.com/project-silt/silt.git
cd silt
./siltcli --help
```

The JavaScript in `src/` is an executable economic model. Run its tests with `npm test`. Run the Python client and operator tests with `python3 -B -m unittest discover -s test`. The handbook is built from [docs](docs/README.md). [Report a security issue](SECURITY.md)

## Credits

- **Bittensor and Subtensor** by the Opentensor Foundation, for the idea of subnets that reward different kinds of work, and for the chain software Silt v2 is forked from (Apache-2.0).
- **Stellar**, for the design of the decentralized exchange that Silt's order book is modelled on. Silt uses none of Stellar's code.
- **Parity Technologies**, for Substrate, Aura and the GRANDPA finality voter.

Silt's original code is licensed under [Apache-2.0](LICENSE). Keep the [third-party notices](NOTICE) when redistributing it. The wallet has its own license and notices.
