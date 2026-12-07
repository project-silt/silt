# Silt Consensus Protocol

Silt mainnet began with CPU mining so people could earn SILT from a zero initial supply. The production software still carries its original nominated proof-of-stake (NPoS) handoff rules. Silt Consensus Protocol is the planned successor. The target is to finish proof of work at block **400,000** and finalize the first SCP block at **400,001**. That switch depends on installing the authorized production upgrade before the legacy election window.

## Why change the validator selection rules?

Under Silt’s original NPoS design, token holders back candidates and an election selects a small set of validators. Each elected validator has one vote, but stake backing affects who gets elected. The initial handoff also depends on filling four funded seats. We wanted someone who can run a node to qualify without collecting nominations or asking the founder to add them. We chose Stellar’s approach to reaching agreement on a block, then gave Silt its own rules for deciding who participates.

## What Silt takes from Stellar

Validators nominate candidates for a slot and exchange ballot statements until a quorum agrees on one value. Silt uses that agreement process to certify a specific block hash. The certificate commits to the block’s parent and state. Stellar validators configure which other validators they rely on. [Stellar’s explanation of quorum configuration](https://stellar.org/blog/developers/how-trust-works-on-the-stellar-network)

## What Silt changes

- **The chain determines the roster.** An account permanently bonds 10 SILT and submits a signed check-in. Once the chain records it and the account qualifies, the account can vote without individual operator approval. Each eligible account gets one vote. Extra SILT in that account gives it no extra votes. An operator can still run several accounts by bonding separately for each.
- **Validators apply the same threshold.** The finalized parent determines the roster for its child. Finality requires strictly more than two-thirds of that roster. That means 67 of 100, or all three in a roster of three. If too few voters are online, finality pauses. Nodes cannot independently lower the threshold by deciding which peers look offline.
- **SILT pays for recorded votes.** Check-ins qualify an account to vote. A valid vote for block H can earn a share if its proof is recorded by H+2, with payment at H+3. Recording the deadline on-chain avoids disagreements caused by different machines receiving the same message at different local times.
- **Voting keys use ML-DSA-65.** The bonded account can authorize a replacement voting key for a future height. The account keeps its existing bond and payout destination. This lets an operator move the voting key to a replacement machine without moving the account that owns the bond.

A sole founding validator can finalize while it is available. Its outage pauses finality until it returns or the operator restores it. Later validators spread responsibility as they join the finalized roster. The private implementation has exercised 100 voting accounts, reward deadlines, key rotation and restart recovery. The private handoff selected block 400,000 from the node and certified its child. A signed Live-spec upgrade and an unattended production validator are still required. [Rehearsal evidence and release gates](../substrate/localnet/scp_handoff/README.md)
