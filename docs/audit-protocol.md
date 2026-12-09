# Protocol and validator audit

> **Historical audit of the founding software.** This audit covers the founding (pre-v2) software. Features it mentions, such as NPoS elections, nominations, alpha-funded fees, fee sponsors, lot sizes, path payments, automatic buy plans and service invoices, are not part of Silt v2. In Silt v2, fees are SILT only. [How Silt v2 works](network.md)

December 2, 2026 · Native SDK v20 working tree

The validator host needed corrections in two places. A branch lookup could mix answers across a change in the best PoW chain, and two checkpoint journal writers reused an older staging file on restart. The previously packaged invitation images predate these corrections. The unit checks below used temporary databases, temporary files and in-memory chain state.

## What changed

### Looking up the election block on a fork

When a node needs an earlier block on a particular branch, it can consult the database index for the current best chain. The fast lookup first checked whether the requested tip belonged to that chain and then looked up the earlier block. An ordinary chain reorganization between those reads could return a block from a different branch. This helper is used when checking the election anchor and choosing the signing electorate. The review found the race in the source. It found no evidence that the old testnet finalized a conflicting block.

The host now reads both index entries under the SDK's shared block-import lock. It releases the lock before reading the next immutable parent header on a side branch. The regression creates two branches in a temporary ParityDB and verifies both ancestry answers while the database switches its preferred head 32 times. [Lookup](../substrate/sdk-node/src/consensus.rs) · [Database regression](../substrate/sdk-node/src/commit.rs)

### Restarting a validator after an interrupted write

Before signing a checkpoint vote or a request to change voting rounds, a validator records its decision on disk. On restart, a temporary file from an interrupted write can still exist. Two writers reused that file by truncating it. That gave an existing file at the staging name a chance to be overwritten before the replacement record was durable.

The writers now hold the existing signing lock, remove the stale staging entry, exclusively create a fresh file, sync its contents, rename it into place and sync the directory before returning the signature. Newly published records on Unix are private to the operator account. Journal names, record encoding, chain rules and balances are compatible with existing data. The regression leaves an unfinished write at both staging names, opens the old files for reading, resumes through the public signing methods, and verifies that the old bytes survive and the new signing state is readable after reopening. [Checkpoint journal](../substrate/consensus/src/checkpoint/journal.rs) · [Restart regression](../substrate/consensus/src/checkpoint/tests.rs)

## What was checked

| Area | Evidence |
| --- | --- |
| PoW to NPoS | The runtime selects the first funded election, derives the terminal mining height, checks the block stage and pays the corresponding allowance. Split terminal histories in the runtime suite each account for a single subsidy at a height. The checkpoint suite checks competing proposals, strict quorum requirements, restart and recovery across election branches. [Stage execution](../substrate/runtime/src/sdk.rs) · [Checkpoint tests](../substrate/consensus/src/checkpoint/tests.rs) |
| Chain staking and issuance | The child block checks signatures for the rewarded parent against the applicable committee and backing. Rotation tests exercise old signing keys at the boundary. Tests also cover idle nominations, unbonding, temporary election fallback, a restored ledger and conservation of free, bonded and escrowed SILT. [Signer accounting](../substrate/runtime/src/sdk/participation.rs) · [Staking tests](../substrate/runtime/src/staking/tests.rs) · [SDK accounting tests](../substrate/runtime/src/sdk/tests.rs) |
| Subnet work and alpha | Task and round admission each check for an accepted settlement at the same height and for other open work. Epoch close records its own boundary across policy changes. Yuma and Null tests cover burn weights, grading, changing UIDs, concurrent mechanisms, and validator and backer dividends. A mixed-load case pays large subnet rounds alongside dense chain staking. [Task settlement](../substrate/runtime/src/subnets.rs) · [Round settlement](../substrate/runtime/src/subnets/rounds.rs) · [Epoch tests](../substrate/runtime/src/epochs/tests.rs) · [Mixed-load regression](../substrate/runtime/src/sdk/tests/overdue_exit.rs) |
| Unstaking alpha | A holder can redeem principal during an overdue round. Deferred accounting preserves the dividend earned through the applicable cutoff even after principal has been paid. Tests cover partial withdrawals, multiple holders, repeat requests and a paid transaction with a funded bid. [Cutoff tests](../substrate/runtime/src/epochs/tests/cutoff_withdrawals.rs) |
| Funded orders and fees | The matcher uses integer lots, maker price and price-time order. Tests cover partial fills, lot rounding, a signed limit, sale proceeds, change and atomic route rollback. Selling alpha to pay a SILT fee requires an eligible funded bid. Scheduled purchases use credited staking rewards and refund unspent SILT. [Exchange tests](../substrate/runtime/src/market/tests.rs) · [Reward purchase tests](../substrate/runtime/src/reward_buy/tests.rs) |

## Repeat the checks

Run from the repository root with the project's Rust and native build dependencies available. The commands use the individual crate lockfiles. They do not launch a node.

```sh
cargo test --locked --manifest-path substrate/runtime/Cargo.toml --features sdk --lib
cargo test --locked --manifest-path substrate/consensus/Cargo.toml
cargo test --locked --manifest-path substrate/election/Cargo.toml
cargo test --locked --manifest-path substrate/sdk-node/Cargo.toml --lib
```

