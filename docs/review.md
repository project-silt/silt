# Mainnet launch assurance

The reviewed software can start a chain at zero supply, distribute SILT through mining, and hand block production to four elected validators. The tests below ran on local infrastructure. A founder still has to prepare and sign the actual genesis, provide reachable peers and an HTTPS wallet endpoint, and verify a fresh installation from a second machine. [Founder’s launch instructions](launch.md)

## Mining, finality and rewards

The full-height launch profile stayed at block zero before its scheduled opening. A miner received rewards, bonded SILT, accepted a nomination and resumed from its original database after shutdown. At block 27 total issuance was exactly 6.75 SILT. The test used the production election heights and stopped long before the first election. [Solo startup receipt](../packages/mainnet/verified-solo-start.json)

A second network used a shorter mining window. Three bonded candidates continued mining beyond the earliest cutoff. When the fourth qualified, the funded election set the final mining height. The last mining block and its first staking child each paid one subsidy. With one validator offline the other three kept finalizing. In a separate partition rehearsal, two pairs paused, reconnected under 2% packet loss and agreed with an observer while orders continued arriving. [Four-validator handoff](../packages/mainnet/verified-short-handoff.json) · [Trade and finality measurements](../substrate/localnet/cadence_rehearsal/PARTITION-TRADES.md)

Two operator decisions matter here. The founding validators compare and pin the same election height and hash before signing. They also need independent infrastructure. Four keys on one host exercise the code, but a single host failure takes down all four. A three-second slot is a turn to propose a block. The interval between finalized blocks can be longer.

## Bringing a subnet to Silt

In the Stocktensor migration, an upstream miner served forecasts and an upstream validator scored them. The Silt adapter authenticated the worker identities and submitted the grades. The miner earned 1.025 STOCK, the validator earned 1.014207002, the staker earned 0.010792998 in dividends, and the owner earned 0.45. The staker then unstaked into a spendable STOCK balance with an empty order book and paid the transaction fee in SILT. The example uses local market inputs. Each new subnet still needs to test its own admission, transport and scoring code. [Migration walkthrough](bittensor-pilot.md) · [Finalized balances and receipts](../substrate/localnet/verified-stocktensor-migration.json)

## Wallet and CLI

The installed browser extension created, backed up and restored a quantum-resistant account. Browser transactions exercised chain nomination, subnet staking, funded limit orders and automatic purchase plans. With zero SILT, a sender sold 0.01 GAMMA into a funded bid to pay for a one-grain transfer. With an empty book the wallet stopped before signing. Nonce and balances stayed intact. The CLI installed into a fresh Apple Silicon environment, recovered an encrypted wallet and followed a four-seat chain. [Browser transaction results](../substrate/localnet/verified-wallet-portfolio.json) · [Using siltcli](siltcli.md)

The browser checked the expected genesis over HTTPS and rejected a mismatched genesis or certificate. That rehearsal used a disposable hostname and certificate authority. Repeat it against the actual public endpoint and the wallet built for that genesis before distributing the wallet. [Transport results](../substrate/localnet/verified-wallet-mainnet-profile-transport.json)

## Changing release signers

A runtime upgrade requires two of the three stewards to approve the exact code hash and activation terms. Steward rotation has a separate authorization and requires proof that incoming stewards control their keys. With the reviewed node and a shortened notice period, the incoming stewards took over at block 52 and approved a successor at block 53. It activated once at block 64. An archive node and a pruned node agreed on balances, issuance and runtime history through block 65. The public launch configuration requires 57,600 blocks of notice. [Rotation and upgrade receipt](../packages/mainnet/verified-release-operator.json) · [Offline approval procedure](../substrate/clients/RELEASE-STEWARDS.md)

## Dependency findings

The reviewed operator uses Debian’s patched OpenSSL. The inventory found no installed package with a newer security fix available in the tracker snapshot. The operator image still matched 130 open tracker entries and two with undetermined status. The smaller peer library inventory matched 23 open entries. These are package-level findings. Their counts do not measure how many are reachable through Silt. Four RustSec vulnerability entries match libraries in the node’s normal dependency graph. The browser extension retains two package notices whose affected code paths are absent from the bundle. Refresh the inventories before signing a release. [Builds and dependency scopes](../packages/mainnet/audit.json) · [Wallet dependency review](../tools/silt-wallet/SILT-DEPENDENCIES.json)

## Before opening the network

We signed and verified a 114-file distribution for a disposable genesis, loaded its operator image and checked that its wallet identified the same network. A fresh peer joined through the advertised bootnode and independently synchronized the miner’s eighth block. Both nodes ran on one host. [Signed release and peer results](../packages/mainnet/verified-release-operator.json)

Publish the signed artifacts, bootnode address and opening terms in time for other operators to verify them. Have someone on another connection verify the release-key fingerprint through an independent channel, sync from the advertised bootnode, and check genesis and wallet balances. Restore a backup and confirm the node resumes with its original identity. Public wide-area operation, independent security review and sustained real-world load remain outstanding. A private one-host rehearsal cannot establish those results. [Prepare and launch mainnet](launch.md) · [Security reporting](../SECURITY.md)
