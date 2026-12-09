# The plan: from mining to Silt v2

Silt starts as a proof-of-work chain so that SILT is spread fairly from zero. It then switches to **Silt v2**, a chain built on Bittensor's Subtensor, where anyone who bonds 10 SILT can help run the network. This page lists what happens and when, and explains why. Heights are fixed. Dates are estimates that assume blocks keep their 3-second pace.

## Timeline

| Block | Around | What happens |
| --- | --- | --- |
| 0 | December 4, 2026 | Mainnet starts with zero SILT. CPU mining opens to everyone. |
| 300,000 | December 15, 2026 | The v47 rules switch on. Nodes on v46 or older stop following the chain. **Install v47 before this block.** Founding-seat bonds open. |
| 400,000 | December 19, 2026 | The last mined block. About **100,000 SILT** has been mined in total (400,000 blocks × 0.25 SILT). |
| 400,001 | right after | The first block of **Silt v2**. Mining never resumes. If v2 isn't live yet, the v47 bridge runs with no block reward until it is. |

The current height is on the [explorer](https://siltapp.io/#explorer). If miners slow down or speed up, difficulty adjusts every 16 blocks to pull the average back to 3 seconds, so the dates move only a little.

## Now: mine with v47

**Why by block 300,000?** At block 300,000 the chain installs the v47 rules on itself, and a node running older software, including v46, can't follow those rules, so it leaves the chain at that block.

v47 is the release everyone should run today. It replaces v46, which was never activated. It runs on Linux x86-64 and ARM64, so most PCs and cloud servers can mine. It has fixed checkpoints at blocks 61,233, 80,000, 82,000, 100,000 and 105,000, and it refuses any reorganization deeper than 100 blocks, so nobody can replace mined history with a private chain. [Mine SILT step by step](join.md)

## Founding seats (from block 300,000)

From block 300,000, anyone can permanently bond 10 SILT on the current chain. Under v47 the bond gives no vote: only the founding validator finalizes blocks. But every bond made under v47 **carries over as a Silt v2 seat at block 400,001**. It starts eligible: it can produce blocks and be drawn for the committee from v2's first block, without waiting through probation or the hourly growth limit. As in v2, the bond is permanent and one account holds at most one seat.

**Why?** Silt v2 is secure because its 150-seat committee is drawn at random from many independent seats. A chain that starts with only a handful of seats has a tiny committee, and a tiny committee is cheap to take over. With 5 seats, an attacker who controls 2 can stall finality and one who controls 4 can finalize anything. Seats can only be added at about 10% an hour, so growing from a handful to 150 seats would take about a day. Founding seats let v2 start with many independent seats from its first block.

**What you need:** 10.0001 SILT of spendable (matured) balance: 10 SILT for the bond plus a 0.0001 SILT fee. The bond can never be withdrawn.

**How to bond:** once the chain passes block 300,000, run `siltcli --account miner participate` against your synced v47 node and type your wallet password yourself. siltcli shows the 10 SILT bond and fee before you confirm, and `siltcli --account miner status` then shows `Seat bond  10 SILT, bonded at block …`. [Step-by-step bonding instructions](join.md#bond-a-founding-seat-from-block-300000)

**Grants:** to help people run founding seats, the founder gives 11 SILT per person, 10 for the bond and 1 for fees, and pledges to run at most 3 seats. [Founding seat grants](founding-seat-grants.md)

## At block 400,000: mining ends

**Why end mining at all?** Proof of work was chosen to hand out the first coins fairly: anyone with a CPU could earn them, with no presale and no founder allocation. It is a poor long-term way to secure a small chain. Whoever rents the most CPU can rewrite recent blocks, and energy goes into hashing instead of useful work. Once enough SILT is spread among many holders, bonded seats can secure the chain more cheaply and give faster, final confirmations.

**Why a fixed height?** Everyone can see exactly when mining ends, from the first block. Nobody can extend mining for their own benefit, and miners can plan around a known end.

**Why about 100,000 SILT?** That is 0.48% of the 21 million cap. It is enough for thousands of people to bond a 10 SILT seat, and small enough that most SILT is still earned later by the people who run the network.

## At block 400,001: Silt v2

Silt v2 is Silt's next chain software. It is a fork of [Subtensor](https://github.com/opentensor/subtensor), the chain that runs Bittensor. It keeps all of Silt's mainnet history: every address, balance and mined block carries over. It changes three things.

- **Consensus.** Miners are replaced by **seats**. Anyone can bond 10 SILT for one seat. Seats take turns producing blocks, and a randomly drawn committee of 150 seats finalizes them. For the first year, a founder safeguard seat also controls finality, so a takeover is impossible while the seat pool grows. [How Silt v2 consensus works](silt-consensus.md) · [The safeguard seat](silt-consensus.md#the-founder-safeguard-seat-first-year)
- **Markets.** Subtensor's liquidity pools are removed. Each subnet token (alpha) trades against SILT on its own order book, modelled on Stellar's. [How Silt works](network.md)
- **Subnets.** Subnet registration opens. Subnets are permanent: once registered, a subnet is never removed.

The v2 code is in development and is not public yet. It will be published, with a signed release and its own tests, before it runs on mainnet.

| Part of Silt v2 | Status (December 8, 2026) |
| --- | --- |
| Remove Subtensor features Silt doesn't use (root network, EVM, leasing, crowdloans, pool orders) | Done, tested locally |
| Remove pools, add the order book, Silt's halvings and 3-second blocks | Done, tested locally |
| Permanent subnets with a SILT burn to register | Done, tested locally |
| Seats, block production and the 150-seat finality committee with post-quantum keys | Specified, in development |
| Founder safeguard seat for the first year | Decided, being built |
| Migration that keeps all mainnet history | To do |
| Updated wallets, CLI and docs | To do |

## v47: the safety release (required before block 300,000)

v47 is the safety release for the current chain. **Every node and miner must install it before block 300,000.** The zero block reward after mining is a change to the chain's rules, and on this chain new rules arrive only with a node release at a fixed height. So v47 takes v46's place at block 300,000 instead of arriving later. It does three things:

- **Mining ends at block 400,000, as planned.** Nothing about the cutoff changes.
- **A bridge if Silt v2 is late.** If v2 isn't live at block 400,001, the founding validator finalizes blocks as a bridge until it is. **No block reward is paid during the bridge**, so the supply stays at about 100,000 SILT until v2 takes over. Silt v2 then arrives as an upgrade that keeps all history.
- **Stronger protection during the rest of mining.** v47 refuses deep reorganizations (attempts to replace more than the last 100 blocks with a privately mined chain) and adds checkpoints at 100,000 and 105,000 to those at 61,233, 80,000 and 82,000.

**Why no reward during the bridge?** The bridge relies on a single founding validator. Paying it the block subsidy would hand new SILT to one party, which goes against the fair, mined start. With no reward, nobody gains from the bridge lasting longer than necessary.

**Why have a safety release?** Switching consensus is the riskiest moment in a chain's life. A fixed deadline shouldn't force untested code into production. With v47 in place, the deadline is never a reason to rush v2.

[Signed v47 release](https://github.com/project-silt/silt/releases/tag/silt-mainnet-v47-linux) · [Install steps](join.md) · [The detailed plan](https://github.com/project-silt/silt/blob/main/packages/mainnet/V47-PLAN.md)

## What this means for you

| You are… | What to do |
| --- | --- |
| A miner | Install v47 before block 300,000 and keep mining until 400,000. [Mining guide](join.md) |
| A SILT holder | Nothing. Your address and balance carry over to Silt v2. |
| Planning to run a seat | Bond 10 SILT from block 300,000 for a founding seat that carries over to Silt v2. [Founding seats](#founding-seats-from-block-300000) |
| Planning a subnet | Registration opens in Silt v2. It costs at least 1 SILT, which is burned. Practice on a local network now. [Subnet guide](subnet-guide.md) |
| Running a Bittensor subnet | Read how subnets, alpha and staking map over. [Bring a Bittensor subnet](bittensor-pilot.md) |
