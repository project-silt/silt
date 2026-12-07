# Silt release work

The [release review](docs/review.md) records current evidence and outstanding launch conditions. The [mainnet guide](docs/launch.md) is the operator procedure.

| Milestone | What completes it |
| --- | --- |
| Publish a verifiable release | Operators can verify the node, runtime, clients and raw genesis against an independently authenticated release key. |
| Open mining | Independent machines use the same raw genesis, can discover peers and agree on mined blocks. A miner can recover its spending account and spend a mature reward. |
| Begin checkpoint signing | Four funded candidates have been elected. Operators independently compare the election height and hash before authorizing their signers. |
| Switch to nominated proof of stake | The terminal mining checkpoint is certified and the first staking block finalizes. Check the subsidy, signing rewards and the first registration against the same finalized head. |
| Onboard subnets | A new team can register a subnet, perform and score work, verify its payout, then spend or unstake alpha. [Bittensor subnet migration](docs/bittensor-pilot.md) |
