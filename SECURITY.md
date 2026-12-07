# Report a Silt security issue

Use the repository's private reporting form for flaws involving consensus, signing keys, the wallet or balances. Include the repository and commit, the affected component, and whether the chain was mining, handing off or staking. Public block hashes and redacted client output can help maintainers compare observations. Keep passwords, recovery phrases, private keys and unredacted logs out of the report.

- [Report a chain or CLI issue privately](https://github.com/project-silt/silt/security/advisories/new)
- [Report a wallet issue privately](https://github.com/project-silt/wallet/security/advisories/new)
- [Report a website issue privately](https://github.com/project-silt/project-silt.github.io/security/advisories/new)

If two nodes report conflicting finalized blocks, preserve their genesis hash, election anchor, finalized hashes and heights. Stop the affected signer while investigating. Keep its database and signing journal together. Running two copies of a validator key can authorize competing decisions. [Operator guide](docs/launch.md) · [Release review](docs/review.md)
