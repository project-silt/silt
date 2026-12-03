# Reporting a Silt security issue

Silt currently has local practice networks and invitation-testnet builds. To identify the affected software, include the Git revision or image digest, wallet or CLI version, and whether the issue occurred during PoW, handoff or NPoS. The [audit and release record](docs/review.md) distinguishes packaged results from working-tree fixes.

## Contacting maintainers

Use the repository's private vulnerability reporting form if **Security → Report a vulnerability** is available. If the form is unavailable, ask a maintainer for a private reporting channel using a message that omits technical details. An ongoing invitation pilot can use the private operator contact provided with its invitation. A monitored private contact is still needed for the first public release.

A useful initial report gives the affected component, what you expected, what you observed, and whether block finality, custody, signing or availability is affected. A public block number and hash or a small redacted test case can help maintainers locate the behavior. Keep wallet backups, recovery phrases, private keys, control tokens, private endpoints and unredacted operator logs out of reports.

## If your node sees conflicting finality

Record the genesis, election anchor, finalized height and hash from each observer. Preserve the validator's existing database and signing journal together. Stop the affected signer while the disagreement is investigated. Starting a second copy of the same key against another history can introduce a second signing decision. Operators can compare observations privately before changing their trusted anchor. [Operator and recovery guide](packages/silt-testnet/SDK-OPERATORS.md)
