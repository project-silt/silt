# The plan

Silt is a chain built on Bittensor's Subtensor and secured by nominated proof of stake: anyone can stake SILT to help run the network. This page says what Silt v2 is, what is built and what comes next, and explains why.

## Silt v2

Silt v2 is a fork of [Subtensor](https://github.com/opentensor/subtensor), the chain that runs Bittensor. It keeps all of Silt's history: every address and balance carries over. It differs from Subtensor in three ways.

- **Consensus.** **Nominated proof of stake**, modeled closely on Polkadot's current staking, after its 2026 reforms. Chain validators run nodes and bond SILT, anyone can nominate them, and elections pick the chain validator set. All new SILT goes to the chain validators and nominators who secure the network. Silt v2 starts with one chain validator, run by the founder; more are added after multi-validator testing, target early January. [How Silt v2 consensus works](silt-consensus.md)
- **Markets.** Subtensor's liquidity pools are removed. Each subnet token (alpha) trades against SILT on its own order book, modelled on Stellar's. [How Silt works](network.md)
- **Subnets.** Subnet registration is open, at most one new subnet per day across the network. Subnets are permanent: once registered, a subnet is never removed.

The v2 code is in development and is not public yet. It will be published, with a signed release and its own tests, before it runs on mainnet.

| Part of Silt v2 | Status (December 9, 2026) |
| --- | --- |
| Remove Subtensor features Silt doesn't use (root network, EVM, leasing, crowdloans, pool orders) | Done, tested locally |
| Remove pools, add the order book, Silt's halvings and 3-second blocks | Done, tested locally |
| Permanent subnets with a SILT burn to register | Done, tested locally |
| Nominated proof of stake (chain validators, nominators, Phragmén elections, per-era rewards, instant unstaking for nominators, unbonding delay and slashing for chain validators) with post-quantum keys | Decided, being built |
| More chain validators, after multi-validator testing | Target early January |
| Updated wallets, CLI and docs | Being built |

## Why proof of stake

Staking lets anyone help secure the chain, with or without running a node, and gives faster, final confirmations. It is a model with years of real-world use. [Why Silt chose it](silt-consensus.md)

## What this means for you

| You are… | What to do |
| --- | --- |
| New to Silt | Install the wallet, get SILT and stake. [Stake on day one](stake-day-1.md) |
| Planning to stake or run a chain validator | [Silt v2 consensus](silt-consensus.md) · [Run a node](launch.md) |
| Planning a subnet | Registration costs at least 1 SILT, which is burned, and the network accepts one new subnet per day. Practice on a local network first. [Subnet guide](subnet-guide.md) |
| Running a Bittensor subnet | Read how subnets, alpha and staking map over. [Bring a Bittensor subnet](bittensor-pilot.md) |
