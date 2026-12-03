# Silt operator guides

For the invitation rehearsal, see the [reviewed Linux ARM64 release](V20-REVIEWED.md) and the [separate-host setup](SEPARATE-HOSTS.md). The operator toolbox and minimal peer have distinct image IDs in the kit.

For the current standalone SDK release, use the operator guide linked from the [project overview](../../README.md). It covers the release image, raw genesis, ordinary Substrate RPC, ML-DSA wallet and election checkpoint.

## Historical v8 testnet

This source package is for an independently run test of the v8 economic and validator-session profile. The chain starts empty. Operators mine SILT, bond it and compare the first funded election before enabling finality. The election manifest is produced during your run.

Coordinate four operators for the four seats and give each the same source archive. Each builds the node and generates a private key locally. Compare the archive digest over a trusted channel before starting. The handoff rehearsal also needs one synced observer. It can run without a signing key.

1. Verify the archive checksum through the distributor and the included `FILES.sha256` after extraction. Follow [the node setup and launch guide](OPERATORS.md). It includes a locked Cargo build for Unix-like systems, ports, key generation, mining, bonding, signer rotation and evidence export.
2. Agree on a start time, reachable peer endpoints and an authenticated channel for comparing the launch election. The short spec ships with four seats, at least three signers and a 0.15 SILT minimum self-bond. Use separate machines and operator-controlled keys.
3. Run a research subnet and a paid service on this same v8 chain. Each holder uses a separate key and a synced local node’s public API. Record the registration burn, work and review receipts, fee conversion, delivery and refund. [Shared-chain research workflow](../../substrate/clients/README.md#run-a-reviewed-subnet-on-the-shared-chain) · [Separate service provider and buyer](../../substrate/clients/README.md)
4. Return the public evidence JSON and the findings requested in [the review record](REVIEW.md). Each participating operator and independent reviewer should identify which checks they personally performed.

For this spec the expected genesis is `abb17a260c444270593766cce063abd84e5dcf7f7f61311f5a5b97101ac681fd`. Hash the distributed spec before launch. Its SHA-256 is `df3db12529a8f83839202fd4f6d2a67b78ef422fd3585fc9a55447fb7bdf35c9`. The existing reports under `substrate/localnet` describe Silt's past local runs. Your run generates its own keys, block hashes and election manifest.

The standard commands use archive storage for this short rehearsal. Budget disk space for the full testnet history. Operators testing a smaller history window can follow the [retention and recovery guide](../../substrate/localnet/RETENTION.md). Keep at least one archive available for peers that verify the chain from genesis.

The node build was exercised on Apple silicon with Rust 1.100.0. Operators need Cargo registry access or a compatible dependency cache for the first locked source build. The supplied settings are for a short testnet. Public mining parameters and the independent release review remain open. [Current roadmap](../../ROADMAP.md)

To contribute independent data for the public launch settings, follow the [separate mining pilot](MINING-PILOT.md). It uses a separate v9 genesis agreed by its participants.
