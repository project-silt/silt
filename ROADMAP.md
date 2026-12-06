# Silt release work

The [release review](docs/review.md) records current evidence and outstanding launch conditions. The [mainnet guide](docs/launch.md) is the operator procedure.

| Milestone | What completes it |
| --- | --- |
| Publish a verifiable release | Operators can verify the node, runtime, clients and raw genesis against an independently authenticated release key. |
| Open mining | Independent machines use the same raw genesis, can discover peers and agree on mined blocks. A miner can recover its spending account and spend a mature reward. |
| Prepare SCP | Specify the initial trust configuration, migration of existing bonds and nominations, and per-block participation proofs. Release compatible nodes and clients and rehearse the cutoff and loss of quorum. |
| Switch permanently to SCP | Block 400,000 ends mining. Confirm that 400,001 finalizes only through SCP, the chain waits without quorum, and eligible accounts share the full block subsidy. [Consensus and validator rewards](docs/tokenomics.md) |
| Onboard subnets | A new team can register a subnet, perform and score work, verify its payout, then spend or unstake alpha. [Bittensor subnet migration](docs/bittensor-pilot.md) |
