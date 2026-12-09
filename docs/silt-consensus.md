# Silt v2 consensus: seats and the finality committee

From block 400,001, Silt is secured by **seats** instead of miners. Anyone can bond 10 SILT to take a seat. Seats take turns producing blocks, and a randomly drawn **committee of 150 seats** finalizes them. Every active seat gets an equal share of the block rewards. All consensus signatures are post-quantum. For the first year, one founder seat also carries extra finality votes as a safeguard against a takeover and earns no SILT, so finality works like proof of authority while seats stay open and every other seat shares the rewards equally. [The founder safeguard seat](#the-founder-safeguard-seat-first-year)

The design follows the shape of Subtensor, which Silt v2 is built on. Blocks are produced Aura-style, one leader per slot, and finalized GRANDPA-style. Silt changes who may take part (anyone with a seat) and which keys they sign with (ML-DSA-65). This page gives each rule and the reason for it. [The plan and timeline](roadmap.md)

## Key facts

| Rule | Value |
| --- | --- |
| Seat bond | 10 SILT, permanent. One seat per account. |
| Number of seats | No limit |
| Probation for a new seat | About 1 hour of check-ins before it can produce blocks or be drawn. Founding seats (bonded from block 300,000) start eligible. |
| Founding seat without a key | Its first key registration and check-in within 7 days (168 epochs) of the switch makes it eligible at the next epoch, with no probation and outside the growth limit. Once only. |
| Growth limit | Eligible seats grow by at most 10% per hour (at least 4 per hour) |
| Block time | 3 seconds, one leader per slot |
| Finality committee | 150 seats, drawn at random every epoch (about 1 hour) |
| Finality threshold | 101 of 150 votes (more than two-thirds). While fewer than 150 seats are eligible, all of them form the committee, with the same more-than-two-thirds rule. In the first year, 401 of 600 with the safeguard seat. |
| Founder safeguard seat (first year) | One founder seat has 450 finality votes next to the 150 drawn votes, so it alone can finalize. It earns no SILT until it ends. It ends by itself at v2 block 10,512,000 (about 1 year). Being built. |
| Rewards | Block subsidy plus all fees, split equally among the seats active that epoch |
| Double-signing | The 10 SILT bond is burned and the seat is removed |
| Signatures | ML-DSA-65 (FIPS 204) for block seals, votes, check-ins and seat keys |
| Status | In development. See [the plan](roadmap.md). |

## Seats

**Anyone can bond 10 SILT for one seat, and there is no limit on the number of seats.** Nobody approves new seats, and nobody has to collect votes from token holders. If you can run a node and hold 10 SILT, you can take part.

**Why equal seats?** Each seat has the same chance to produce a block, the same chance to be drawn for the committee and the same share of rewards. Extra SILT in the account buys nothing. In stake-weighted systems, the largest holders earn the most and gain the most influence, so power tends to concentrate over time. Equal seats reward running a node rather than holding a large balance. A wealthy operator can still run many seats, but only by bonding 10 SILT and running a live node for each one. The cost is linear and visible, and every seat must actually stay online to earn.

**Why 10 SILT?** It is small enough that an early miner could earn it in about 40 blocks, so taking part isn't reserved for large holders. It is large enough that creating thousands of fake seats costs real money. It is also the penalty for double-signing, so it has to hurt.

**Why is the bond permanent?** A bond that can be withdrawn can be pulled out just before misbehaving, which leaves nothing to punish. A permanent bond also shows long-term commitment. If a seat goes quiet, the bond stays, and the seat can come back by checking in again.

**Why one seat per account?** It keeps the accounting simple. One account maps to one seat, one key and one reward share. An operator who wants more seats uses more accounts, each with its own bond.

## What a seat node needs

A seat doesn't hash. Its node produces a block when it's picked as leader and signs finality votes when it's on the committee, so an ordinary computer is enough. What matters most is staying online: a seat that misses its blocks or votes for a while becomes inactive and earns nothing until it checks in again. Its bond is never burned for being offline. Only double-signing burns it.

| | Minimum | Recommended |
|---|---|---|
| CPU | 2 cores, 64-bit (x86-64 or ARM64) | 4 cores |
| Memory | 2 GB | 4 GB |
| Disk | 100 GB free, SSD | 250 GB free, SSD |
| Network | Broadband, 10 Mbit/s up and down, no tight data cap | 25 Mbit/s or more, wired |
| Uptime | Online around the clock | The same, with automatic restart after a reboot |
| SILT | 10 SILT for the bond, plus a little for fees | The same |

These are early figures from local test networks and design estimates. Final figures will follow the v2 rehearsal.

- **Memory:** a node used about 400–500 MB in a 24-hour test run. The rest is headroom for the operating system and peaks.
- **Disk:** consensus data adds about 0.16 GB a day at 150 seats, about 60 GB a year, plus ordinary transactions. The chain's history keeps growing.
- **Network:** finality votes are post-quantum signatures of about 3.3 KB each, and a committee node exchanges them every round. Traffic is steady and can reach hundreds of GB a month, so avoid metered or capped connections.
- **One key, one machine.** Never run the same seat key on two machines. The node refuses to sign if it sees its key in use elsewhere, but running one key twice can still get the bond burned.
- **Home computers work.** A desktop or laptop that stays awake and connected is fine. On a Mac or Windows PC the node runs in Docker, as mining does today. Turn off sleep while it runs.

## Founding seats

Accounts that bonded 10 SILT from block 300,000, before Silt v2, start Silt v2 as eligible seats. They skip probation and the growth limit, so v2 starts with many independent seats instead of a handful. A small committee is cheap to take over. [Why founding seats matter](roadmap.md#founding-seats-from-block-300000) · [Founding seat grants](founding-seat-grants.md)

**Seat keys.** A founding seat is eligible from the first v2 block if its owner declared a seat key before block 400,000. A founding seat without a key starts inactive. Its owner registers a key (signed with the account's existing key) and starts a node that checks in. If the first check-in comes within 7 days (168 epochs) of the switch, the seat becomes eligible at the start of the next epoch. It skips probation and the growth limit, once only. After 7 days, it joins like any new seat. The bond stays either way.

**Why the 7-day window?** Every bonder gets time to set up a node and join at full weight, without racing the 10% growth limit. A seat that turns up much later grows in at the normal rate, like any new seat. Activation waits for the next epoch, so the timing of a check-in can't change who leads blocks in the current epoch.

### The founding-seat risk, in numbers

During the first year, the [founder safeguard seat](#the-founder-safeguard-seat-first-year) blocks the attacks below. These numbers matter when it ends, so the pool of honest, independent seats needs to grow during that year.

Founding seats skip probation and the growth limit, and bonding is open to anyone. One account gets one seat, but one person can open many accounts. **About 1,000 SILT buys about 100 founding seats.** That is roughly 1% of the 100,000 SILT that exists at the switch.

What 100 seats can do depends on how many honest founding seats there are:

| Honest founding seats | Attacker's share | What 100 attacker seats can do |
| --- | --- | --- |
| Fewer than 50 | More than two-thirds | Every seat is on the committee, so the attacker can **finalize any block** |
| 50 | Two-thirds | Every seat is on the committee. The attacker can **stall finality** at will, but can't finalize a false block |
| 200 | One-third | Can stall finality in about 1 hourly draw in 2 |
| 400 | One-fifth | Can stall finality in about 1 draw in 500,000 (about once in 60 years of hourly draws) |
| 900 | One-tenth | Can stall finality in about 1 draw in 10^18 |

With 150 or more seats in total, 100 seats can never reach the 101 votes needed to finalize a false block. They can only try to stall finality, and blocks keep coming while finality is stalled.

**Why many honest founding seats matter.** The committee is only as safe as the pool it's drawn from. A random draw protects the chain only if most of the pool is honest and independent. Every honest founding seat dilutes an attacker's share, and the table shows that each doubling cuts the odds dramatically. If you plan to take part in Silt v2, bonding a founding seat from block 300,000 and declaring its key before block 400,000 makes the chain safer from its first block. [How to bond](join.md#bond-a-founding-seat-from-block-300000)

**The backstop.** If finality stops for 24 hours, the [emergency redraw](#emergency-fallback) picks a new committee from seats that produced blocks in the last 2 hours. Seats that stop voting are also marked inactive and drop out of the draw (see [Inactivity](#inactivity-and-double-signing)). Together, these restart finality after a stall. The redraw can't remove an attacker's seats that stay online, so it is a backstop and doesn't replace a large honest pool. Finalizing a false block needs 101 committee votes, and neither the redraw nor anything else can make up for a pool that an attacker already controls.

## Joining: probation and the growth limit

A new seat must stay online and check in for about an hour before it can produce blocks or be drawn for the committee. After probation, seats are admitted in order, and the number of eligible seats can grow by at most 10% per hour. It can always grow by at least 4 per hour, so a small network can still grow.

**Why?** Without these rules, an attacker with enough SILT could bond thousands of seats at once and immediately make up most of the next committee. Probation proves a seat is really online. The growth limit means any takeover would take many hours of steady, visible growth, giving everyone else time to notice and respond.

## Block production

Time is divided into 3-second slots. For each slot, one leader is picked from the eligible seats using a deterministic draw seeded from the last finalized block. The leader builds the block and signs it with one post-quantum signature. If the leader is offline, the slot stays empty and the next leader continues. Nodes follow the longest chain built on top of the latest finalized block.

**Why seed from the finalized block?** Finalized blocks can't change. If the seed came from recent, unfinalized blocks, a leader could try many versions of its block to steer future draws toward itself.

**Why 3 seconds?** Silt has run at a 3-second target since its first mined block, and the halving schedule is counted in blocks. Keeping the same pace keeps the issuance schedule on the same calendar.

## Finality: the 150-seat committee

Producing a block doesn't make it final. Every epoch (about an hour), 150 seats are drawn at random from the eligible seats to form the finality committee. The committee votes GRANDPA-style. When 101 of the 150 agree on a block, that block and all blocks before it are final and can never be reversed.

**Why separate production from finality?** The chain keeps producing blocks and including transactions even if finality stalls for a while. When enough voters return, the committee finalizes the whole backlog at once. A temporary outage slows confirmations but doesn't stop the chain.

**Why a committee instead of every seat?** Seats are unlimited, but every vote costs bandwidth and storage. Post-quantum signatures are large: an ML-DSA-65 signature is about 3.3 KB, compared with 64 bytes for a classical one. If every seat voted on every round, costs would grow without bound. A fixed committee keeps them flat however many seats join.

**Why 150?** It is large enough that a random draw is very unlikely to favour an attacker, and small enough to keep votes affordable. To stop finality, an attacker needs more than a third of the committee (50 seats). With 10% of all seats, the chance of drawing 50 is about 1 in 10^14. With 20%, it is about 1 in 11,000 per draw. Even then, the attacker can only pause finality while blocks keep coming. To finalize a false block, it would need 101 seats. With 30% of all seats, the chance of that is about 1 in 10^20.

**Why 101?** Agreement from more than two-thirds of a group means any two agreeing groups overlap in more than a third of its members. So as long as fewer than a third are dishonest, two conflicting blocks can never both be finalized. This is the standard threshold for Byzantine fault-tolerant agreement.

**Why redraw every hour?** A committee that stays the same for a long time is an easier target for bribes or attacks. Hourly draws also spread voting work fairly across all seats.

## The founder safeguard seat (first year)

**Status: decided, being built.**

Open seats have one weak spot at the start. Nobody can tell one person with many accounts from many different people, so the only defence against a takeover is cost: an attacker needs more than two-thirds of the committee's votes. At block 400,001 there are few honest seats yet, so a few hundred attacker seats could stall finality or finalize a false history. To close that gap, one founder seat carries extra finality votes for the first year:

- **450 finality votes**, next to the 150 drawn seats at 1 vote each. A block needs 401 of the 600 votes, so the safeguard seat alone can finalize, and no number of attacker seats can finalize a block or stall finality.
- **Votes only, no money.** It earns no SILT until block 10,512,000. Its share goes to the other seats. It still takes its turn producing blocks, unpaid, and its 10 SILT bond can still be burned for double-signing. After the year it earns like any other seat.
- **Always on the committee,** outside the random draw, so it is never counted twice.
- **It ends by itself** at v2 block 10,512,000 (about 1 year). The seat then has 1 vote, like every other seat. Nobody has to act.
- **Revoke and replace.** For the same year, 2 of the 3 offline steward keys can switch off the safeguard seat's voting key or replace it, for example if it is stolen. They can do nothing else with it, and this power also ends at block 10,512,000.

**In plain terms:** for the first year, finality works like proof of authority: the founder's seat decides which blocks become final. Everything else stays open. Anyone can bond a seat, every seat takes turns producing blocks, and every other active seat earns an equal share.

**What it can't do.** Every node still checks every block. The safeguard seat can't make an invalid block valid, so it can't forge signatures, move anyone else's funds or create extra SILT. It decides which valid history becomes final.

**If its node is down,** finality pauses until the node returns. Blocks and transactions continue.

**Why the founder?** At the switch, the founder has mined most of the SILT that exists. In any open chain, early security comes from whoever holds the scarce resource. Using it to make a takeover impossible in the first year is safer than hoping enough independent seats show up on day one.

**Why extra votes on one seat?** Running hundreds of nodes isn't practical. Extra votes on one seat give the same protection with one node.

**Why no rewards?** The safeguard protects the chain. Extra votes with no pay keeps it plainly fair: the founder gets no money for holding that power.

**Why a fixed end?** The honest seat pool needs time to grow, and the end date is in the code, so nobody has to trust the founder to give the power up. When it ends, security rests on the seat pool alone, as shown in [the founding-seat risk](#the-founding-seat-risk-in-numbers).

## Inactivity and double-signing

A seat that misses its block slots or its committee votes for a set period becomes **inactive**. It isn't picked to lead or drawn for the committee, and it earns nothing until it checks in again. Its bond stays.

A seat that signs two different blocks for the same slot, or two conflicting finality votes, can be caught with a proof. Anyone can submit the proof. The seat's 10 SILT bond is **burned** and the seat is removed for good.

**Why punish only double-signing?** Going offline is usually an accident, such as a power cut or a bad update. Inactivity already stops the rewards, and that is enough. Signing two conflicting things is the actual attack on safety, it is never an accident with correct software, and it can be proven. Burning the bond (instead of giving it to the reporter) stops an operator from reporting itself to recover part of the penalty.

## Rewards

Each block's SILT subsidy, plus all transaction fees, goes into a pot for the epoch. At the end of the epoch, the pot is split **equally** among every seat that was active during it. SILT emission pays only for chain security. None of it goes to subnets.

**Why split equally instead of paying the block author?** Paying whoever produces a block makes income lumpy and rewards fighting over slots. A seat that votes on the committee does as much security work as one that produces blocks. An equal split among active seats pays everyone who keeps the chain safe, and makes a seat's income predictable.

**Why give fees to seats instead of burning them?** As the subsidy halves over the years, fees must eventually pay for security. Sending them to seats from the start keeps that incentive in place.

## Post-quantum keys

Block seals, finality votes, check-ins and seat keys all use **ML-DSA-65**, the post-quantum signature standardized as FIPS 204. Silt accounts already use it. No classical sr25519 or ed25519 keys are used in consensus. Each key records its scheme, so a smaller signature such as FN-DSA (Falcon-512) can be added by a later upgrade once it is standardized and well tested.

**Why?** A large enough quantum computer could forge classical signatures. In consensus, that would mean forging blocks or votes, which breaks the chain whatever the account keys use. Silt aims to be quantum-resistant end to end.

**What it costs:** the design budget is 0.6 GB of signature data per day. The current estimate for a full 150-seat committee is about 0.16 GB per day stored, in the worst case. The real figure will be measured on a long multi-node test before release.

## Emergency fallback

If nothing is finalized for 24 hours, one offline emergency key, held by the founder, may sign a single kind of message. It tells the chain to redraw the committee from seats that produced blocks in the last 2 hours. The chain accepts the message only in that stalled state, at most once per 24 hours of stall. The key can't move funds, change seats, change any setting or do anything else. It ends by itself at v2 block 10,512,000 (about 1 year), together with the founder safeguard seat.

**Why?** If most of a committee disappears at once, for example because of a network split or a bad release, GRANDPA-style finality can't continue on its own. The fallback is a narrow, visible way to restart it with seats that are provably online. It is a trust assumption, so its powers are as small as possible and the rules are public.

## Tests before release

Silt v2 consensus ships only after these pass: silent voters, a sudden flood of new seats, network partitions, double-signing, a stall followed by an emergency redraw, the safeguard seat offline, revoked and reaching its end height, and a long run on a multi-node local network.

## Why not the Stellar Consensus Protocol?

Earlier Silt plans used the Stellar Consensus Protocol (SCP) after mining. Silt v2 doesn't. SCP asks each validator to choose which other validators it trusts. That works well for Stellar's known institutions, but it is hard to combine with open entry, where anyone can join without being trusted by name, and with equal rewards. An audit of the earlier design also found that an open validator set could let a single newcomer stall the chain. So v46 closes validator joining at the handoff. Silt v2 uses a random committee with a fixed threshold instead. That model is well understood and fits open seats. Silt still credits Stellar for the design of its order book. [How the order book works](alpha-markets.md)

## Credits

Silt v2 is a fork of [Subtensor](https://github.com/opentensor/subtensor) by the Opentensor Foundation (Apache-2.0). Block production follows the shape of Aura, and finality uses the `finality-grandpa` voter from Parity's [polkadot-sdk](https://github.com/paritytech/polkadot-sdk). The doppelganger check, which stops a node from signing if its key is already active elsewhere, follows an idea from Ethereum consensus clients.
