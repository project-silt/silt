# Seats (`pallet-silt-seats`)

This pallet decides who makes Silt's blocks and who finalizes them. This page explains what it does and **why** each rule exists. It is written for both people and AI agents. The full technical spec is `silt/PHASE3.md`. The binding design is `silt/DESIGN.md`.

Credit: block production follows the shape of Aura, and finality follows GRANDPA (Parity Technologies, polkadot-sdk; the `finality-grandpa` crate). The vote journal and the deterministic ML-DSA signing come from Silt's own mainnet consensus code.

## The short version

- Anyone can bond **10 SILT** for one **seat**. The bond is permanent: there is no unbond call.
- Each seat holds an **ML-DSA-65** consensus key (post-quantum). It signs blocks, finality votes and check-ins.
- Every 3 s slot has one **leader**, drawn at random from the active seats. The leader makes the block.
- Every hour (one epoch), a **committee** of 150 seats is drawn at random from the active seats. It votes to finalize blocks. Any 101 of the 150 votes finalize a block.
- Seats that stay online share the block subsidy and all fees equally. Seats that sign two conflicting things lose their bond.

## Why each rule is the way it is

**One seat = 10 SILT, and all seats are equal.** There is no stake weighting. A rich holder cannot buy a bigger vote with one big bond. To get more influence, they must run more seats: each costs another 10 SILT and has to stay online. Equal seats keep the rule simple and the reward fair. Every online seat gets the same share.

**Bonds are permanent.** A seat that could leave at any time could do damage and walk away with its bond. A permanent bond always stays at risk of slashing, and it makes buying seats for a quick attack expensive.

**A 150-seat committee, threshold 101.** Finality needs a group that is big enough to be hard to capture, and small enough that every member's votes reach everyone in seconds. With 150 seats drawn at random, an attacker needs about a third of *all* seats to have a real chance of stalling a committee, and about two thirds to finalize something false. Each vote is a 3.3 KB ML-DSA signature, so 150 voters is about 3 GB a day of vote gossip at 30 s rounds. Many more voters would cost too much bandwidth. Far fewer would make a committee cheap to take over.

**The committee is redrawn every hour.** A fixed committee would be a fixed target. With a fresh random draw each epoch, an attacker cannot know in advance whom to bribe or knock offline.

**Leaders are drawn at random, from the last finalized block.** The seed for the next epoch comes from a block that is already final, so nobody can reroll it by making forks. It is fixed one epoch ahead, so every node agrees on the leader of each slot.

**Probation: four check-ins in a row (about 1 hour).** A new seat must show its node is really online before it can lead or vote. Otherwise someone could bond many seats with no nodes behind them, and leave slots empty or committees short.

**The growth cap: at most `max(10% of active seats, 4)` new seats per hour.** Without a cap, an attacker could bond thousands of seats at once and take most of the next committee. With the cap, the active set can grow by only about 10% per epoch, which honest seats can see coming. Four admissions per hour are always allowed, so a tiny network can still grow.

**Inactive after 3 missed slots in a row, or 2 committee sets without a vote.** Offline seats waste slots and weaken committees. They are paused, not punished: the bond stays. To come back, a seat checks in and queues again under the cap. When a whole committee stalls, nobody is marked inactive. The last active seat is never paused.

**Slashing only for double-signing.** Signing two different blocks for one slot, or two conflicting votes in one round, is the only thing that can break safety. That burns the whole 10 SILT and bans the key forever. Being offline is never slashed. Reporters get no reward, so nobody gains by provoking reports.

**Fees go to seats, not burned.** Seats do the work of securing the chain, so they earn the subsidy and the fees. Seat rewards are paid per epoch in batches, and leftover dust carries forward, so the pot always adds up exactly.

**Finality is proven on chain.** At least every 400 blocks, and at every committee change, a block carries the finality certificate. The chain itself then knows who voted (for rewards and inactivity), and new nodes can check finality from the chain alone.

**One offline emergency key.** If nothing is finalized for 24 hours of slots, one offline key can sign a single message. It redraws the committee from seats that made blocks recently. It is accepted only during such a stall, and it can do nothing else. This exists so the chain can never be stuck for good. It cannot move funds or change rules.

**ML-DSA-65 everywhere, with a scheme byte.** ML-DSA-65 (FIPS 204) is a final post-quantum standard, and Silt mainnet already uses it. Every key records its scheme, so a smaller scheme (Falcon-512 / FN-DSA) can be added by an upgrade once it is final and tested.

**The consensus key is separate from the account key.** The node needs its signing key online, hot. The account that holds the bond can stay cold. A proof of possession stops anyone from claiming someone else's key.

## Founding seats

At the switch from Silt v1 to v2, every v46 validator bond becomes a **founding seat** (DESIGN.md, "Founding seats"):

- the 10 SILT stays bonded, the bonding account owns the seat, and the seat starts **Active**;
- it skips probation and does not count against the growth cap;
- one seat per account still holds.

**Why:** a v2 chain that started with a handful of seats would have a tiny committee that is cheap to take over. With 5 seats, 2 can stall finality and 4 can finalize anything. Because of the growth cap, it would take about a day to reach 150 seats. Founding seats give v2 many independent seats from its first block.

A founding seat whose account had no v46 voting key starts **Inactive** and without a key. It is never a leader and never drawn. To join, its owner registers a key with `rotate_seat_key` (with a proof of possession), checks in, and is admitted under the normal rules. Its bond stays the whole time.

In code, founding seats come from `founding_seats` in the genesis config or from `Pallet::import_founding_seat(owner, key, bonded_at)`, which the v2 migration will call.

## Calls

| Index | Call | Who | What |
|---|---|---|---|
| 0 | `bond_seat(key, pop)` | any account | Hold 10 SILT, create a seat in probation. |
| 1 | `check_in(seat, window, key_gen, sig)` | the node (unsigned) | Prove the seat's node is online in this 15-minute window. |
| 2 | `rotate_seat_key(key, pop)` | seat owner | New key from next epoch; or, for a keyless founding seat, register its first key now. |
| 3 | `note_finality(cert)` | block author (inherent) | Prove a finalized block on chain. |
| 4 | `report_block_equivocation(proof)` | anyone (unsigned) | Two seals for one slot: slash. |
| 5 | `report_vote_equivocation(proof)` | anyone (unsigned) | Two votes in one round: slash. |
| 6 | `emergency_redraw(msg, sig)` | emergency key (unsigned) | Redraw a stalled committee. |

There is no unbond, no root call and no parameter setter. Parameters are set in genesis and change only by runtime upgrade.
