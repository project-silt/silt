# Silt v2 consensus: nominated proof of stake (NPoS)

Status: design (Dec 9, 2026). Nothing here is built yet. Branch `silt/npos`, based on
`silt/phase3-consensus` at `afdf4a5b1`. Local only, like the rest of the fork.

This replaces the seat design (10 SILT seats, a random 150-seat committee, DESIGN.md
"Consensus") and the founder safeguard seat (SAFEGUARD-SEATS.md). Lee decided the direction on
Dec 9. The binding summary is DESIGN.md, "Consensus: NPoS (Dec 9)". This file explains it and
says why.

Credit: the election and slashing ideas come from Polkadot (Web3 Foundation research,
Parity's `sp-npos-elections`, Apache-2.0). Block production and finality are the phase-3 Silt
slots and Silt finality, which follow Aura and GRANDPA (PHASE3.md, "Credit").

## 1. The short version

- Anyone can lock SILT ("bond") and either **validate** (run a node) or **nominate** (back up
  to 16 validators). Each day an election picks the validators. The election is sequential
  Phragmén with balancing: it spreads backing as evenly as it can across the winners.
- A validator's **finality vote weight** is the stake behind it, capped at 15% of the total so
  that no single key can finalize and 2 of 7 validators can be offline.
- **All new SILT (0.25 per block, about 7,200 a day) and all fees go to stakers, pro rata to
  stake.** Nothing goes to subnets, nothing is burned, there is no cap on staking.
- Stake earns from the first session after it is bonded. Its **vote weight** ramps in over 28
  days, and new weight is let in at most 5% a day.
- Unbonding takes 28 days, and stake can be slashed the whole time. Double-signing slashes the
  validator and its nominators. Going offline only costs pay.
- A founder **ballast** of 60,000 SILT nominates 7 independent operators at genesis. It earns
  nothing, and its weight fades to zero over 24 months.
- Everything is in genesis. Sudo (the 2-of-3 steward multisig) ends at v2 block 2,592,000
  (about 90 days). After that nobody can change the runtime.
- **It cannot ship safely by Dec 16** (section 11). The recommended path: let the v47
  fallback run past block 400,000 and start v2 with NPoS in genesis once it passes a
  multi-node long run, probably in early January.

## 2. Options compared

| | (i) Phase-3 engine + new election pallet | (ii) Port v1 staking | (iii) Stock `pallet-staking` + `pallet-session` |
|---|---|---|---|
| What it is | Keep Silt slots and Silt finality. Swap the random seat draw for a daily elected, stake-weighted validator set. New `pallet-silt-staking` using `sp-npos-elections`. | Bring v1's `substrate/runtime/src/staking.rs` (630 lines) into the fork | Use Parity's staking (about 23,000 lines), session, offences and election-provider pallets |
| Post-quantum keys | Already works: own seat keystore, ML-DSA-65 seals and votes | v1 uses ML-DSA-65, but in a different runtime model; it would be rewritten anyway | Breaks. Session keys are app-crypto; the keystore can't hold ML-DSA keys (PHASE3.md section 0). GRANDPA/BABE key types are fixed to ed25519/sr25519 |
| Fit with the rules | Direct. Rewards, ramp, inflow cap, ballast and weight cap are our code | Unsafe as written: 32-block unbonding, instant exit, double-signing only suspends, no slashing | Poor. Era points pay each validator equally (not pro rata to stake). No ramp, inflow cap or ballast. Root-only `force_*` calls assume governance forever. Upstream is moving staking to `staking-async` |
| Reuse | High: phase 3 (8,000+ lines, tested on 6 nodes) and the weighted voter set already built on `silt/safeguard-seat` | Ideas only | Election library only |
| Effort | About 8 to 10 build days plus testing (section 11) | Similar to (i), plus fixing every safety gap, with less reuse | Largest. It needs a patched polkadot-sdk for PQ keys (upstream's unmerged `unarbossix/*pq-consensus-keys` branches patch about 21,000 lines for Aura/GRANDPA alone, and do not cover session or staking) |
| No upgrades after day 90 | Good: small code we fully understand, all rules are pure functions of height | Fair | Bad: a large surface we did not write and can never patch |

**Recommendation: (i).** It reuses the engine that already passed the six-node tests, and it
keeps every new rule in code we write and test ourselves. That matters most because the chain
can't be upgraded after day 90. `sp-npos-elections` is a small, pure Apache-2.0 library with no
key or session assumptions. It is already pinned in the workspace (`Cargo.toml`, polkadot-sdk rev
`cacb431`), and its source is in the cargo git cache, so nothing new has to be downloaded.

**Phragmén variant: sequential Phragmén plus balancing**, not PhragMMS. Both are in the library
and both are deterministic. PhragMMS has slightly better guarantees but runs balancing inside
every round, which costs about N times more. The election runs on chain at a fixed time with
no fallback after day 90, so the cheaper one with a known cost is safer. Polkadot's own
solution miners use sequential Phragmén plus balancing. The build benchmarks both at full size;
PhragMMS is used only if it fits comfortably (section 3.3).

## 3. How it works

Times assume 3-second slots. Sessions and eras count slots (like phase-3 epochs), so empty
slots don't stretch them.

### 3.1 Roles and bonding

- **Bond.** Lock SILT in a staking ledger. The SILT stays in the account as a hold.
- **Validate.** A ledger with at least **100 SILT** self-bond, a registered ML-DSA-65 validator
  key (proof of possession, as `bond_seat` had) and a commission (0 to 100%) can ask to be
  elected. The key is a hot key on the node; the account key stays cold.
- **Nominate.** A ledger with at least **1 SILT** names **1 to 16** validator candidates.
- A ledger validates or nominates, not both.
- **Unbond.** Takes **28 days** (28 eras). Unbonding SILT stops earning and stops counting for
  weight at once, but it can be slashed until it is released. **No instant exit.**
- **Rebond** of unbonding SILT is allowed. It counts as new stake: it goes back through the
  inflow queue and the ramp (3.4).
- **Chill** stops validating or nominating without unbonding.

### 3.2 Sessions and eras

| Unit | Length | What happens |
|---|---|---|
| Slot | 3 s | One leader may make a block |
| Checkpoint | 200 blocks (10 min) | A finality certificate is noted on chain (phase 3 `note_finality`, interval lowered from 400) |
| Session | 1,200 slots (1 h) | Rewards are computed; offline validators can be removed |
| Era | 24 sessions = 28,800 slots (24 h) | Election; ramp, inflow and ballast steps |

### 3.3 The election (once per era)

- **Snapshot:** every candidate (at most 1,000, ranked by self-bond plus nominations) and the
  **10,000 nominators with the most counted weight** (ties by account). Each voter's budget
  is its **counted weight** (3.4), not its raw bond. The snapshot is taken in pages over the
  last blocks of the era, so no one block reads everything.
- **Run:** sequential Phragmén for `N` seats, then 10 balancing rounds, on chain at the first
  block of the era. It is deterministic, so no randomness is needed.
- **Size:** `N = min(100, 7 + floor(era / 3))`. Day 0 has 7 validators, and the set grows by
  one every 3 days to 100 at about day 279. If there are fewer valid candidates, all of them
  are elected. The schedule is hard-coded because nothing can change it after day 90.
- **Change limit:** at most `ceil(N_prev / 6)` **new** validators per election (7 → 2, 100 →
  17). If Phragmén picks more, the newcomers with the most backing win the open places, and
  the rest are filled by the incumbents with the most backing. Phragmén then runs once more
  over exactly that set to compute fair backing. Removals for slashing or chilling are on top
  of the limit.
  - Why: an attacker who gathers stake quietly can't swap in a whole set in one day. A sixth
    per day keeps every new set overlapping more than two-thirds of the old one.
- **Cost:** 10,000 voters × 16 targets is 160,000 edges. Sequential Phragmén for 100 seats is
  about 16 million edge steps. The build must benchmark the full size in wasm. If it uses more
  than 40% of a block (1 s of the 2.5 s limit), lower the snapshot limits before genesis. They
  can't be changed later.
- The new set takes effect through a phase-3 **standard change**: the current set finalizes
  the change block, then the new set starts voting from it.

### 3.4 Counted weight: ramp and inflow cap

Rewards follow bonded stake. **Vote weight** (election budget and finality weight) follows
**counted weight**, which grows slowly.

1. **Queue.** New stake (bond, bond-extra, rebond, payouts restaked) first waits in an entry
   queue.
2. **Inflow cap.** At each era start the chain admits
   `A = min(queued, max(5% of all counted weight, 100 SILT))`. Every queued entry gets the
   same fraction, `A / queued`. It is pro rata, so there is no first-come race and no reason to
   split or spam entries.
3. **Ramp.** Admitted stake counts `amount × min(1, eras_since_admission / 28)`, so it reaches
   full weight after 28 days.

Stake that is unbonded leaves counted weight at once. Changing targets keeps counted weight:
weight belongs to the stake, not to whom it backs.

Why both: the ramp means fresh stake can't vote at full strength straight away. The inflow cap
means even a very rich newcomer can only add about 5% a day. To get a third of all weight, an
attacker needs weeks of steady, visible inflow while every honest staker sees it coming.

### 3.5 Finality weight

- After the election, each elected validator `i` has support `s_i` (its share of voters'
  counted weight, from Phragmén). The ballast part is spread equally over its elected targets
  (3.8).
- **Weight cap:** with `N ≥ 7`, find the level `c` with `c = 15% × Σ min(s_j, c)` and set
  `w_i = min(s_i, c)` (water-filling, computed exactly with a sort). No validator is above 15%
  of the total. With `N < 7` the cap can't be met, so all weights are equal.
- **Threshold:** GRANDPA's weighted rule. With total `W`, a block is final with signed
  precommits worth `W − floor((W − 1) / 3)`, which is more than two-thirds.
- Weights are counted in grains (u64; the 21M supply fits easily). The committee root in the
  header covers `(validator, key_gen, weight)`.
- **Why the cap:** it is what makes the two safety promises hold whatever the stake looks like.
  - *No single key can finalize:* one validator holds at most 15% < 66.7%.
  - *2 of 7 offline does not stop finality:* two validators hold at most 30%, so the rest hold
    at least 70% > 66.7%.
- Weight above the cap is not lost to the staker: it still earns rewards (3.6). It just doesn't
  add votes. Splitting a capped validator into two is allowed and is the intended fix (3.10).
- **Block production** stays one leader per slot, drawn evenly from the elected set (phase 3
  leader rule, with the elected set instead of the eligible seats). Leading pays nothing extra,
  because fees go to the stakers' pot, so an equal chance is fine.

### 3.6 Rewards

- **Pot:** each block's 0.25 SILT subsidy plus every fee and tip (phase-3 `RewardSink`; fees
  are still not burned). That is 300 SILT per full session, about 7,200 a day.
- **Gate:** a validator **passes** a session if it signed at least half of the checkpoints noted
  in that session (rounded up; usually 3 of 6). The signers of each noted certificate are
  already recorded on chain. If no checkpoint was noted (a stall), nobody passes and the pot
  rolls into the next session. Nothing is lost and nobody is punished.
- **Who earns:** each staker's stake is attributed to its targets equally: a nominator with
  bond `b` and `k` targets attributes `b / k` to each. A validator's self-bond is attributed to
  itself. `A_i` is everything attributed to validator `i`.
- **Rate:** `r = pot / Σ A_i`, summed over elected validators that passed, with ballast
  excluded. Every attributed grain behind a passing validator earns `r`. Attribution to a
  target that wasn't elected, or didn't pass, earns nothing that session.
- **Commission:** validator `i` keeps `commission_i` of what its nominators' attribution earns.
  A commission change takes effect at the next era.
- **No equal wage.** See 3.10.
- **Starts at once:** attribution follows the bond, not counted weight. New stake earns from
  the next session start, even while queued or ramping.
- **Mechanics:** each session adds `r × (1 − commission)` to a per-validator accumulator
  (`O(validators)` work). A ledger's earnings are settled from the accumulators whenever it
  changes, or by a permissionless `payout(account)` call. Payee is "restake" (default; the
  restaked SILT enters the queue) or "free".
- **Invariant (tested):** minted + fees = paid + pot balance + unsettled accruals, every block.

### 3.7 Slashing and offline rules

**Double-signing** (two blocks for one slot, or two different votes in one round; phase-3
proofs, unchanged):

- **Fraction:** `f = min(1, max(1%, (3w)²))`, where `w` is the total finality weight share of
  every validator caught double-signing in the same era. One validator at 15% loses 20%. Two
  at 30% lose 81%. A third or more of the weight loses everything. If more offenders are
  reported later in the era, everyone's fraction rises to the new value, and only the
  difference is taken.
  - Why squared and scaled by co-offenders: a lone mistake (a restored backup that signs again)
    costs a little. A coordinated attack, which needs a third of the weight, costs everything.
    It is Polkadot's formula, using weight instead of validator count so that splitting into
    many validators can't lower it.
- **Who pays:** the validator loses `f` of its whole self-bond, unbonding included. Each
  nominator loses `f × (share of its counted weight the election assigned to that validator) ×
  its whole bond`. If it had no counted weight yet, the share is `1 / k`. The ballast is slashed
  like any nominator.
- **Evidence** is accepted for **28 eras**, the same as unbonding, so nobody can double-sign and
  leave before the proof lands. The chain keeps 28 eras of set history and every key forever.
- The offender's keys are banned. It is removed from the set at the next session start
  (removal-only change, 3.9) and must `validate` again with a new key.
- Slashed SILT is **burned**, so nobody profits from a slash. There is no reporter reward
  (phase 3, 6.3).
- Applied at once. There is no deferral and no cancel, because there is no governance after
  day 90.

**Offline** (no principal slash):

- A validator that fails the gate loses that session's pay, and so do its nominators for the
  stake attributed to it.
- After failing **6 sessions in a row** (sessions with no checkpoints don't count), it is
  **chilled**: removed at the next session start and out of later elections until it calls
  `validate` again.
- Phase 3's missed-slot rule stays: a validator that misses 3 led slots in a row stops leading
  until it checks in again. It keeps voting.

### 3.8 The founder ballast

It replaces the 450-vote safeguard seat.

| Rule | Value |
|---|---|
| Amount | 60,000 SILT, bonded from the founder account at genesis |
| Targets | 7 independent operators, named in the genesis params. Not founder-controlled; the list is published |
| Split | Its counted weight is spread equally over its elected targets |
| Counted weight | `60,000 × max(0, 730 − era) / 730` SILT: linear to zero over 730 eras (24 months, 21,024,000 slots), about 82 SILT less each day. Hard-coded |
| Ramp, inflow cap | Exempt at genesis. It is genesis stake and only shrinks |
| Rewards | None. It is left out of `Σ A_i`, so its would-be share goes to everyone else |
| Slashing | Like any nominator |
| Unbonding | Locked until era 730. After that the founder may unbond it normally (28 days) |
| Retargeting | Only by the steward multisig (2 of 3), below |

**Steward retargeting:** one call, origin = the steward multisig account, checked by its own rule
(not sudo).

- It announces one swap (one old target → one new target). The swap takes effect **7 eras later**.
- Only one swap can be pending at a time, so there is at most one change a week.
- The announcement can be cancelled.
- A swap that would take effect at or after block 2,592,000 is refused. After day 90 the
  targets are frozen.
- It can't change the amount, the decay, the lock or anything else.

**Why a ballast:** at the switch almost no SILT is staked. All of v2's supply is 100,000 SILT,
and most of it was mined by the founder. Without a ballast, a few thousand SILT of attacker
stake could hold a third of the weight on day one. The ballast puts the founder's scarce
resource behind independent operators instead of behind one founder key. So, unlike the
safeguard seat, **no single key, the founder's included, can finalize**, and losing one node
doesn't stop finality. It fades out on a fixed schedule, so nobody has to trust the founder to
give it up.

**Why it earns nothing:** it protects the chain; it must not pay the founder more than anyone.

Trust assumption to publish: while the ballast is large, the 7 operators it backs hold most of
the weight. Any 5 of them together could finalize a valid history of their choice, and any 3
could stall finality. As the ballast fades and other stake grows, this weakens to the normal
"a third of the stake" rule. Before day 90 the stewards can move one target a week, with a
week's public notice.

### 3.9 Set changes, stalls and the emergency election

- **Daily:** the election's standard change (3.3).
- **Removal-only changes** at session starts: slashed or chilled validators drop out, nobody is
  added. The current set must finalize it, which works while less than a third of the weight is
  missing.
- **Emergency election:** if no checkpoint has been noted for **57,600 slots (48 h)**, the
  runtime itself (no key) schedules a **forced change** (phase 3, 5.3, 10-block delay). The new
  set is the current set minus every validator that neither authored a block nor sent a signed
  check-in in the last **4,800 slots (4 h)**. Weights are recomputed with the cap.
  - It only happens if the validators kept hold **more than half** of the stalled set's weight.
    If they don't, the chain waits and checks again each session.
  - At most once per 48 h of continued stall.
  - Why more than half: an automatic rule with no key must not let both sides of a network
    split each declare a new set. Honest validators are on one side or the other, so only one
    side can hold more than half. The limit: validators that are actually malicious and
    produce blocks on both sides of a two-day split could still split finality. That is the
    price of having no emergency key. Phase 3's emergency key and the safeguard seat's revoke
    power are both removed.

### 3.10 Why splitting gains nothing

Lee's rule: rewards and voting power are proportional to stake, so many accounts gain nothing.

- **Rewards** are `r × attributed stake`, linear in grains. Splitting one bond into ten
  accounts with the same targets attributes the same total and earns the same total.
- **Counted weight** (ramp, inflow fraction, ballast) is linear in stake, and the inflow queue
  is pro rata. Splitting changes nothing. The minimum bond (1 SILT) and the snapshot
  (10,000 largest) can only make many tiny accounts *worse*, never better.
- **Finality weight** is Phragmén support, linear in voter weight, then capped at 15%. The cap
  can only lower a validator's votes below its stake, never raise them. Splitting a capped
  validator gets at most back to proportional. It never gives more than proportional.
- **Slashing** uses the weight share `w`, not the validator count, so many small validators
  don't make a coordinated slash smaller.
- **Leader slots** are equal per validator but pay nothing (fees go to the pot), so more
  validators doesn't mean more money.
- **An equal per-validator wage would break this.** Someone running `k` validators would get
  `k` wages for the same stake, so splitting would pay. The places are limited (`N`), but a
  big holder could still win extra places with stake it already has. The wage is therefore
  **zero**, and operators are paid by **commission**, which is a share of their nominators'
  stake rewards, so it is linear in stake too. A wage could only be made harmless by keeping it
  well below what the 100 SILT minimum self-bond would earn anyway. Then it adds almost
  nothing, so it is left out.

## 4. Parameters (mainnet)

| Name | Value | Kind |
|---|---|---|
| Slot | 3,000 ms | constant |
| Session | 1,200 slots (1 h) | constant |
| Era (election cadence) | 24 sessions = 28,800 slots (24 h) | constant |
| Checkpoint (certificate note interval) | 200 blocks | constant |
| Finality round period | 30 s (phase 3) | constant |
| Validators `N` | `min(100, 7 + floor(era / 3))` | pure function of era |
| New validators per election | at most `ceil(N_prev / 6)`, plus removals | constant rule |
| Min validator self-bond | 100 SILT | constant |
| Min nominator bond | 1 SILT | constant |
| Targets per nominator | 1 to 16 | constant |
| Election snapshot | 10,000 nominators by counted weight; 1,000 candidates | constant (benchmark-checked, 3.3) |
| Election | sequential Phragmén + 10 balancing rounds (`sp-npos-elections`) | — |
| Weight cap | 15% of total per validator (equal weights if `N < 7`) | constant |
| Finality threshold | `W − floor((W − 1) / 3)` of weight | GRANDPA rule |
| Unbonding | 28 eras (806,400 slots) | constant |
| Weight ramp | linear over 28 eras | constant |
| Inflow cap | `max(5% of counted weight, 100 SILT)` per era, pro rata | constant |
| Reward pot | 0.25 SILT per block + all fees and tips | halving schedule (unchanged) |
| Reward gate | signed ≥ half of the session's checkpoints (rounded up) | constant |
| Validator wage | 0 | — |
| Commission | 0–100%, takes effect next era | per validator |
| Slash fraction | `min(1, max(1%, (3w)²))`, `w` = co-offenders' weight share in the era | constant |
| Evidence window | 28 eras | constant |
| Chill | 6 failed sessions in a row | constant |
| Missed led slots | 3 in a row → stop leading until check-in (phase 3) | constant |
| Emergency election | 57,600 slots (48 h) without a checkpoint; keep validators seen in 4,800 slots (4 h); needs > 1/2 of weight | constant |
| Forced change delay | 10 blocks (phase 3) | constant |
| Ballast | 60,000 SILT, 7 targets, linear to 0 over 730 eras, locked until era 730, earns nothing | genesis + constants |
| Steward ballast swap | 2 of 3, one swap, 7 eras' notice, none from block 2,592,000 | constant |
| Sudo end | v2 block 2,592,000 | constant (runtime hook) |

All of these are constants or genesis values. **There are no setter calls.** Test chains
(`dev`, `local`, `silt-local-fast`, `silt-local-long`) shrink session, era, unbonding, ramp
and ballast decay by the same factor, so a day's rules run in minutes.

## 5. Genesis, the one upgrade, and sudo

**In genesis (everything):** the staking pallet with all rules above; founding ledgers (section
6); the ballast and its 7 targets; the 7 genesis validators with keys, self-bonds and
commissions; set 0 = those 7 with capped weights; the steward multisig account; the
`SudoRemovalBlock` hook (V2-MIGRATION.md section 14 to-do). Every schedule (validator count,
ballast decay, steward end, sudo end) is a pure function of the slot or block number. No
upgrade is needed for any of it to happen.

**The one upgrade before day 90** is a reserve for fixes found in the first weeks, not a
planned step. NPoS must not depend on it. A runtime upgrade can't change the node, so anything
the node must do (weighted voting, set changes, the journal fix) ships in the launch binary.

**What sudo can touch until block 2,592,000:** sudo is the 2-of-3 steward multisig. Its real
power is `set_code`, a full runtime upgrade, which is public and could change anything. Short
of that, the staking pallet has **no Root calls**: no force-era, no force-unstake, no slash
cancel, no parameter setters. Sudo can't move the ballast, change its decay, slash or unslash
anyone, or move stake. The steward ballast swap is a separate rule that ends at the same block.

**After block 2,592,000:** the runtime clears the sudo key itself (and cancels Root schedules
and exits safe mode, as the V2-MIGRATION.md to-do says). No runtime upgrade is possible ever
again. Anything not in by then needs a hard fork.

## 6. Migration from v1

**What exists:** from block 300,000, v1 accounts can bond 10 SILT with `BondScpParticipation`
(`ScpBondedAt` records the height). The v2-migration branch exports every bond and verifies
**seat-key declarations** (an ML-DSA-65 key with proof of possession, signed by the old
account). It turns each bond into a founding seat with `import_founding_seat`. The public
founding-seat grant programme pays people 11 SILT to do this.

**Decision:**

1. **Every v1 bond becomes a v2 nominator ledger** of the same 10 SILT, owned by the same
   account. By default it nominates the 7 genesis validators. The owner can change targets,
   bond more, validate or unbond (28 days) from block 1.
   - Its counted weight is full from genesis: no queue, no ramp. These bonds were locked for
     days on the old chain, are a known and bounded list, and hold at most a few thousand SILT,
     so they can't be used for a takeover. That mirrors phase 3, where founding seats skipped
     probation.
   - Why a nominator and not a validator candidate: 10 SILT is below the 100 SILT minimum, and
     most bonders won't win one of 7 places anyway. As nominators they **earn from block 1**,
     which is what the grant page promised. They also secure the chain, which is the point of
     a bond.
   - Why not plain unbonded SILT: that would quietly drop the commitment the bonder made, and
     it would earn nothing.
2. **A declared seat key carries over as that account's registered validator key.** The
   declaration format and its proof of possession are unchanged. If the owner later bonds 100
   SILT and calls `validate`, it can be elected without registering a key again.
3. **The 7 genesis validators** come from bonders who declared a key and run nodes. They are
   chosen by Lee and named in params as the ballast targets. Each needs a 100 SILT self-bond. A
   new declaration field `self_bond` (format `silt-v2-seat-key-declaration/2`, signed by the old
   account like the rest) moves that much of the account's own balance into the bond at
   genesis. The genesis builder refuses a genesis validator with less than 100 SILT.
4. **"Permanent" ends.** v1 bonds were permanent. Under NPoS every bond can unbond in 28 days.
   This is a promise change, so the docs must say it.

**What changes in the v2-migration code** (`silt/migration/`, read-only from here):

- `export.py`: no change. It already exports bonds and voting keys.
- `genesis.py`:
  - `seats.foundingSeats` / `initialSeats` → `siltStaking.foundingLedgers`
    `[{owner, bond, targets}]`.
  - Add `siltStaking.validators` `[{owner, key, self_bond, commission}]` and
    `siltStaking.ballast {account, amount, targets}`.
  - Add the steward account.
  - Drop `emergencyKey`, the seat parameters and the `FoundingDeadline` fast path.
  - Check that the founder balance covers 60,000 SILT plus the existential deposit.
  - Dust still goes to the reward pot (renamed pot account).
- `params.json`: `seats` → `staking` (genesis validators, ballast targets, steward multisig).
  Mainnet still accepts keys only from declarations.
- Declarations: accept format `/2` with `self_bond`. Format `/1` stays valid (key only).
- `verify_v2.py`: check ledgers, ballast, validator set, weights and the cap instead of seats.
- Pallet: `pallet_silt_seats::import_founding_seat` is replaced by the staking pallet's genesis
  build.

## 7. What happens to the existing code

| Code | Fate |
|---|---|
| `pallets/seats`: slot leader, pre-digest and seal checks, key registry and rotation with proof of possession, check-ins (now heartbeats), `note_finality` certificates and participation, equivocation proofs, standard and forced set changes, `SiltConsensusApi` | **Kept**, reworked: the leader is drawn from the elected set; certificates are checked by weight; participation is recorded per checkpoint for the gate; an equivocation becomes an offence report to the staking pallet instead of burning 10 SILT. User-facing word "seat" → "validator"; the crate name can stay to avoid churn |
| `pallets/seats`: `bond_seat` (10 SILT hold), probation, ready queue, admission cap, random committee draw, equal-share rewards and payout, emergency key redraw, founding seats and `FoundingDeadline` | **Removed** (call indices retired with `// Silt:` markers) |
| `client/silt-finality`, `node/src/consensus/silt_slots.rs`, `primitives/silt-consensus`, seat keystore and CLI | **Kept.** Add the weighted voter set, weighted catch-up, commit and justification checks from `silt/safeguard-seat` commit `53af18398` (already tested on 3 nodes). Fix the fresh-database finding (below) |
| New `pallets/staking` (`pallet-silt-staking`) | **New**: ledgers, nominations, queue and ramp, election, weight cap, rewards, slashing, ballast, steward swap, emergency election |
| Safeguard seat (`silt/SAFEGUARD-SEATS.md` and commits `1550b8841`..`afdf4a5b1` here, `53af18398`..`1f6c2b2d2` on `silt/safeguard-seat`) | **Superseded.** The 450-vote seat, the 2-of-3 revoke-and-replace and `SafeguardReduced` are dropped. Keep only the weighted-finality code. The gossip fix in `416c469c8` is a phase-3 long-run fix and stays |
| Phase 3 emergency key | **Removed**, replaced by the automatic emergency election (3.9) |
| `silt/PHASE3.md`, `silt/SAFEGUARD-SEATS.md` | Kept as history with a "superseded by NPOS.md" note |
| `silt/localnet` (6-node harness, partitions, checks) | **Kept**, extended with the tests in 11.1 |
| v1 `staking.rs` | Ideas only, not code |

**Must fix before NPoS launches (found in the safeguard test, `silt/localnet/safeguard/RESULTS.md`):**
a node restarted on an **empty database during a stall** lost its vote journal, voted again
in old rounds and was slashed for equivocation. Under NPoS that would slash its nominators too.
Fix: a voter with no journal entry for the current set doesn't vote until the next set, or
until it has seen a completed round that started after it did. Test it.

## 8. Size budget (100 validators, worst case)

| Item | Per day |
|---|---|
| Seals: 28,800 × 3,335 B | 96 MB |
| Checkpoints: 144 × up to 100 precommits × 3,349 B | 48 MB |
| Justifications kept by nodes | about 12 MB |
| Check-ins (only when needed) | small |
| **Stored** | **about 0.16 GB/day** (budget 0.6) |
| Vote gossip per validator node, 30 s rounds: 2,880 × 100 × 2 × 3,370 B | about 1.9 GB/day, not stored |

With 7 validators, all of this is far smaller.

## 9. Documentation that must change

Do not edit these from this branch. They are listed so the docs session can do it once Lee
approves. Everything below describes seats, the 150-seat committee, equal shares, permanent
10 SILT bonds, the safeguard seat or the emergency key.

**This fork (`silt-npos`):**
- `silt/DESIGN.md`: "Consensus", "Founding seats" and the safeguard references (draft section
  added here), and "Tokens" ("SILT emission pays only for … the finality committee" → stakers).
- `silt/PHASE3.md`, `silt/SAFEGUARD-SEATS.md`: superseded notes.
- `pallets/seats/README.md`, `client/silt-finality/README.md`.
- `silt/V2-LAUNCH.md` (in `silt-subtensor`, untracked): status table, dates, decisions 3.
- `silt/V2-MIGRATION.md` (on `silt/v2-migration`): sections 4, 8, 9, 13 (seats → ledgers).
- `silt/migration/rehearsal-accounts.md`: dress-rehearsal check 3 ("seat Active" → nominator
  ledger and, for one account, an elected validator).

**Lee's main repo (`project-silt/silt`, `origin/main` at `0b6d05e`):**
- `docs/founding-seat-grants.md` (+ `docs/site/founding-seat-grants.html`). **Urgent:** the
  grant window opens Dec 15 and the page promises equal shares, permanent seats and running a
  node.
- `docs/silt-consensus.md` (+ html): rewrite (seats, committee, safeguard, emergency, rewards).
- `docs/security.md`: trust assumptions (ballast operators, no single key, emergency election,
  slashing).
- `GOVERNANCE.md` (+ `docs/site/governance.html`): founder powers table (steward swap,
  no safeguard, no emergency key).
- `docs/tokenomics.md`: who earns new SILT (stakers pro rata, not seats equally).
- `docs/roadmap.md`, `ROADMAP.md`, `README.md`, `OVERVIEW.md`, `docs/README.md`.
- `docs/join.md` (bonding a founding seat → bond and nominate), `docs/launch.md`,
  `docs/network.md`.
- `docs/exchange-integration.md` (finality row: committee of 150 / 450-vote safeguard; fees
  row).
- `docs/subnet-guide.md` (chain miner or seat row), `docs/browser-wallet.md` ("Silt v2 has no
  nominations or elections and uses seats", now false), `docs/siltcli.md` (line about v2
  replacing nominations with seats), `docs/review.md`, `docs/alpha-markets.md` (check),
  `docs/developers.md` (check).
- `docs/llms.txt` and `docs/site/llms.txt`, `docs/site/search-index.js`, and `docs/build_site.py`
  (titles and nav), then rebuild `docs/site/*.html`.
- `substrate/clients/SILTCLI.md`, `substrate/clients/RELEASE-STEWARDS.md`.

**Other repos:**
- `project-silt/project-silt.github.io` (siltnetwork.org, "Pages PR #14"): the consensus,
  security, governance and founding-seat pages and llms.txt published Dec 9. No local
  checkout was found; check it there.
- `project-silt/siltapp` (siltapp.io, local `../siltapp`): `index.html` ("permanently bond 10
  SILT for a seat", "101 of 150 seats", "Founding seats and the bridge"), `chain/milestones.mjs`
  (block 300,000 text), `chain/v2.mjs` (reads `Seats::EligibleCount`; must read the validator
  set).
- `silt-subtensor-cli` (`silt/siltcli-v2`): `seat` commands → `stake bond/nominate/validate/
  unbond/payout`; `seat declare` gains `--self-bond`.
- `silt-wallet-v2`: staking screens (nominate, unbond, rewards).

## 10. Open points for the build (not decisions for Lee)

- Benchmark the election at full size (3.3) before fixing the snapshot limits.
- Fixed-point details of the reward accumulator (u128, scale 10^18) and rounding (dust stays
  in the pot).
- Exact pagination of the snapshot.

## 11. Can it ship by Dec 16?

**No.** Not built and tested to the standard this chain needs, when nothing can be fixed after
day 90.

The plan (V2-LAUNCH.md) is a Dec 14 dress rehearsal, go/no-go on Dec 15, and v2 genesis right
after block 400,000 (around Dec 19). Today is Dec 9. Phase 3 took two full days of build plus a
six-node test campaign that is still finishing its 24-hour run. NPoS adds a new pallet the
size of the seats pallet and changes finality's weighting.

### 11.1 Work list

| # | Work | Estimate |
|---|---|---|
| 1 | `pallet-silt-staking`: ledgers, bond/unbond/rebond/chill, nominate, validate, commission, payee, queue and ramp, ballast, steward swap; unit tests | 2.5 days |
| 2 | Election: paged snapshot, sequential Phragmén + balancing, change limit, size schedule, weight cap; wasm benchmark at full size | 1 day |
| 3 | Rewards: pot, gate from checkpoint signers, accumulators, payout, conservation proptest | 1 day |
| 4 | Slashing: offences from seats, co-offender fraction and top-up, nominators, unbonding chunks, 28-era history, key bans, removal-only changes | 1 day |
| 5 | Seats rework: elected-set leader, weighted certificates, per-checkpoint participation, emergency election, remove seat economics; runtime wiring and APIs | 1 day |
| 6 | Finality client: port weighted voter set from `53af18398`, fresh-database journal fix | 0.5 day |
| 7 | Node, RPC, chain specs (dev, local, fast, long with scaled timings) | 0.5 day |
| 8 | Migration tools: founding ledgers, declaration `/2`, ballast, validators, `verify_v2.py`; rerun the account test | 1 day |
| 9 | siltcli-v2 and wallet staking commands | 1 to 2 days (parallel) |
| 10 | Six-node tests: phase-3 T1–T9 again, plus: change limit; inflow cap and ramp; double-sign slashing validator and nominators with co-offender scaling; offline gate and chill; 2 of 7 offline keeps finalizing; 3 of 7 offline stalls, then emergency election; ballast decay and steward swap on the fast chain; unbond and slash during unbonding; sudo end | 2 days elapsed |
| 11 | 24-hour long run, then the dress rehearsal | 2 days elapsed |
| 12 | Docs and site (section 9) | 1 day (parallel) |

Total: about **8 to 10 build days**, then **4 days of testing elapsed**. Only one cargo
container can run at a time on this Mac (memory). The six-node network and a long run can't
share it with a build. **Best case:** code complete around Dec 17, tests Dec 18 to 20, long run
and rehearsal Dec 21 to 23. **Realistic, with the fixes testing always finds:** early January.

### 11.2 Paths

**A. Recommended: start v2 later, with NPoS in genesis.**
- Let the v47 fallback run past block 400,000. It is already the planned no-go path:
  founder-only finality, no new SILT, nothing for operators to do (V2-LAUNCH.md, "Fallback").
- Build NPoS, pass the six-node tests and a 24-hour long run, rehearse, then switch at a chosen
  height. The migration tools already work for any height.
- The 90-day clock starts at v2 genesis, so the full sudo window stays available as a reserve.
- Costs: the subsidy pauses during the gap. Those heights simply mint nothing, and the schedule
  resumes from the switch height. Subnets and the order book wait. The public "v2 at 400,001"
  dates move.
- Why it is safest: the chain launches with the consensus it will keep forever. There is no
  consensus migration under a deadline that can't be missed.

**B. Possible, not recommended: launch Dec 19 on the phase-3 engine with a fixed set, add
NPoS by the one upgrade.**
- Genesis would have a fixed, weighted set (the 7 operators plus ballast weights), with open
  seat bonding switched off. That is itself new code needing its own long run before Dec 15.
- Then, before day 90, one runtime upgrade adds the whole staking pallet, migrates seats to
  ledgers and changes how the set is chosen. The node code for weighted, elected sets must
  already be in the Dec 19 binary, or a second node release is needed.
- Risks:
  - a large consensus change on a live chain, with a hard stop at day 90 (if it misbehaves
    after that, only a hard fork helps);
  - two economic models in 3 months for founding bonders;
  - founding bonders migrated twice;
  - the upgrade would use up the only reserve for fixes.

**C. Rejected: launch the seat design as built and convert later.** It is the opposite of
Lee's Dec 9 direction, and it would publicly promise permanent equal-share seats that NPoS then
takes away.

## 12. Decisions for Lee

1. **Timing.** Path A (v47 fallback past 400,000, v2 with NPoS in genesis, probably early
   January), or path B?
2. **Founding seat grants.** The page goes live for Dec 15 and promises equal shares, permanent
   seats and running a node. Under NPoS a grantee's 10 SILT becomes a nominator ledger earning
   pro rata. Options:
   - keep the grants as "your first stake";
   - stop them;
   - redirect the money to fund the 7 genesis operators' 100 SILT self-bonds.
3. **The 7 ballast operators**, and confirmation that the founder account will hold at least
   60,000 SILT (60% of the 100,000 supply) plus fees at the switch.
4. **Operator pay:** commission only, with no equal wage (recommended, 3.10)?
5. **Slashed SILT:** burned (recommended), or added to the reward pot?
6. **Emergency election trade-off (3.9):** automatic, with no key, only when the validators kept
   hold more than half the weight. Accept, knowing that malicious validators active on both
   sides of a two-day network split could still split finality?
