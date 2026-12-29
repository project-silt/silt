# Audit and readiness

This page says what has been checked for Silt and where things stand. Silt is a fork of Bittensor's Subtensor with nominated proof of stake, a native order book and post-quantum accounts. [The plan](roadmap.md)

## Where things stand

- **Consensus.** A 72-hour run on a multi-validator test network passed its consensus checks. Mainnet is planned to move to 4 validators soon. This page changes once that is live. [Silt consensus](silt-consensus.md)
- **Clients.** Silt Wallet 4 and siltcli 2.0 are ready for Silt staking and nomination.
- **Public trading.** The Alpha Market has been tested on the public testnet, with the project's own market-making bot running and with bug-hunt sweeps over the code. Sustained public trading load has not been tested, and trading is not yet open on mainnet.
- **Open source.** Silt is open source. No third-party security audit has been done yet. Anyone can review the code, and bug reports are welcome. [Security reporting](../SECURITY.md) · [Security model](security.md)

## Earlier internal reviews

The three reviews below were carried out by AI reviewers on the founding software. They are not an audit by an independent security firm. Features they mention that Silt doesn't have are marked in each one. They show how the code was reviewed, not what Silt does.

- [Protocol and validator audit](audit-protocol.md)
- [Practice networks, market demo and reference ledger](audit-reference.md)
- [Wallet and CLI audit](audit-clients.md)

[Live network status](https://siltapp.io/#explorer)
