# Governance: who controls Silt's future?

**The short answer.** For about the first 90 days of Silt v2, the steward keys can upgrade the chain. Today the founder holds all of them. At v2 block 2,592,000 that power switches off by itself, for good. After that, nobody can push a change onto the chain. Every fix or new feature is a new release of the node software, and each operator decides whether to install it. That is how Bitcoin works. There is no foundation, no treasury and no token vote. Separately, for the first year one founder seat controls finality as a safeguard against a takeover, and that ends by itself too. **In short: governance is decentralized after about 90 days, and chain security after about 1 year.**

## Key facts

| Question | Answer |
| --- | --- |
| Who can change the rules on the chain today? | The steward keys (2-of-3). The founder holds all three. |
| Until when? | Silt v2 block 2,592,000, about 90 days after Silt v2 starts. The chain removes the key by itself. |
| Who can change the rules after that? | Nobody, on the chain. A change needs a new node release that operators choose to install. |
| Who controls finality in the first year? | One founder safeguard seat (450 of 600 votes). It ends by itself at v2 block 10,512,000, about 1 year. [Safeguard seat](docs/silt-consensus.md#the-founder-safeguard-seat-first-year) |
| Can the steward keys do anything after 90 days? | Only switch off or replace the safeguard seat's voting key, until about 1 year. Nothing else. |
| Is there a foundation or treasury? | No. New SILT pays only the seats that secure the chain. |
| Is there a token vote? | No. Holding more SILT gives no say over the rules. |
| Who signs releases today? | The founder, with the Silt release key. |
| Must I install a release? | No. Nobody can force an install. |
| Planned | Independent reviewers co-sign releases. |
| Status | Automatic sudo removal is being built in Silt v2 before the December 14 rehearsal. The safeguard seat is being built. |

## In detail

### Now, and the first 90 days of Silt v2

The chain's rules live in its runtime, a program stored on the chain itself. A **sudo** key can replace the runtime, which changes the rules for every node at once. On Silt, sudo is a multisig of three **steward keys**, and any two must sign. Today the founder holds all three, so 2-of-3 protects against one key being lost or stolen, not against the founder.

Silt v2 starts with the same arrangement. It stays for about 90 days, so that a bug found after launch can be fixed within hours. Every use of sudo is public on the chain.

### At v2 block 2,592,000: sudo switches off

At v2 block 2,592,000 (90 days of 3-second blocks), the runtime clears the sudo key by itself. Nobody has to act, and it isn't a promise anyone has to keep. After that, there is no account and no group of accounts that can upgrade the runtime, change a setting or move anyone's funds. The only steward power left is switching off or replacing the safeguard seat's voting key, until about 1 year. Silt v2 has no council, no senate and no token vote that could take sudo's place.

**Why?** Any key that can change the rules is a target. It can be stolen, pressured or misused, and holders of the token would have to trust whoever holds it forever. A fixed end date limits that trust to the first 90 days, and puts the date in the code, not in a promise.

**Why not a token vote instead?** In a token vote, the largest holders decide. That concentrates power the same way stake-weighted consensus does, which is why Silt gives every seat an equal share. [Why equal seats](docs/silt-consensus.md#seats)

### The first year: a safeguard on finality

Open seats can't tell one person with many accounts from many people, and at the start few honest seats exist. So for the first year one founder seat has enough finality votes to finalize on its own, which makes a takeover impossible. It earns no SILT until then, and it ends by itself at v2 block 10,512,000. In plain terms, finality works like proof of authority for that year, while seats, block production and rewards stay open, and every other seat earns an equal share. [The founder safeguard seat](docs/silt-consensus.md#the-founder-safeguard-seat-first-year)

### After block 2,592,000: releases, not upgrades

After sudo is gone, a change to Silt works like a change to Bitcoin:

1. Someone writes the change in public, in the [source repository](https://github.com/project-silt/silt).
2. It ships as a new, signed node release. If it changes the rules, the release names the block height where the new rules start.
3. Each operator reads the release notes and decides whether to install it.
4. The new rules take effect only if enough seats run them. A block is final only with 101 of 150 committee votes, so a change that most seats reject can't finalize blocks. During the first year, finality also follows the founder safeguard seat, so a change it doesn't run can't finalize blocks until the safeguard ends.

If seats disagree, the chain can split, as Bitcoin can. Each operator chooses which rules to follow. Silt has used this method once already: the v47 release carried new rules that switch on at block 300,000.

**Why?** Nobody can change your node's rules without your consent. The software you run is the software you chose to install.

### No foundation

There is no Silt foundation, company or treasury. New SILT pays only the seats that secure the chain. None of it goes to a fund, a team or the subnets. Nobody is paid to steer the project, and nobody holds funds that could be used to push a change through.

## How releases work

**Signed releases.** Each release has a manifest (`release.json`) that lists every file and its SHA-256 hash. The founder signs the manifest with the Silt release key, a post-quantum ML-DSA-65 key, and the signature ships as `release.sig`. Before installing, check the signature and the manifest hash. The release key fingerprint is `f0dc3f1501c613848a95a58f9f47e10e823f700362b638d9bd172ce37bac690f`. [How to verify a release](docs/join.md)

**Reproducible builds.** Release binaries are built by a [public workflow](https://github.com/project-silt/silt/blob/main/.github/workflows/linux-release-build.yml) from the tagged source commit. The build uses pinned dependencies (`cargo --locked`), a fixed build container and a fixed timestamp, so that anyone can rebuild from the same commit and compare hashes. No independent rebuild has been published yet. If you rebuild a release and compare the hashes, please publish the result.

**Release notes.** Every release has notes on its [GitHub release page](https://github.com/project-silt/silt/releases). They say what changed, why, whether it changes the chain's rules, the activation height if it does, and the deadline for upgrading.

**Announcements for operators.** New releases are announced on the [GitHub releases page](https://github.com/project-silt/silt/releases), on [siltnetwork.org](https://siltnetwork.org/) and in [llms.txt](https://siltnetwork.org/llms.txt). To be notified, choose **Watch → Custom → Releases** on the [repository](https://github.com/project-silt/silt).

**A critical fix after day 90.** Report a vulnerability privately, following the [security policy](SECURITY.md). The fix is prepared in private, and then:

1. It ships as a signed release, with notes that explain the problem once it is safe to.
2. If it changes the rules, it switches on at a stated height, leaving operators time to upgrade.
3. Operators install it. The fix works only once enough seats run it.

Nobody can push the fix onto the chain, so a critical fix is only as fast as the operators who install it. That is the cost of having no one in charge.

**Who signs today.** Today the founder signs every release with the one release key. Nobody is forced to install a release. A release is a signed offer, not an order.

**Planned: independent co-signers.** Over time, independent reviewers will check each release (the source change, the build hashes and the notes) and add their own signatures. Operators will then be able to require more than one signature before installing. Until then, one key signs.

## Related

- [Security model and trust assumptions](docs/security.md#trust-assumptions)
- [Silt v2 consensus](docs/silt-consensus.md)
- [Run a node: how upgrades are approved](docs/launch.md#how-upgrades-are-approved)
- [Security policy](SECURITY.md)
