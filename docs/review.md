# Audit and readiness

This page says what has been checked for Silt v2 and what is still open. Silt v2 is a fork of Bittensor's Subtensor with nominated proof of stake, a native order book and post-quantum accounts. [The plan](roadmap.md)

## What is open

Anything not listed as done is **being built** or being checked:

- **Consensus testing.** Nominated proof of stake needs elections, per-era rewards, unstaking, slashing, partitions and a long multi-node run tested together. A multi-validator testnet run comes before more chain validators join (target early January). [Silt v2 consensus](silt-consensus.md)
- **Clients.** Silt Wallet and siltcli v2 are being updated for Silt v2 staking, nomination and the `silt_` address form.
- **Subnet registration** (a one-per-day limit and a burned, decaying price). [Subnet participants](subnet-guide.md)
- **Public trading load.** Sustained public trading on the Alpha Market has not been tested.
- **Independent security review.** Not yet done. [Security model](security.md) · [Security reporting](../SECURITY.md)

## Earlier internal reviews

The three internal reviews below were done on the founding (pre-v2) software. Features they mention that Silt v2 doesn't have are marked in each one. They show how the code was reviewed, not what Silt v2 does.

- [Protocol and validator audit](audit-protocol.md)
- [Practice networks, market demo and reference ledger](audit-reference.md)
- [Wallet and CLI audit](audit-clients.md)

[Live network status](https://siltapp.io/#explorer)
