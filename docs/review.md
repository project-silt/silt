# Audit and readiness

This page says what has been checked for Silt and what is still open. Silt is a fork of Bittensor's Subtensor with nominated proof of stake, a native order book and post-quantum accounts. [The plan](roadmap.md)

## What is open

Anything not listed as done is **being built** or being checked:

- **Consensus testing.** Nominated proof of stake needs elections, per-era rewards, unstaking, slashing, partitions and a long multi-node run tested together. A multi-validator testnet run comes before more chain validators join (target early January). [Silt consensus](silt-consensus.md)
- **Clients.** Silt Wallet and siltcli are being updated for Silt staking, nomination and the `silt_` address form.
- **Public trading load.** Sustained public trading on the Alpha Market has not been tested.
- **Independent security review.** Not yet done. [Security model](security.md) · [Security reporting](../SECURITY.md)

## Earlier internal reviews

The three reviews below were carried out by AI reviewers on the founding software. They are not an audit by an independent security firm. Features they mention that Silt doesn't have are marked in each one. They show how the code was reviewed, not what Silt does.

- [Protocol and validator audit](audit-protocol.md)
- [Practice networks, market demo and reference ledger](audit-reference.md)
- [Wallet and CLI audit](audit-clients.md)

[Live network status](https://siltapp.io/#explorer)
