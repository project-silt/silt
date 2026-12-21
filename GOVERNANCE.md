# Governance: who controls Silt's future?

**The short answer.** For about the first 90 days of Silt, the steward keys can upgrade the chain. Today the founder holds all of them. At block 2,592,000 (the chain's own count; Siltapp shows it as #2,992,000) that power switches off by itself, for good. After that, nobody can push a change onto the chain. Every fix or new feature is a new release of the node software, and each operator decides whether to install it. That is how Bitcoin works. There is no foundation, no treasury and no token vote. Separately, Silt starts with one validator, run by the founder, and more validators join through staking elections over time. **In short: governance is decentralized after about 90 days, and chain security spreads as more validators are elected.**

**The founder's guaranteed seat.** The founder's chain validator keeps one seat at launch, without needing to win an election. It makes blocks and votes on finality like any other validator, with the same weight: one seat, one vote, whatever its stake. While it is the only validator, it makes every block and its vote alone finalizes them. The guarantee is planned to end at day 90, or later once at least 4 validators are eligible, through an upgrade before day 90. It does not end automatically yet. The founder can give it up at any time and can't take it back.

## Key facts

| Question | Answer |
| --- | --- |
| Who can change the rules on the chain today? | The steward keys (2-of-3). The founder holds all three. |
| Until when? | Silt block 2,592,000, about 90 days after Silt starts. The chain removes the key by itself. |
| Who can change the rules after that? | Nobody, on the chain. A change needs a new node release that operators choose to install. |
| Who runs the chain validators at launch? | One chain validator, run by the founder. More are added after multi-validator testing, target early January 2027, then through NPoS elections. [Silt consensus](docs/silt-consensus.md#launch-one-chain-validator-first) |
| Can the steward keys do anything after 90 days? | No. Until then they can also cancel a slash made by mistake. |
| Is there a foundation or treasury? | No. New SILT pays only the chain validators and nominators who secure the chain. |
| Is there a token vote? | No. Staked SILT elects chain validators, but gives no say over the rules. |
| Who signs releases today? | The founder, with the Silt release key. |
| Must I install a release? | No. Nobody can force an install. |
| Planned | Independent reviewers co-sign releases. |
| Status | Sudo removal at block 2,592,000 is built into the runtime. Nominated proof of stake is built and tested locally; testing with more than one chain validator comes next. |

## In detail

### Now, and the first 90 days

The chain's rules live in its runtime, a program stored on the chain itself. A **sudo** key can replace the runtime, which changes the rules for every node at once. On Silt, sudo is a multisig of three **steward keys**, and any two must sign. Today the founder holds all three, so 2-of-3 protects against one key being lost or stolen, not against the founder.

Silt starts with the same arrangement. It stays for about 90 days, so that a bug found after launch can be fixed within hours. Every use of sudo is public on the chain.

### At block 2,592,000: sudo switches off

At block 2,592,000 (90 days of 3-second blocks), the runtime clears the sudo key by itself. Nobody has to act, and it isn't a promise anyone has to keep. After that, there is no account and no group of accounts that can upgrade the runtime, change a setting or move anyone's funds. Until then, the stewards can also cancel a slash made by mistake; after that, nobody can. Silt has no council, no senate and no token vote that could take sudo's place. This covers the staking reward pot too: no key controls it, and until then the stewards could change how it pays out only by replacing the runtime (see [Trust assumptions](docs/security.md#trust-assumptions)).

**Why?** Any key that can change the rules is a target. It can be stolen, pressured or misused, and holders of the token would have to trust whoever holds it forever. A fixed end date limits that trust to the first 90 days, and puts the date in the code, not in a promise.

**Why not a token vote instead?** In a token vote, the largest holders decide. Silt keeps rule changes out of any on-chain vote: after day 90, a change needs a release that operators choose to install.

### At launch: one chain validator

Silt starts with one chain validator, run by the founder. More chain validators are added after multi-validator testing, with a target of early January 2027. After that, the set grows through nominated-proof-of-stake elections as people stake. Until others join, the founder's chain validator alone produces and finalizes blocks. Every node still checks every block, so it can't forge signatures, move anyone's funds or create extra SILT. [Silt consensus](docs/silt-consensus.md#launch-one-chain-validator-first)

### After block 2,592,000: releases, not upgrades

After sudo is gone, a change to Silt works like a change to Bitcoin:

1. Someone writes the change in public, in the [source repository](https://github.com/project-silt/silt).
2. It ships as a new, signed node release. If it changes the rules, the release names the block height where the new rules start.
3. Each operator reads the release notes and decides whether to install it.
4. The new rules take effect only if enough chain validators run them. A block is final only with votes from more than two-thirds of the finality committee (up to 100 elected chain validators), so a change that most chain validators reject can't finalize blocks.

If chain validators disagree, the chain can split, as Bitcoin can. Each operator chooses which rules to follow.

**Why?** Nobody can change your node's rules without your consent. The software you run is the software you chose to install.

### No foundation

There is no Silt foundation, company or treasury. New SILT pays only the chain validators and nominators who secure the chain. None of it goes to a fund, a team or the subnets. Nobody is paid to steer the project, and nobody holds funds that could be used to push a change through.

## How releases work

**Signed releases.** Each release has a manifest (`release.json`) that lists every file and its SHA-256 hash. The founder signs the manifest with the Silt release key, a post-quantum ML-DSA-65 key, and the signature ships as `release.sig`. Before installing, check the signature and the manifest hash. The release key fingerprint is `f0dc3f1501c613848a95a58f9f47e10e823f700362b638d9bd172ce37bac690f`. [How to verify a release](docs/join.md)

**Reproducible builds.** Silt's binaries are built with a fixed container and pinned dependencies. Once the source is published, anyone can rebuild them and compare the node and runtime hashes. No independent rebuild has been published yet. If you rebuild a release and compare the hashes, please publish the result.

**Release notes.** Every release has notes on its [GitHub release page](https://github.com/project-silt/silt/releases). They say what changed, why, whether it changes the chain's rules, the activation height if it does, and the deadline for upgrading.

**Announcements for operators.** New releases are announced on the [GitHub releases page](https://github.com/project-silt/silt/releases), on [siltnetwork.org](https://siltnetwork.org/) and in [llms.txt](https://siltnetwork.org/llms.txt). To be notified, choose **Watch → Custom → Releases** on the [repository](https://github.com/project-silt/silt).

**A critical fix after day 90.** Report a vulnerability privately, following the [security policy](SECURITY.md). The fix is prepared in private, and then:

1. It ships as a signed release, with notes that explain the problem once it is safe to.
2. If it changes the rules, it switches on at a stated height, leaving operators time to upgrade.
3. Operators install it. The fix works only once enough chain validators run it.

Nobody can push the fix onto the chain, so a critical fix is only as fast as the operators who install it. That is the cost of having no one in charge.

**Who signs today.** Today the founder signs every release with the one release key. Nobody is forced to install a release. A release is a signed offer, not an order.

**Planned: independent co-signers.** Over time, independent reviewers will check each release (the source change, the build hashes and the notes) and add their own signatures. Operators will then be able to require more than one signature before installing. Until then, one key signs.

## Related

- [Security model and trust assumptions](docs/security.md#trust-assumptions)
- [Silt consensus](docs/silt-consensus.md)
- [Run a node: how upgrades are approved](docs/launch.md#how-upgrades-are-approved)
- [Security policy](SECURITY.md)
