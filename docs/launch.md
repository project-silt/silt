# Run a node

This page is for people who run a Silt node: one that follows the chain, one that serves RPC, or a chain validator. The Silt node release lists the exact commands and the bootnodes to sync from (being built).

## Use an AI agent

You can have an AI coding agent, such as [Claude Code](https://claude.com/claude-code), walk through running your node with you. It can run the commands, read the output and fix problems as they come up. Point it at [siltnetwork.org/llms.txt](https://siltnetwork.org/llms.txt) first. That file lists Silt's key facts and pages in plain text.

**Never paste a seed phrase, password or key file into an agent**, or into any chat. When a step asks for a password, type it yourself at the prompt in your own terminal. An agent never needs your secrets to help, and anything you paste can be stored or logged.

## Kinds of node

- **Observer.** Follows and checks the chain and serves RPC on your machine.
- **Archive, RPC and indexer node.** Keeps full history for others to query. The node already keeps 8 compiled runtimes cached, so you don't need to set `--runtime-cache-size`. [Details](silt-consensus.md#archive-rpc-and-indexer-nodes)
- **Chain validator.** Runs the chain and earns SILT for itself and the people who stake behind it. Silt starts with one chain validator, run by the founder, and more join after testing. [How to start one safely](silt-consensus.md#starting-a-new-validator) · [How validators are chosen](silt-consensus.md)

Sync a new node from the bootnodes listed in the release, not over RPC and not from other new nodes. Keep your database and node key on persistent storage, and back up your wallet's recovery phrase: that is the one thing that can't be recovered from the network.

## How upgrades are approved

The chain's rules (its runtime) change only through signed upgrades. Two of three steward keys must approve the exact runtime code, and the upgrade takes effect at once when two of them approve it. The chain enforces no notice period, and the founder holds all three keys today. We announce upgrades in advance when it is safe to. In Silt the keys switch off at block 2,592,000. [Governance](../GOVERNANCE.md)

**Why stewards?** An unscheduled or unsigned change to the rules would be a way to take over the chain. Requiring two signatures on published code makes each change visible and checkable. After block 2,592,000, no key can change the rules.
