# The plan

Silt is a chain built on Bittensor's Subtensor and secured by nominated proof of stake: anyone can stake SILT to help run the network. This page says what Silt is, what is built and what comes next, and explains why.

## What Silt is

Silt is a fork of [Subtensor](https://github.com/opentensor/subtensor), the chain that runs Bittensor. It starts with every balance of at least 500 grains, at the same address. It differs from Subtensor in four main ways.

- **Consensus.** **Nominated proof of stake**, modeled closely on Polkadot's current staking, after its 2026 reforms. Chain validators run nodes and bond SILT, anyone can nominate them, and elections pick the chain validator set. All new SILT goes to the chain validators and nominators who secure the network. Silt starts with one chain validator, run by the founder; more are added after multi-validator testing, target early January 2027. [How Silt consensus works](silt-consensus.md)
- **Accounts.** Accounts, blocks and finality votes use post-quantum signatures. The EVM and the root network are removed.
- **Markets.** Subtensor's liquidity pools are removed. Each subnet token (alpha) trades against SILT on its own order book, modelled on Stellar's. [How Silt works](network.md)
- **Subnets.** Subnet registration opens at launch, at most one new subnet per day across the network. Subnets are permanent: once registered, a subnet is never removed.

The Silt chain code is not public yet. It will be published, with a signed release and its own tests, before it runs on mainnet.

| Part of Silt | Status (December 9, 2026) |
| --- | --- |
| Remove Subtensor features Silt doesn't use (root network, EVM, leasing, crowdloans, pool orders) | Live (December 19) |
| Remove pools, add the order book, Silt's halvings and 3-second blocks | Live (December 19) |
| Permanent subnets with a SILT burn to register | Live (December 19) |
| Nominated proof of stake (chain validators, nominators, Phragmén elections, per-era rewards, instant unstaking for nominators, unbonding delay and slashing for chain validators) with post-quantum keys | Live (December 19) |
| More chain validators, after multi-validator testing | Target early January 2027 |
| siltcli 2.0.4 and these docs | Live |
| Silt Wallet update for Silt in the Chrome Web Store | Live |

## Why proof of stake

Staking lets anyone help secure the chain, with or without running a node, and gives faster, final confirmations. It is a model with years of real-world use. [Why Silt chose it](silt-consensus.md)

## What this means for you

| You are… | What to do |
| --- | --- |
| New to Silt | Install the wallet and get SILT. |
| Planning to stake or run a chain validator | [Silt consensus](silt-consensus.md) · [Run a node](launch.md) |
| Planning a subnet | Registration costs at least 1 SILT, which is burned, and the network accepts one new subnet per day. Practice on a local network first. [Subnet guide](subnet-guide.md) |
| Running a Bittensor subnet | Read how subnets, alpha and staking map over. [Bring a Bittensor subnet](bittensor-pilot.md) |
