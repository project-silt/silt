# The plan: from mining to Silt v2

Silt starts as a proof-of-work chain so that SILT is spread fairly from zero. It then switches to **Silt v2**, a chain built on Bittensor's Subtensor, where anyone who bonds 10 SILT can help run the network. This page lists what happens and when, and explains why. Heights are fixed. Dates are estimates that assume blocks keep their 3-second pace.

## Timeline

| Block | Around | What happens |
| --- | --- | --- |
| 0 | December 4, 2026 | Mainnet starts with zero SILT. CPU mining opens to everyone. |
| 300,000 | December 15, 2026 | The v46 rules switch on. Nodes on older releases stop following the chain. **Upgrade before this block.** |
| 400,000 | December 19, 2026 | The last mined block. About **100,000 SILT** has been mined in total (400,000 blocks × 0.25 SILT). |
| 400,001 | right after | The first block of **Silt v2**. Mining never resumes. |

The current height is on the [explorer](https://siltapp.io/#explorer). If miners slow down or speed up, difficulty adjusts every 16 blocks to pull the average back to 3 seconds, so the dates move only a little.

## Now: mine with v46

v46 is the release everyone should run today. It adds Linux x86-64 builds alongside ARM64, so most PCs and cloud servers can mine. It also adds fixed checkpoints at blocks 61,233, 80,000 and 82,000, so nobody can replace mined history with a private chain. [Mine SILT step by step](join.md)

## At block 400,000: mining ends

**Why end mining at all?** Proof of work was chosen to hand out the first coins fairly: anyone with a CPU could earn them, with no presale and no founder allocation. It is a poor long-term way to secure a small chain. Whoever rents the most CPU can rewrite recent blocks, and energy goes into hashing instead of useful work. Once enough SILT is spread among many holders, bonded seats can secure the chain more cheaply and give faster, final confirmations.

**Why a fixed height?** Everyone can see exactly when mining ends, from the first block. Nobody can extend mining for their own benefit, and miners can plan around a known end.

**Why about 100,000 SILT?** That is 0.48% of the 21 million cap. It is enough for thousands of people to bond a 10 SILT seat, and small enough that most SILT is still earned later by the people who run the network.

## At block 400,001: Silt v2

Silt v2 is Silt's next chain software. It is a fork of [Subtensor](https://github.com/opentensor/subtensor), the chain that runs Bittensor. It keeps all of Silt's mainnet history: every address, balance and mined block carries over. It changes three things.

- **Consensus.** Miners are replaced by **seats**. Anyone can bond 10 SILT for one seat. Seats take turns producing blocks, and a randomly drawn committee of 150 seats finalizes them. [How Silt v2 consensus works](silt-consensus.md)
- **Markets.** Subtensor's liquidity pools are removed. Each subnet token (alpha) trades against SILT on its own order book, modelled on Stellar's. [How Silt works](network.md)
- **Subnets.** Subnet registration opens. Subnets are permanent: once registered, a subnet is never removed.

The v2 code is in development and is not public yet. It will be published, with a signed release and its own tests, before it runs on mainnet.

| Part of Silt v2 | Status (December 8, 2026) |
| --- | --- |
| Remove Subtensor features Silt doesn't use (root network, EVM, leasing, crowdloans, pool orders) | Done, tested locally |
| Remove pools, add the order book, Silt's halvings and 3-second blocks | Done, tested locally |
| Permanent subnets with a SILT burn to register | Done, tested locally |
| Seats, block production and the 150-seat finality committee with post-quantum keys | Specified, in development |
| Migration that keeps all mainnet history | To do |
| Updated wallets, CLI and docs | To do |

## v47: the safety release

v47 is the safety release for the current chain. Its job is to make the handoff at block 400,000 safe whatever happens. If Silt v2 is ready, the network moves to it at block 400,001. If v2 isn't ready, the chain still stops mining at 400,000 and keeps running, with blocks finalized by the founding validator that v46 already sets up. Silt v2 then follows as an upgrade, again keeping all history.

**Why have a safety release?** Switching consensus is the riskiest moment in a chain's life. A fixed deadline shouldn't force untested code into production. With v47 in place, the deadline is never a reason to rush v2.

The details of v47 will be published with its signed release. Watch the [releases page](https://github.com/project-silt/silt/releases).

## What this means for you

| You are… | What to do |
| --- | --- |
| A miner | Install v46 before block 300,000 and keep mining until 400,000. [Mining guide](join.md) |
| A SILT holder | Nothing. Your address and balance carry over to Silt v2. |
| Planning to run a seat | Keep at least 10 SILT plus a little for fees. Seats open in Silt v2. [Seats](silt-consensus.md) |
| Planning a subnet | Registration opens in Silt v2. It costs at least 1 SILT, which is burned. Practice on a local network now. [Subnet guide](subnet-guide.md) |
| Running a Bittensor subnet | Read how subnets, alpha and staking map over. [Bring a Bittensor subnet](bittensor-pilot.md) |