The SDK runtime passed 137 tests. The consensus library passed 23, including the new restart regression. Election passed five unit tests and two integration tests. The SDK node passed 12 tests, including the new branch lookup regression. The earlier release's Docker partition, post-handoff outage and observer-sync results are separate evidence for the previously packaged host. [Recorded invitation rehearsals](../packages/silt-testnet/V20-OPERATOR-CANDIDATE.md)

## Dependency refresh

All 28 files in the previous invitation kit matched its recorded SHA-256 manifest. That checks local artifact consistency. The manifest and archive still need an authenticated distribution channel when others join. [Invitation checksums](../dist/sdk-v20-invite-rc/SHA256SUMS)

| Check on December 2 | Result |
| --- | --- |
| Rust | The official RustSec database still pointed to `8b46c1ad6c00f8bf237b4b12a64652364eb3b2e8`. A fresh scan of the four working-tree Cargo locks and target-specific dependencies reproduced the entire previous inventory byte for byte. The Linux ARM64 node matches four vulnerability advisories, the wallet two, the runtime Wasm two and browser signing Wasm one. The component-by-component dispositions apply to those architectures, algorithms and build features. The scan excludes yanked crates. [Four-target evidence](../dist/sdk-v20-invite-rc/rustsec.json) · [Reachability review](../packages/silt-testnet/V20-RUST-REACHABILITY.md) · [RustSec database revision](https://github.com/RustSec/advisory-db/tree/8b46c1ad6c00f8bf237b4b12a64652364eb3b2e8) |
| Debian | The official feed dated 08:05 UTC on December 2 had SHA-256 `d7e1b6efc7b136f2a4ce30a1ff8eb1c9ea61120ed7f2e2bc9a9189ae3154b58e`. The six peer source packages still had 36 open entries. Both the existing TLS operator toolbox and the rebuilt test operator had the same 63 source-package versions, 140 open entries and two undetermined entries. No entries had a newer fixed package available in Debian trixie. The previous operator count was 138 open. All comparisons used Debian's package version ordering. [Debian tracker](https://security-tracker.debian.org/tracker/) · [Scanner](../packages/silt-testnet/check_debian.py) |
| Browser wallet | Fresh npm registry audits covered 988 production and 1,824 workspace dependencies. Each reported one high and one low advisory. In the shipped loopback extension, the build inventory shows only the browser JavaScript implementation of `bigint-buffer`. It has no native addon or emitted `elliptic` module. The release checker verified 107 artifact hashes and the five entrypoints against the saved Rollup inventory. This covers the packaged extension and its dependency graph. [Bundle checker](../tools/silt-wallet/scripts/check-silt-dependencies.mjs) · [Wallet dependency review](../tools/silt-wallet/SILT-DEPENDENCIES.json) |

The two new operator entries concern Expat XML parsing, one for excessive CPU consumption and one for a parser crash. The toolbox has `libexpat1 2.9.0-1~deb13u1`. The peer library inventory excludes Expat, and the Silt CLI and localnet Python sources reviewed have no XML parser calls. Operator inventory tracking still includes the library because another Python program in that image can load it. Recheck for a Debian fix on the next build. [CVE-2026-141595](https://security-tracker.debian.org/tracker/CVE-2026-141595) · [CVE-2026-141596](https://security-tracker.debian.org/tracker/CVE-2026-141596)

## What this means for a launch

The invitation profile requires a verified first-election height and hash as well as genesis. A late observer needs both. A clean shutdown with persistent data lets a lone miner resume building its own PoW history. Head height and issuance stand still while all miners are offline. An additional observer can retain a copy. Continued block production requires an active miner during PoW, then a quorum of elected signing stake and the configured minimum signer count during NPoS. One operator controlling several machines still controls all their keys. [Election anchor and operator procedure](../packages/silt-testnet/SDK-OPERATORS.md)

Before distributing an updated host, freeze its inputs, rebuild it, publish its new hashes and repeat the packaged handoff, restart and late-join rehearsals across independent machines. Keep the validator journal with its matching database during recovery and keep a single active writer for each signing key. Rewards count signatures that make it into the parent proof. A validator can be online and still miss a payment if its vote never arrives in time. [Signing evidence](../substrate/runtime/src/sdk/participation.rs) · [Operator recovery procedure](../packages/silt-testnet/SDK-OPERATORS.md)

Mainnet also needs a way to authorize and execute a runtime upgrade on a live network and recover from an interrupted upgrade. The SDK accepts the Silt stage and signed transaction paths. Historical migration fixtures replace runtime code in a copied state. They establish economic compatibility for those fixtures. A live upgrade rehearsal must exercise the actual authorization and installation paths with existing stake, outstanding orders and a joining node. Long-running operation across independent hosts and independent review of consensus and key custody also remain open. [SDK entry points](../substrate/runtime/src/sdk.rs) · [State migration comparison](../substrate/localnet/verified-sdk-v19-v20-upgrade.json) · [Launch findings](../substrate/localnet/READINESS-V18.md)
