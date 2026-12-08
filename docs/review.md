# Mainnet verification

Silt mainnet opened on December 4, 2026 with zero SILT and proof-of-work mining. Its signed founding release contains the chain specification and mining node. The first accepted block earned 0.25 SILT and its reward matured at block 101. The public checks below took place during mining. The validator handoff, subnet payouts and trading checks used local networks running the founding software. Silt v2 will need its own tests before release. [The plan](roadmap.md) [Signed founding release](https://github.com/project-silt/silt/releases/tag/silt-mainnet-v1-linux-arm64) · [First mainnet block](https://siltapp.io/#explorer/1)

## Public observer and history

A fresh node on an external Linux runner started with an empty database and synced using the cloud archive observer as its only peer. It checked the known hash at block 3,613 and followed blocks 3,649 through 3,651. The hashes at both ends of that interval matched the founding miner. The runner could reach the public peer port while the raw RPC and history service ports were closed to it. Siltapp reads account and mining history through the public HTTPS gateway. Either published bootnode can serve the signed chain’s history to a new participant. [External node check](https://github.com/project-silt/silt/actions/runs/47443282746) · [Join through either peer](join.md#step-3-sync-the-chain) · [History service status](https://rpc.siltnetwork.org/history/v1/status)

On December 8, 2026, the steps in the mining guide were checked against the published v46 release. On a clean Debian 13 container (OpenSSL 3.5), the four release files and the pinned verification script were downloaded from GitHub, and both signature checks printed `SIGNATURE VERIFIED`. A fresh v46 observer (ARM64, under Docker) started with an empty database, connected to both bootnodes, reported the mainnet genesis hash and synced at a few hundred blocks per second toward the tip at about block 105,500. [Mine SILT](join.md)

## Mining, finality and rewards

In the founding-release rehearsal, the full-height launch profile stayed at block zero before its scheduled opening. A miner received rewards, bonded SILT, accepted a nomination and resumed from its original database after shutdown. At block 27 total issuance was exactly 6.75 SILT. The test used the production election heights and stopped long before the first election. [Solo startup receipt](../packages/mainnet/verified-solo-start.json)

A second network used a shorter mining window. Three bonded candidates continued mining beyond the earliest cutoff. When the fourth qualified, the funded election set the final mining height. The last mining block and its first staking child each paid one subsidy. With one validator offline the other three kept finalizing. In a separate partition rehearsal, two pairs paused, reconnected under 2% packet loss and agreed with an observer while orders continued arriving. [Four-validator handoff](../packages/mainnet/verified-short-handoff.json) · [Trade and finality measurements](../substrate/localnet/cadence_rehearsal/PARTITION-TRADES.md)

Two operator decisions matter here. The founding validators compare and pin the same election height and hash before signing. They also need independent infrastructure. Four keys on one host exercise the code, but a single host failure takes down all four. A three-second slot is a turn to propose a block. The interval between finalized blocks can be longer.

## Bringing a subnet to Silt

In a migration test on a local Silt network, an upstream miner served forecasts and an upstream validator scored them. The Silt adapter authenticated the worker identities and submitted the grades. The miner earned 1.025 STOCK, the validator earned 1.014207002, the staker earned 0.010792998 in dividends, and the owner earned 0.45. The staker then unstaked into a spendable STOCK balance with an empty order book and paid the transaction fee in SILT. The example uses local market inputs. Each new subnet still needs to test its own admission, transport and scoring code. [Migration walkthrough](bittensor-pilot.md) · [Finalized balances and receipts](../substrate/localnet/verified-stocktensor-migration.json)

## Wallet and CLI

On a local network, the browser extension created, backed up and restored a quantum-resistant account. Browser transactions exercised chain nomination, subnet staking, funded limit orders and automatic purchase plans. With zero SILT, a sender sold 0.01 GAMMA into a funded bid to pay for a one-grain transfer. With an empty book the wallet stopped before signing. Nonce and balances stayed intact. The CLI installed into a fresh Apple Silicon environment, recovered an encrypted wallet and followed a four-seat chain. [Browser transaction results](../substrate/localnet/verified-wallet-portfolio.json) · [Using siltcli](siltcli.md)

In a separate transport rehearsal, the browser rejected a mismatched genesis or certificate. The signed mainnet wallet pins the founding genesis and connects to the public HTTPS endpoint. Users can verify its checksum signature before loading it into Chrome. [Transport rehearsal](../substrate/localnet/verified-wallet-mainnet-profile-transport.json) · [Signed wallet releases](https://github.com/project-silt/wallet/releases/latest)

## Changing release signers

A runtime upgrade requires two of the three stewards to approve the exact code hash and activation terms. Steward rotation has a separate authorization and requires proof that incoming stewards control their keys. With the reviewed node and a shortened notice period, the incoming stewards took over at block 52 and approved a successor at block 53. It activated once at block 64. An archive node and a pruned node agreed on balances, issuance and runtime history through block 65. The public launch configuration requires 57,600 blocks of notice. [Rotation and upgrade receipt](../packages/mainnet/verified-release-operator.json) · [Offline approval procedure](../substrate/clients/RELEASE-STEWARDS.md)

## Dependency findings

The reviewed operator uses Debian’s patched OpenSSL. The inventory found no installed package with a newer security fix available in the tracker snapshot. The operator image still matched 130 open tracker entries and two with undetermined status. The smaller peer library inventory matched 23 open entries. These are package-level findings. Their counts do not measure how many are reachable through Silt. Four RustSec vulnerability entries match libraries in the node’s normal dependency graph. The wallet’s dependency inventory records the packages and code paths covered by that review. For an installed wallet, use its signed ZIP and release notes to identify the build when assessing an advisory. [Operator inventory](../packages/mainnet/audit.json) · [Wallet source review](../tools/silt-wallet/SILT-DEPENDENCIES.json) · [Wallet release notes](https://github.com/project-silt/wallet/releases)

## Remaining checks

v47 (which replaced v46 before activation) is installed on-chain at block 300,000 and ends mining at block 400,000. Silt v2 still needs its seat consensus finished and tested (silent voters, a flood of new seats, partitions, double-signing, an emergency redraw and a long multi-node run), a migration that keeps all mainnet history, and updated clients. v47, the safety release, is in preparation: deep-reorg protection and fresh checkpoints during mining, and a bridge in which the founding validator finalizes blocks with no block reward if v2 isn't live at block 400,001. Sustained public trading load and an independent security review remain open. [Live network status](https://siltapp.io/#explorer) · [The plan](roadmap.md) · [Security reporting](../SECURITY.md)
