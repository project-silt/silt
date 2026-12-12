# Run a node

This page is for people who run a Silt node: one that follows the chain, one that serves RPC, or a chain validator. Silt v2 starts around December 19, 2026, and its node release and bootnode list are published on December 15 (being built). Until then, this page says what to expect; the v2 release's notes have the exact commands.

## Use an AI agent

You can have an AI coding agent, such as [Claude Code](https://claude.com/claude-code), walk through running your node with you. It can run the commands, read the output and fix problems as they come up. Point it at [siltnetwork.org/llms.txt](https://siltnetwork.org/llms.txt) first. That file lists Silt's key facts and pages in plain text.

**Never paste a seed phrase, password or key file into an agent**, or into any chat. When a step asks for a password, type it yourself at the prompt in your own terminal. An agent never needs your secrets to help, and anything you paste can be stored or logged.

## Kinds of node

- **Observer.** Follows and checks the chain and serves RPC on your machine.
- **Archive, RPC and indexer node.** Keeps full history for others to query. Run it with `--runtime-cache-size 8`. [Details](silt-consensus.md#archive-rpc-and-indexer-nodes)
- **Chain validator.** Runs the chain and earns SILT for itself and the people who stake behind it. Silt v2 starts with one chain validator, run by the founder, and more join after testing. [How to start one safely](silt-consensus.md#starting-a-new-validator) · [How validators are chosen](silt-consensus.md)

Sync a new node from the bootnodes listed in the v2 release, not over RPC and not from other new nodes. Keep your database and node key on persistent storage, and back up your wallet's recovery phrase: that is the one thing that can't be recovered from the network.

## How upgrades are approved

The chain's rules (its runtime) change only through signed upgrades. Two of three steward keys must approve the exact runtime code, and the upgrade activates at a fixed height announced in advance. In Silt v2 the keys switch off at v2 block 2,592,000. [Governance](../GOVERNANCE.md)

**Why stewards?** An unscheduled or unsigned change to the rules would be a way to take over the chain. Requiring a signed, published, scheduled upgrade gives every operator time to check the code and decide before it runs.

## Older material

The mined v1 chain's node notes are kept in the [archive](archive-v1.md).
