# What is Silt?

Silt is a blockchain where people can set up a network for a particular kind of work and reward contributors with its own token. Each network is called a **subnet**. An AI subnet might pay workers to test a model. A research subnet might split its rewards between someone who submits a result and the reviewers who check it. Each subnet publishes its rules so people can decide whether to participate.

## Why Silt was built

Bittensor showed how communities doing different kinds of work could share one blockchain. Silt takes that idea in a different economic direction. A research project may produce useful findings long before it has customers. On Silt, it can keep its subnet, accept work, and pay contributors in its own token even when nobody is buying it.

Silt uses a built-in order book inspired by Stellar’s decentralized exchange. There are no liquidity pools. Buyers put up their own SILT and name a price. Sellers can take a bid or post the price they want. If nobody bids, a worker can still earn and hold the subnet token. Selling it for SILT takes a willing buyer.

## Who earns which token?

**SILT secures the shared chain.** Early participants earn it by mining. The chain then switches to nominated proof of stake, where holders can back validators with their SILT and share the rewards for securing the network.

**Subnet tokens pay for work and services.** Workers earn the token of the subnet they contribute to. If that subnet uses reviewers, it can pay them in the same token. In one local test, a worker with zero SILT bought a service with a subnet token. The chain sold a fraction of the worker’s tokens into an existing buy order to cover the transaction fee.

Silt is currently a testnet release candidate. Two five-node rehearsals on one machine tested the switch from mining to staking and followed workers from earning their first subnet tokens through spending them. [Local test results](https://github.com/spacetime-tao/silt/blob/a281b2af546c7c5f2a2a22bfaa6ca785f1404747/dist/sdk-testnet-rc1-review/README.md) · [Project roadmap](ROADMAP.md)
