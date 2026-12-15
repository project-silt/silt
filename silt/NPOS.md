# Silt v2 consensus: Polkadot's NPoS, starting with one validator

Status: **being built** (Dec 9, 2026, 7 pm decision). Branch `silt/npos`, based on
`silt/phase3-consensus` at `afdf4a5b1`. Local only.

**Lee's decisions (Dec 9, binding):**
- **5:35 pm:** plain Polkadot NPoS that starts with **one validator, Lee's**, and grows through
  ordinary elections. Dropped: founding-seat bonding and the v1 bond import, public
  `seat declare`, the fading ballast, the inflow cap and the safeguard seat. Only balances
  migrate.
- **7 pm:**
  - **v2 launches at block 400,001 (around Dec 19)** with NPoS, subnet registration and
    staker auto-buy live from genesis. (Auto-buy was removed on Dec 10, section 8.)
  - The staking model follows Polkadot's 2026 reforms as Lee states them (section 2A):
    nominators are not slashable and unstake instantly; validators stay slashable.
  - `set_validator_count` stays with the stewards until day 90.
  - Transaction fees are paid in SILT only.

**Lee's decisions (Dec 10):**
1. **Chain specs (A8):** `silt-testnet` and `silt-mainnet-v2` are built in this branch with
   the balance migration (5.6). Lee's validator is backed by **exactly 1,000 SILT** at genesis:
   the minimum, with no extra backing. Its session key is a placeholder in the mainnet params
   until Lee gives the public key; nobody touches key folders. The testnet validator key is
   generated privately, never a public dev key.
2. **Era points:** Polkadot's, unchanged (20 per authored block). No extra points for
   finality: deviation 10 is withdrawn. **Slashed SILT stays burned** (deviation 11).
3. **Standby and watermark (6.3, 6.4):** accepted as designed. Rehearsed on the testnet
   spec (fenced standby and dead-disk first use).
4. **The genesis validator's seat is guaranteed (review P-1, decision 10.1):** Lee's stash
   is always elected, holding one seat with one vote, until that stash itself ends the
   guarantee (`Seats::end_guaranteed_seat`, one-way, works after day 90). It stays slashable.
   Above count 1 the other `count − 1` seats are elected normally. Candidates without session
   keys are never elected, and the engine is never handed an empty set. Deviation 28.

This replaces the seat design (DESIGN.md "Consensus", "Founding seats"), SAFEGUARD-SEATS.md
and the earlier drafts of this file (`0596c24d5`, `ef5fff32d`, `cb1489720`).

Credit: `pallet-staking`, `pallet-session`, `pallet-offences`, `pallet-bags-list`,
`frame-election-provider-support` and `sp-npos-elections` are Parity's polkadot-sdk
(Apache-2.0), at the fork's pinned revision. `pallet-staking` is vendored with a small marked
diff (section 2A.5); the others are used unchanged. The research behind them is the Web3
Foundation's. Block production and finality are phase 3's Silt slots and Silt finality,
modelled on Aura and GRANDPA. The order book follows Stellar's SDEX
(PHASE2.md).

Paths `sdk/…` are in the cargo git checkout `polkadot-sdk-778d4d407c7beeae/cacb431/` (Docker
volume `silt-subtensor-git`).

## 1. Launch plan for Dec 19

Earlier versions of this file answered "can it ship by Dec 16?" with no, and recommended moving
v2. **Lee decided on Dec 9 at 7 pm that the date does not move.** This section is the plan for
that date. Its risks are stated plainly.

**What must be live at genesis:**
- one validator (Lee's) and `ValidatorCount` 1;
- bond, nominate, payout, instant nominator unstake;
- validator slashing with deferral and steward cancel;
- subnet registration;

**Test bar before Dec 19** (multi-validator six-node tests come after launch, target early
January, before Lee raises the count):

| # | Test | Pass when |
|---|---|---|
| 1 | Single-validator chain with staking | Blocks every 3 s and finality. Bond, nominate, `payout_stakers`, instant nominator unstake (funds free in the same block, that era's reward forfeited on the unstaked part), validator slash with deferral, steward `cancel_deferred_slash` before block 2,592,000 (accepted) and after (refused) |
| 2 | Restart | The validator restarts with its database and resumes blocks and finality, with no double-sign |
| 3 | Restart on an empty database | No double vote and no double seal: the signing watermark (6.3) refuses anything at or below what the key already signed |
| 4 | Fenced cold standby | The primary is stopped; the key and watermark move to the standby; the standby produces and finalizes. A deliberate start while the primary still runs is refused by the doppelganger check |
| 5 | Auto-buy | Against a thin and a thick test order book: slices spread over blocks, never above the price cap, unspent SILT carried over, alpha split pro rata and staked by default |

**Results so far (Dec 10, `silt/localnet/npos/`, chain `silt-npos-single`, fast-runtime
binary: 250 ms slots, 5 s sessions, 30 s eras):**
- Test 1: passed live (`staking.py`): Bob bonded 100 SILT and nominated One, was in era 4's
  exposure, `payout_stakers` paid him 2.727 SILT, and `unbond` of 40 SILT freed it in the
  same block with no unlocking chunk. Slashing with deferral, steward cancel before block
  2,592,000 and refusal after are covered in the runtime (`runtime/tests/npos.rs`), not live.
- Test 2: passed. Restart with the database: blocks and finality resumed, no offence.
- Test 3: passed. Restart on an empty database (keys and watermark kept): the watermark
  refused the round it had voted in, the voter moved on, no offence.
- Test 4: passed. Normal handover (key and watermark copied to the standby) produced and
  finalized; restarting the old primary with the key was refused by the doppelganger check.
  Dead-disk handover (only the seed copied): without the flag the key signed nothing; with
  `--first-use-of-key=i-have-fenced-the-primary` the floor was the old primary's last sealed
  slot and set 56 round 3 (the old primary had voted up to round 1), the voter started at
  round 4, finality resumed, no offence.
- Five `docker stop`s exited cleanly (code 0); the Drand stop segfault did not reproduce.
- Test 5 (auto-buy, since removed, section 8): passed in the real runtime (`runtime/tests/autobuy.rs`): Alice's plan
  diverted part of her era-2 payout; the round bought on the real order book over the 7,200-
  block window in hundreds of slices; thick book: all of it at price 1, staked to her
  auto-stake hotkey, asks above the cap untouched, nothing resting for the pot; thin book:
  only the 2 alpha under the cap bought, the rest pending for her next round. Each slice
  holds the order book's 0.01 SILT offer deposit from the pot, so a round's last ~0.01 SILT
  carries over. Fix found: a slice's unfilled remainder rested on the book (OnLimit::Cancel
  refunds only at the crossing limit); the runtime adapter now cancels it. Not run on a node.

**Testnet spec rehearsal (Dec 10, `silt/localnet/testnet/`, chain `silt-testnet`, production
binary: 3 s slots, 30 s rounds; genesis `0x544d0775…afdb` from the 113,430 export):**
- `verify_v2.py`: all 16 checks pass (balances with the stash's 1,000 SILT held by staking,
  issuance = the v1 supply, `SiltMinted`, offset, predecessor, 3 legacy accounts, sudo, bond,
  `Session::Validators`, the engine's one key, `ChillThreshold`). Blocks every 3 s; finality
  from the first round.
- Staking smoke: the test nominator bonded 100 SILT, nominated the validator and unbonded 40
  SILT, free in the same block.
- Fenced standby (6.4 normal path): primary stopped (exit 0), key and watermark copied to the
  standby, which produced and finalized (finalized #18 → #37). Restarting the old primary with
  the key while the standby ran: refused ("Doppelganger: seat 0 signed a block seal this node
  did not make … will never sign"). Its keystore was then wiped and it rejoined keyless.
- Dead-disk first use (6.4): standby fenced (exit 0); a third node got only the seed file.
  Without the flag it refused to seal ("watermark is missing: this key will not sign").
  With `--first-use-of-key=i-have-fenced-the-primary` it listened 65 s, fixed the floor at
  set 0 round 6 (the fenced node had voted up to round 4), voted from round 7, produced
  blocks and finality resumed (finalized #37 → #69). No offence reports.
- Not run live: slashing (a real equivocation is exactly what the watermark refuses; a live
  test needs a test-only build without it). It is covered in the runtime tests.

**Build order:** staking wiring, then tests 1–4, then auto-buy and test 5. Commits start with
`Silt: NPoS-`.

**Machine limits:**
- Release builds and node links wait until the phase-3 long run (`silt-p3-*`) ends, at about
  7 am Dec 10.
- Until then, only checks and pallet tests run, in `silt-npos-target` with `-m 1500m` and one
  job.
- One cargo container at a time, shared with other sessions.

**Risk.** The staking wiring is the critical path:
- vendoring `pallet-staking` with the reform diff;
- session plus the engine;
- `EraPayout`;
- the call filters;
- the signing watermark.

Fee payment in alpha is removed (section 9). Auto-buy is removed (section 8).

**Node flags for operators (lessons from the phase-3 24-hour run, PHASE3.md):**
- Substrate's default trie cache and database cache are 1 GiB each and fill as blocks are
  imported. In 1 GB containers that ended in OOM kills after about 7 hours. Set them
  explicitly, sized to the machine: `--trie-cache-size 67108864 --db-cache 64` for a 1 GB
  container; for the validator on a larger machine, keep their sum well under half its RAM.
- Nodes segfaulted on a normal `docker stop` after the Drand offchain worker crashed (an
  existing Subtensor issue). Test 2 checks whether it reproduces on the single validator. A
  crash on stop cannot corrupt the signing watermark: each update is written to a temporary
  file, fsync'd, renamed into place and the directory fsync'd, all before the signature.

## 2. What is copied from Polkadot

- **Pallets:** classic `pallet-staking` (`sdk/substrate/frame/staking`), not `staking-async`;
  `pallet-session` with `historical` (`sdk/substrate/frame/session`); `pallet-offences`;
  `pallet-bags-list` as the voter list; `frame-election-provider-support` and
  `sp-npos-elections`.
- **Bonding:** stash, `bond`, `bond_extra`, `unbond`, `rebond`, `withdraw_unbonded`. 32
  unlocking chunks. **28-era unbonding for validators**, slashable until withdrawn. Nominators unbond instantly (2A.1).
- **Nominations:** up to **16 targets**. `chill`, `chill_other`, `kick`.
- **Eras:** 6 sessions per era. A session is 4 hours, so an era is 24 hours.
- **Election:** sequential Phragmén. Exposures are paged (512 per page). History depth is 84
  eras.
- **Rewards:** era points (20 per authored block). The era reward is split across validators by
  points. Each validator takes its commission, then the rest goes pro rata to its exposure.
  `payout_stakers` is permissionless.
- **Slashing** (validators only; see 2A for nominators):
  - double-signing slashes `min((3(k−1)/n)², 1)`, where `k` is the number of offenders out of
    `n` validators in the session: Polkadot's current formula (Lee's decision, Dec 10). A lone
    equivocation (`k = 1`) costs nothing; only coordinated equivocation is punished. See 5.3;
  - slashing spans take the maximum, not the sum (Polkadot also slashes nominators by exposure; Silt doesn't, 2A.1);
  - slashed validators are not chilled: the vendored staking ends the slashing span and
    disables the validator within the disabling limit instead (`vendor/pallet-staking/src/slashing.rs`);
  - every slash is deferred **27 eras** so it can be cancelled before it lands;
  - no reporter is paid: equivocation reports are unsigned and name no reporter, so the
    whole slash is burned (decision 3). `SlashRewardFraction` is set but never used.
- **Disabling:** `UpToLimitWithReEnablingDisablingStrategy`. No offline slashing; Polkadot
  removed ImOnline.
- **Finality weight:** equal per validator, as in GRANDPA. The threshold is
  `n − floor((n − 1)/3)`.

Relay-chain values (4 h sessions, 6 per era, 28 and 27 eras, 84 history, 16 nominations, 512
page size) come from the polkadot-fellows runtimes, which are not in this checkout. Westend is
(`sdk/polkadot/runtime/westend/src/lib.rs:733-743`, with test values).

## 2A. Staking model (Lee, Dec 9, 7 pm)

Lee asked for Polkadot's current model after its 2026 reforms (referenda 1890, 1909 and 1910),
as he states it. **Only the rules below are implemented. Nothing else is taken "from" those
referenda.**

**Nothing at rev `cacb431` implements them.** Neither classic `pallet-staking` nor
`pallet-staking-async` has unslashable nominators or instant nominator unbonding. Searches of
`sdk/substrate/frame/staking/src` and `sdk/substrate/frame/staking-async/src` find no such
switch. So classic `pallet-staking` is vendored with the smallest diff (2A.5).

### 2A.1 Nominators

- **Not slashable.** A validator's slash never touches its nominators. In `slashing.rs`, the
  nominator part of `compute_slash` is skipped. Polkadot's protection for nominators stays:
  a slashed validator is chilled, and nominations made before its slash are ignored by the next
  election until the nominator nominates again.
- **Instant unstake.** `unbond` by a stash that is not a validator, and has not been one in the
  last `BondingDuration` eras, releases the SILT at once (`withdraw_unbonded` runs in the same
  call), with no unlocking chunk.
- **Rewards per era, from that era's snapshot.**
  - Payout uses the era's exposure, as in Polkadot.
  - A nominator that unstakes part of its bond during the active era is paid on
    `exposure − unstaked during that era`, at least 0.
  - So unstaking everything mid-era forfeits the whole era's reward, and unstaking part forfeits
    that part. Forfeited SILT stays in the reward pot and is paid in a later era (5.4).

### 2A.2 Validators

- **Own stake stays slashable:** `min((3(k−1)/n)², 1)` (a lone mistake, `k = 1`, costs
  nothing; see 5.3), deferred 27 eras, and cancellable by the
  stewards until v2 block 2,592,000 (then by nobody).
- **Unbonding delay: 28 eras (28 days), Polkadot's.** Not shorter, because:
  - the delay must be longer than the slash deferral (staking enforces
    `SlashDeferDuration < BondingDuration`);
  - the deferral is the stewards' window to cancel a wrong slash, and the time for late
    evidence to arrive;
  - a shorter delay would only help validators leave faster, and validators are operators who
    rarely leave;
  - with nominators free to leave at once, the validator's own stake is the only thing at risk,
    so it must not be able to escape before evidence lands.
- A stash that **was** a validator in the last 28 eras unbonds with the 28-era delay even if it
  has since chilled or switched to nominating. Otherwise a validator could chill and then leave
  instantly as a "nominator". This is a new storage item, `ValidatorUnbondFrom`, set when a
  validator stops validating.
- **Commission:** 0–100%, set by the validator. A validator also earns on its own stake, as in
  Polkadot. `MinCommission` is 0.

### 2A.3 Minimum validator self-stake: 1,000 SILT

**Why 1,000:**
- Nominators can't be slashed, so a validator's own stake is the chain's **whole slashing
  budget** for that validator. Coordinated double-signing must cost real money. A lone
  double-sign (`k = 1`) costs nothing (`min((3·0/n)², 1) = 0`, Lee, Dec 10), because it is
  almost always a botched failover, not an attack. Two validators double-signing in the same
  session in a 4-validator set each lose `(3/4)² × 1,000 ≈ 562 SILT`. A coordinated third
  of the set (`k − 1 ≥ n/3`) loses everything.
- 1,000 SILT is 1% of the supply at the switch (about 100,000). It is a real commitment, but
  still small next to one day's emission (7,200 SILT).
- It also limits spam candidates in the election snapshot.

**The reason against, and why it doesn't win:** today almost nobody but the miners holds SILT.
At block 113,430 there were 3 accounts with a free balance (V2-MIGRATION.md section 12).
Independent validators will have to earn or buy 1,000 SILT first. But the multi-validator set
only opens in January, after a few weeks of 7,200 SILT/day reaching stakers, so this is
acceptable.

**Is the early phase consistent?** Lee self-stakes only the minimum, and there is one
validator.
- **Who earns:** all era points go to Lee's validator, so the whole era reward (about
  7,200 SILT plus fees) goes to its exposure. Lee takes his commission, then the rest is split
  pro rata between his 1,000 SILT and every nominator.
- **Who can nominate:** any account with at least `MinNominatorBond` (1 SILT) and the
  existential deposit. The voter snapshot holds 22,500 voters; exposure pages hold 512 each and
  are paid page by page; there are only a handful of holders. Nothing overflows.
- **What it means:** nominators can't be slashed and can leave at once, so nominating is close
  to risk-free income. Holders are expected to nominate. Early inflation is very high (7,200 a
  day on about 100,000), which Lee accepted.
- **The real risk** is not arithmetic but control. With `ValidatorCount` 1, the election gives
  the one place to the **most-backed** candidate. Backing costs nominators nothing, so anyone
  who gathers more nominations than Lee's validator, and self-stakes 1,000 SILT, takes the
  only place: all block production and finality.
- **Lee's decision (Dec 10):** his validator is backed at genesis by exactly the 1,000 SILT
  minimum, with no extra. So from the first election (era 1) any candidate whose total backing
  (1,000 SILT self-stake plus nominations) beats Lee's takes the only place. What still
  protects it: few accounts hold 1,000 SILT at block 400,000; Lee's other accounts can
  nominate his validator after genesis; the stewards can act with sudo until block 2,592,000.
  Lee should watch the candidate list from block 1.

### 2A.4 Validator count

- Genesis: `ValidatorCount` 1, `MinimumValidatorCount` 1.
- **Until v2 block 2,592,000:** `set_validator_count`, `increase_validator_count` and
  `scale_validator_count` are callable by sudo, which is the steward multisig. Lee raises the
  count after the multi-validator tests (target early January). The planned schedule is the
  formula in 3.2.
- **From block 2,592,000:** sudo is gone and those calls are blocked. To avoid freezing the count
  at whatever it was, the **formula in 3.2 takes over automatically** at every era start, with
  `prev` = the count then in force. That is a pure function of chain state, so no governance is
  needed. If the stewards left it at 1 and 4 or more candidates exist, the formula moves to 4,
  then grows by a sixth a day.
- So after day 90, a chain with only 2 or 3 eligible validators drops to 1 validator at the
  next era (the guaranteed seat while it lasts, otherwise the best-backed). A set of 2 or 3
  can't exist then; once 4 candidates exist, the count goes straight back to 4.
- **How (rc12; being built):** `npos::ValidatorCountFormula` wraps the session manager. In
  the session where staking is about to elect a new era, it sets `ValidatorCount` first. It
  applies once per planned era (`LastFormulaEra`), so an election that fails and is retried
  every session grows the count only once. Below 4 candidates the count goes straight to 1.

### 2A.5 The vendored `pallet-staking` diff

- `vendor/pallet-staking` is a copy of `sdk/substrate/frame/staking` at `cacb431`
  (Apache-2.0, headers kept), like `vendor/fips204`.
- It keeps its package name and version, so nothing else changes. The runtime uses it through
  the workspace dependency.
- Every change is marked `// Silt:`. Upstream's own tests are kept; tests that assert nominator
  slashing or delayed nominator unbonding are changed to assert the Silt rule.

The changes:
1. Skip nominator slashing (`slashing.rs`).
2. Instant unbond for non-validators, and `ValidatorUnbondFrom` (`pallet/mod.rs`, `pallet/impls.rs`).
3. Forfeit of the unstaked part of the active era's reward: a map `UnbondedInEra`, pruned with
   the era (`pallet/impls.rs`).
4. (Removed Dec 10 with auto-buy, section 8: the `RewardDivert` hook in `make_payout`.
   Payouts go straight to the payee, exactly as upstream.)
5. rc12: the voter list follows every change of active stake. An applied slash (`slashing.rs`
   `do_slash`) and a payout restaked to the stake (`make_payout`, `RewardDestination::Staked`)
   now move the voter in the list, as bond, unbond, rebond and chill already did upstream.
   `payout_stakers` weighs one more list update per payee.

**Diff size (commit `076b75d81`):** 150 lines added and 9 removed in 4 files (`lib.rs`,
`pallet/mod.rs`, `pallet/impls.rs`, `slashing.rs`), plus `tests_silt.rs`. Commit `208f0c052`
is the unchanged upstream copy, so `git diff 208f0c052 076b75d81 -- vendor/pallet-staking` is
the whole Silt change.

## 3. Starting with one validator, and how the set grows

### 3.1 What a set of size n can survive

GRANDPA's threshold, which Silt finality already uses (`primitives/silt-consensus`,
`k − (k − 1) / 3`):

| Validators | Needed to finalize | Can be offline, finality still runs | Fewest keys that can stall finality | Fewest keys that can finalize anything |
|---|---|---|---|---|
| 1 | 1 | 0 | 1 | **1** |
| 2 | 2 | 0 | 1 | 2 |
| 3 | 3 | 0 | 1 | 3 |
| 4 | 3 | 1 | 2 | 3 |
| 5 | 4 | 1 | 2 | 4 |
| 7 | 5 | 2 | 3 | 5 |
| 10 | 7 | 3 | 4 | 7 |

**Finality first needs more than one key at 2 validators, but only tolerates a fault from 4.**

**Risks at each size:**
- **1 validator (Lee's).** One key controls block production *and* finality. If its node is
  down, **no blocks at all** are made (section 6). Whoever holds the key can finalize any valid
  history: it can't forge signatures or move other people's SILT, but it can reorder or censor.
  This matches today's v47 founder-only finality.
- **2 validators.** Neither can finalize alone, but **either one offline stalls finality**, and
  either one can stall it on purpose. Blocks continue, but the offline one's slots are empty, so
  blocks come at half speed. Two machines are twice as likely to have one down, so 2 is **less
  live** than 1, with no fault tolerance gained.
- **3 validators.** The same: all 3 are needed, and any one offline stalls finality.
- **4 validators.** The first size that survives one offline or one faulty validator. An
  attacker needs 2 of the 4 places to stall finality, and 3 to finalize alone.

So the set should jump **from 1 straight to 4**, and grow from there.

### 3.2 Validator-count formula (planned schedule; automatic from day 90)

Until block 2,592,000 the stewards set the count (2A.4). This formula is the planned schedule,
and it is what the runtime applies by itself from block 2,592,000. A thin `SessionManager`
wrapper writes `ValidatorCount` at each era start. `ValidatorCount` is a public storage value,
`sdk/substrate/frame/staking/src/pallet/mod.rs:392`.

```
c      = eligible candidates: stashes with validator intent, self-bond ≥ MinValidatorBond
         (1,000 SILT), a registered session key, not chilled
prev   = the count in force
target = 1                                            if c < 4
       = min(c, 100, max(4, prev + ceil(prev / 6)))   otherwise
```

- It stays at 1 until 4 candidates exist, then jumps to 4. It never stops at 2 or 3, which
  tolerate no fault (3.1).
- It grows by at most a sixth a day: 4, 5, 6, 7, 9, 11, 13, 16, 19, 23, 27, 32, 38, 45, 53,
  62, 73, 86, 100.
- It is capped at 100 (`MaxValidatorSet`) and at the candidate count.
- **Why rate-limit:** with no governance after day 90, a sudden jump would let someone who
  prepared many cheap candidates fill the new places at once.

## 4. Deviations from Polkadot

Every difference, with the reason. Anything not listed is Polkadot's.

| # | Item | Polkadot | Silt | Why |
|---|---|---|---|---|
| 1 | Block production | BABE (sr25519 VRF) | Phase-3 Silt slots: one ML-DSA-65-signed leader per 3 s slot, drawn deterministically from the session's validators (disabled ones skipped, unless that would leave no leader) | Post-quantum; no sr25519, no VRF |
| 2 | Finality | GRANDPA with ed25519 | Phase-3 Silt finality: the `finality-grandpa` state machine with ML-DSA-65 votes and checkpoints noted on chain. Equal weights | Post-quantum. Same protocol |
| 3 | Session keys | App-crypto keys from `author_rotateKeys` in the node keystore | One key, `silt`: the 32-byte hash of an ML-DSA-65 key. The full key and proof of possession are in the engine's key registry. Set through the `set_validator_key` wrapper. The node signs from its own seat keystore | The keystore can't hold ML-DSA keys, and app-crypto has no ML-DSA type (5.1) |
| 4 | Slot and session length | 6 s blocks; 4 h sessions (2,400 slots) | 3 s slots; **4,800 slots** per session; 6 sessions = 24 h | Same wall-clock time. Counted in slots, like BABE epochs |
| 5 | Election provider | `pallet-election-provider-multi-phase` (off-chain miners, governance fallback) | `onchain::OnChainExecution<SequentialPhragmen>` (`sdk/substrate/frame/election-provider-support/src/onchain.rs:58`) for genesis and every era; snapshot bounded (22,500 voters, lowered if the benchmark needs it) | Multi-phase's emergency path is Root-only; a set of at most 100 fits an on-chain solve. Same algorithm |
| 6 | Validator count | Set by governance | 1 at genesis; steward/sudo `set_validator_count` until block 2,592,000; then the formula in 3.2 | Start with one; Lee raises it after the multi-validator tests; no governance after day 90 |
| 7 | Era payout | Inflation curve; part to treasury | `EraPayout` returns exactly the subsidy minted in the era plus the era's fees (and recovered leftovers), remainder 0. `MaxStakedRewards` unset | Fixed 0.25 SILT/block, all to staking |
| 8 | Minting | Lazy at `payout_stakers`; unclaimed rewards never minted | Subsidy minted per block into the reward pot as today (`halving.rs`, `SiltMinted`). Payouts come out of the pot. Rewards unclaimed after 84 eras, and dust, roll into the next era | Keeps the exact supply accounting; no burn of emission |
| 9 | Fees | 80% treasury, 20% and tips to the author | All fees and tips to the reward pot | No treasury; all to staking |
| 10 | Era points for finality | Blocks and parachain work only | **Withdrawn (Lee, Dec 10).** Same as Polkadot: 20 points per authored block, nothing for finality | Keep Polkadot's points exactly |
| 11 | Slash destination | Treasury (minus the reporter's share) | Burned (minus the reporter's share). Confirmed by Lee, Dec 10 | No treasury; nobody profits from a slash |
| 12 | Cancelling a deferred slash | Governance | 2-of-3 stewards until v2 block 2,592,000, then nobody | No governance after day 90 |
| 13 | Root and admin staking calls | Governance, forever | Blocked or time-limited (5.5) | Every parameter is final or a formula by day 90 |
| 14 | Stall recovery | Root `pallet_grandpa::note_stalled` | Automatic after 48 h with no noted checkpoint: a forced change to the session's validators that produced a block in the last 4 h, only if they are more than half of all the session's validators and of the stalled committee (else after 14 days). Each session's committee comes only from validators that produced in the last 2 sessions. Phase 3's emergency key is not used (none at genesis). Rules and limits: "Stall recovery (rc12)" below | No governance; without it a set with more than a third offline could stall forever. "More than half" stops both sides of a split from forcing a set |
| 15 | Offence key-ownership proofs | Trie proofs against `historical` roots | The engine's own set history (168 sets = 28 days of sessions; keys kept forever). `historical` still gives `IdentificationTuple` (`UnitIdentificationOf`) | Simpler; phase 3 already keeps this history |
| 16 | Staking configs | Governance (`set_staking_configs`) | Fixed in genesis: `MinNominatorBond` 1 SILT, `MinValidatorBond` 1,000 SILT, `MinCommission` 0, `MaxValidatorsCount` 1,000, `MaxNominatorsCount` 50,000, `ChillThreshold` 90% | No governance; sized for a 100,000 SILT supply |
| 17 | Signing watermark | Node keystore only; slashing protection is the operator's job | The node refuses to sign anything at or below a watermark stored next to the key (6.3) | Makes the empty-database double vote impossible and makes a standby handover safe |
| 18 | Nominator slashing | Nominators slashed by exposure; nominations withdrawn after a slash | **Nominators are never slashed**; only the validator's own stake | Lee, Dec 9 (Polkadot 2026 reform as he states it). Vendored diff, 2A.5 |
| 19 | Nominator unbonding | 28 eras | **Instant** for a stash that is not, and in the last 28 eras was not, a validator | Same. The 28-era rule stays for validators (2A.2) |
| 20 | Reward when unstaking mid-era | Paid on the era's exposure regardless | Paid on `exposure − SILT unstaked during that era`; the rest stays in the pot | Lee: unstaking mid-era forfeits that era's reward |
| 21 | Minimum validator self-stake | Governance-set (DOT amounts) | **1,000 SILT** | The self-stake is the whole slashing budget (2A.3) |
| 22 | Payout hook | none | Removed Dec 10 (section 8). `make_payout` is upstream's again | — |
| 23 | Validator count after day 90 | Governance forever | The formula in 3.2 applies automatically from block 2,592,000 | No governance after day 90 |
| 24 | Voter list | `pallet-bags-list` | rc12 (spec 506; being built): `pallet-bags-list` (`VoterList`, index 41), 200 bags from 1 SILT to 110,000 SILT (about 6% apart), scored by active stake. Every change of active stake moves the voter: bond, restake (also restaked payouts), instant unstake, unbond, rebond, chill and slash (the last two added to the vendored staking). A chain upgrading from below 506 fills the list once (`populate_voter_list`); a chain born at 506 fills it at genesis | Above 10,000 voters the election keeps the largest, to within one bag. The fill costs about 0.4 ms per voter: up to about 5,800 voters fit one upgrade block |
| 25 | Offence session | The session of the offence (BABE/GRANDPA proofs carry it) | The session in which the report lands; one offence per validator per session | The seat proofs carry slot and round, not the session. The slash uses that era's exposure. Refine after launch |
| 26 | Day-90 items | | Automatic stall recovery (deviation 14), the validator-count formula after day 90 (2A.4) | Being built for rc12 (spec 506). If rc12 is not cleared in time for launch, they come by upgrade before block 2,592,000, while sudo still exists. Not needed while there is one validator |
| 27 | Election size | Multi-block election (EPMB) over up to 22,500 voters | rc14 (Lee, Dec 15): on-chain sequential Phragmén in one block, at most 2,000 voters, 200 targets and 50 winners (`MaxValidatorSet`), with `MaxValidatorsCount` 200 at genesis (staking refuses every election with more validators than the target bound). Sized from W26's x86 benchmarks (DigitalOcean, 1.5 CPU): the voter snapshot is at most about 0.75 s, the solver about 0.35 s at 20 winners and 0.67 s at 50. The election declares what it costs (`npos::election_weight`): staking's snapshots at the measured rates, one session-key read per candidate, and the solver as votes x (1.3 us + 0.53 us x winners), 10-45% above every measured point. rc13 and before: 10,000 voters, 1,000 targets, 100 winners, about 3.4 s real on x86 | Enough for launch and the first months. Raising the caps (and `MaxValidatorsCount` with them) or a multi-block election comes by upgrade |
| 28 | Guaranteed seat and electability (Lee, Dec 10; review P-1) | The election ranks every candidate by backing; a winner without session keys is dropped by `pallet-session`, so the set can end up empty | `SiltElection` wraps staking's on-chain Phragmén without changing `pallet-staking`. (a) While `Seats::GuaranteedValidator` is set, the genesis stash always wins one seat: an election-only voter backs it with more than all real voters together, so Phragmén elects it first and fills `count − 1` other seats normally; that voter is removed from the result, so the seat's exposure, rewards and slashing are its real backing only. (b) Candidates without session keys are not electable, and votes for them are dropped. (c) If the guaranteed validator is not ready (chilled, without keys, or active bond below the 1,000 SILT minimum, e.g. after a slash or while unbonding), or the result is empty, the election fails and staking keeps the previous set. `Session::purge_keys` is closed, so an elected validator cannot empty its seat by removing keys | With one validator and free nominating, anyone with a few thousand SILT could take the only seat at the next era, and a keyless winner could leave the engine with nobody (review P-1, reproduced Dec 10). Keeping the previous set is safer than electing nobody or handing the seat to a stranger: the guaranteed validator can recover by topping up its bond, setting keys, validating again, or ending the guarantee. Only the stash can end the guarantee, so neither sudo nor the stewards can take the seat away; ending it is one-way so it can't be used to switch elections on and off |

**Not used:**
- BABE and the GRANDPA pallet;
- ImOnline (Polkadot dropped it too), authority discovery, parachains, beefy;
- treasury, nomination pools, fast unstake, delegated staking, OpenGov;
- `pallet-authorship`. Era points go through `RewardsReporter::reward_by_ids`, as
  `sdk/substrate/frame/staking/src/pallet/impls.rs:1729-1737` does for authors.

## 5. How it fits together

### 5.1 An ML-DSA-65 key in pallet-session

What session requires (`sdk/substrate/frame/session/src/lib.rs`):
- `Keys: OpaqueKeys + Member + Parameter + MaybeSerializeDeserialize` (line 436).
- `OpaqueKeys` (`sdk/substrate/primitives/runtime/src/traits/mod.rs:1881`) needs only
  `key_ids()`, `get_raw(id)` and an optional `ownership_proof_is_valid(&self, proof)`.
  **No app-crypto and no `RuntimeAppPublic`.** Only `impl_opaque_keys!` and the tuple
  `SessionHandler` (line 333) need those.
- `set_keys` (line 620) checks the proof without knowing the caller, so the proof can't bind
  an account.
- `KeyOwner` is keyed by the raw key (line 552). `integrity_test` (line 461) needs the handler's
  key types to match.

**The design, with no polkadot-sdk patch:**
- `SiltSessionKeys { silt: [u8; 32] }`, with `OpaqueKeys` written by hand. `key_ids = [*b"silt"]`.
  `get_raw` is the `KeyHash` (`blake2_256(scheme ‖ public)`, phase 3's).
- The engine's key registry (phase 3's `SeatKeys`, `KeyOwner`, `BannedKeys`) maps
  `KeyHash → (stash, full 1,952-byte key)`.
- `set_validator_key(key, pop)`:
  - checks a proof of possession over `(GenesisHash, caller, KeyHash)`;
  - stores the key;
  - calls `pallet_session::Pallet::<T>::set_keys(Signed(caller), keys, vec![])` directly.
- `BaseCallFilter` blocks `Session::set_keys` from extrinsics, so a copied registration can't
  front-run the real one. `purge_keys` stays.
- `generate_session_keys` returns empty, as in phase 3, and `author_rotateKeys` does nothing.
  The node signs from its own seat keystore (`<base>/chains/<id>/seat-keys/`, seed files named
  by `KeyHash`). Operators run `node-subtensor seat-key generate`, then the CLI's set-key
  command.

### 5.2 The engine follows session

- `ValidatorId` = the stash (`ValidatorIdOf = ConvertInto`, as Westend line 533).
- `SessionManager` = `historical::NoteHistoricalRoot<Runtime, Staking>` inside the count-rule
  wrapper (3.2).
- The engine implements `SessionHandler` directly:
  - `KEY_TYPE_IDS = [silt]`;
  - `on_genesis_session` makes set 0;
  - `on_new_session(changed, validators, _)`: if `changed`, schedule a phase-3 standard change
    (`ScheduledChange` log) to `validators`, as pallet-grandpa does
    (`sdk/substrate/frame/grandpa/src/lib.rs:612-636`). If a change is still pending, the newest
    set waits and is applied when the pending one is enacted;
  - `on_disabled` stops that validator leading slots.
- `ShouldEndSession` and `NextSessionRotation` come from the engine, in slots.
  `Staking::NextNewSession = Session`.
- The leader comes from phase 3's seeded rule over the session's validators.
- Finality weights are equal, unchanged.
- Era points: 20 to the author's stash in `on_initialize`, as Polkadot. No finality points
  (Lee, Dec 10).

### 5.3 Offences into slashing

- Phase 3's block and vote equivocation proofs stay, checked in `validate_unsigned` and reported
  by nodes automatically.
- On dispatch the engine dates the offence by its evidence (C-H2, Dec 10): a block
  equivocation by its slot's session, and a vote equivocation by the session its finality
  set was enacted in, from `Seats::SessionHistory` and `Seats::SetSession`. It passes that
  session and that session's validator count. Staking then slashes the exposure of the era it
  happened in, even if the validator has since left the set. Seats counts sessions itself,
  from 0 at genesis, in step with `pallet_session` (whose index also starts at 0 on a fresh
  genesis). Every v2 chain starts from a fresh genesis, so the two always agree; a runtime
  that adopted seats mid-chain would have to seed the count from `Session::current_index()`. Proofs older than 162 sessions
  (27 eras, the slash deferral) are refused.
- Each offence is reported once, keyed by `(seat, slot)` or `(seat, set, round, phase)`, not by
  the proof's bytes (C-M1: swapped halves were a second slash). The keys expire with their
  session.
- The offence has `slash_fraction = min((3(k−1)/n)², 1)` (Polkadot's current formula; Lee's
  decision, Dec 10). **Why:** an isolated mistake, such as a failover that double-seals,
  costs nothing, and only coordinated equivocation, the kind that can attack finality, is
  punished. A lone equivocation still has consequences:
  - seats bans the key (it leads no more slots, and leaves the eligible set at the next
    session);
  - `pallet-offences` records the offence (a second report is a duplicate);
  - staking emits `SlashReported`, ends the validator's slashing span and queues no slash;
  - staking reports the offence to session, which disables the validator within the
    disabling limit of `(n−1)/3` validators (so never when `n < 4`). Seats then stops its
    slots, never the last eligible seat.
  - It is not chilled.
- It then calls `pallet_offences::report_offence` with no reporter. The whole slash is burned.
- `pallet_offences`:
  - `IdentificationTuple = historical::IdentificationTuple<Runtime>`;
  - `OnOffenceHandler = Staking` (`sdk/substrate/frame/staking/src/pallet/impls.rs:1745`).
- From there everything is Polkadot: spans, nominator slashes, the 27-era deferral, chilling and
  disabling.
- `T::Slash` burns and lowers `TotalIssuance`. The offender's ML-DSA key is banned in the
  registry when the offence is reported (C-L2), so a leaked key never signs again. The
  validator sets a new key with `Seats::set_validator_key`.

### 5.4 EraPayout and fees

- **Unchanged:** each block, the halving schedule mints the subsidy into the reward pot, and
  `SiltMinted` keeps the cap exact. Fees and tips go to the pot too. The pot records each era's
  inflow.
- **`era_payout` returns `(pot balance − ED − owed, 0)`** (`runtime/src/npos.rs`,
  `SiltEraPayout`). `owed` is, for each of the last 84 eras, what was committed to it
  (`Seats::StakingCommitted`) minus what was paid (`Staking::ErasRewardPaid`). This equals the
  era's inflow plus anything recovered. When an era expires, its unclaimed part (including SILT
  forfeited by mid-era unstaking) is no longer owed, so a later era pays it.
- **Payout:** staking mints each payout and passes the total to `T::Reward`
  (`sdk/substrate/frame/staking/src/pallet/impls.rs:393`). Silt's handler burns the same amount
  from the pot. A payout is therefore a transfer, and issuance stays exact.
- **Invariant (tested):** minted + fees = paid + pot − ED, every block.

### 5.5 Governance calls and day 90

The steward origin is Root (sudo; the sudo key is the 2-of-3 steward multisig) **and**
`block < 2,592,000`. It is not a `pallet-collective`: a collective adds proposals, voting and
Root-only membership changes, and the multisig already exists and the wallets can already sign
for it.

As built (`runtime/src/npos.rs`):
- `RootUntilDay90` is staking's `AdminOrigin` (`cancel_deferred_slash`, `restore_ledger`).
- `sudo_allowed` refuses every sudo call from block 2,592,000, and any sudo call that wraps a
  call from the "Blocked always" row at any depth. Since Dec 10 (A-H1, C-L1) it opens every
  wrapper: batches, derivatives, `dispatch_as`, `dispatch_as_fallible`, `with_weight`,
  `if_else`, proxies, multisigs, the scheduler and nested sudo. It is checked twice: in
  the sudo transaction extension, and in the call filter (so sudo reached through the multisig
  or a proxy gets the same limits).
- `NposCallFilter` blocks the "Blocked always" calls, `Session::set_keys` (validators use
  `Seats::set_validator_key`) and the phase-3 seat calls `bond_seat` and `rotate_seat_key`.

| Staking call (index) | Polkadot | Silt |
|---|---|---|
| `set_validator_count` 9, `increase_validator_count` 10, `scale_validator_count` 11 | Root | Sudo (steward multisig) until 2,592,000; then unreachable, and the formula in 3.2 applies |
| `force_no_eras` 12, `force_new_era` 13, `force_new_era_always` 16 | Root | Sudo until 2,592,000. The sudo-removal hook resets `ForceEra` to `NotForcing` |
| `set_invulnerables` 14, `force_unstake` 15, `set_staking_configs` 22, `set_min_commission` 25, `deprecate_controller_batch` 28, `migrate_currency` 30, `manual_slash` 33 | Root / Admin / Signed | Blocked always |
| `cancel_deferred_slash` 17 | Admin | Stewards until 2,592,000, then nobody |
| `restore_ledger` 29 | Admin | Stewards until 2,592,000 (repairs a ledger from on-chain holds) |
| Everything signed (`bond`, `nominate`, `validate`, `payout_stakers*`, `chill_other`, …) | Signed | Unchanged |

Built (`npos::StewardCutoff`, a `PreInherents` hook): at the start of block 2,592,000 it
removes the sudo key, and also:
- resets `ForceEra`;
- clears `Invulnerables`;
- cancels Root-origin schedules;
- exits safe mode (clears `EnteredUntil`; no exit event);
- clears `System::AuthorizedUpgrade` (C-H1).

Also blocked always, also under sudo (Dec 10):
- `System::authorize_upgrade`, `authorize_upgrade_without_checks` and
  `apply_authorized_upgrade` (C-H1). `apply_authorized_upgrade` needs no origin, so an upgrade
  authorized before day 90 could otherwise be applied after it. Upgrades before day 90 go
  through `sudo(System::set_code)`.
- `System::set_storage`, `kill_storage` and `kill_prefix`.
- `Utility::dispatch_as`, `dispatch_as_fallible`, `with_weight` and `if_else`. Nothing in Silt
  uses them.
- `AdminUtils::sudo_set_hashed_accounts_enabled` in both directions. Post-quantum accounts are
  the constant `Enabled = ConstBool<true>` (A-H1); the storage item is inert.

Tested in `runtime/tests/npos.rs`:
- `at_day_90_sudo_root_schedules_and_safe_mode_end`;
- `an_upgrade_authorized_before_day_90_cannot_be_applied_after_it`;
- `closed_calls_stay_closed_inside_every_wrapper`.

**Day-90 gates (C-M3).** After block 2,592,000 there are no upgrades, so these must land in
the last steward upgrade before it. Each is a hard gate for that upgrade, and each needs a test
that runs at a block of 2,592,000 or later:
1. The validator-count formula (2A.4, deviation 26; rc12, being built). Without it
   `ValidatorCount` freezes forever.
2. Automatic stall recovery (deviation 14; rc12, being built). Without it, losing a third of
   the validators stalls finality forever.
3. Bags-list (deviation 24; rc12, being built). Without it, past the voter cap (10,000 in
   rc12, 2,000 from rc14) nominators are dropped arbitrarily. The multi-block election (deviation 27) is not in rc12: with
   bags-list, past 10,000 voters the smallest are left out, not arbitrary ones.
4. A test that no `Root` or `AdminOrigin` path is reachable after the cutoff. Partly built:
   the sudo key is removed, `RootUntilDay90` refuses, and the upgrade path is closed.
5. Measure the whole session-change block on the release wasm, with 10,000 voters × 16
   targets, 1,000 candidates and 100 seats, on the smallest recommended validator machine. If
   it takes more than 2 s, lower the voter bound. (W7 VL-1; this doesn't block launch.)

**Stall recovery (rc12; being built).** `pallet-silt-seats` `recover_stall`, checked in
every block. Slots are 3 s. A forced change needs all of these:
- no checkpoint noted for 57,600 slots (48 h), and at least 14,400 blocks built on the last
  noted block (slots alone don't make a stall);
- at least 1,600 blocks in the last 4,800 slots (4 h);
- the session's validators that produced a block in those 4 h are more than half of **all** the
  session's validators. Not half of the eligible ones: a session already drops validators that
  kept missing their slots, so in a split each side would see its whole list producing;
- those producers are also more than half of the stalled committee. If they aren't, it waits
  until the stall has lasted 403,200 slots (14 days): elections go on during a stall, so the
  two sides of a long split can elect different sets, and only the committee both sides share
  can decide early;
- no forced change in the last 57,600 slots;
- the seats actually drawn (producers that sit the session out or whose key is banned can't
  be) are themselves more than half of all the session's validators and, before 14 days, more
  than half of the stalled committee. A majority of producers alone isn't enough: it could
  hand finality to a few keys.

The forced set is drawn from those producers and takes effect 10 blocks later, from the last
noted checkpoint. If a checkpoint is noted before then, the stalled set has recovered by
itself and the force is cancelled. A scheduled change still pending when the force is drawn
is kept (W7 SR-12): a checkpoint at or past its change block, noted before the force takes
effect, cancels the force and enacts that change as usual; only the force taking effect
replaces it. Its validators may already have finalized its change block and moved to it.
A refusal is checked again 4,800 slots later.

Each session's committee is drawn only from validators that produced a block in the last 2
sessions (9,600 slots); slot leaders are unchanged. If those aren't more than half of the
session's validators (a validator whose key is banned isn't counted here), the current
committee is renewed under a new set id, and the next session tries again. The renewal keeps
only members that are still elected, each with its current key (a key rotated meanwhile takes
effect), and only if that key isn't banned: a member that is no longer elected leaves then. Renewing keeps every set's id recent, so its members' double votes stay
reportable (within 162 sessions) and are dated to a session in which they were elected. Like
any redraw, the renewal is a scheduled change that the current committee must finalize. A new
or returning validator joins finality one session after it starts producing.

Known limits:
- Losing 2 of 4 validators is not "more than half" lost, so there is no force: finality waits
  until an election changes the set.
- A validator that produces blocks but refuses to vote counts as present. Neither rule
  detects it.
- A renewal can shrink the committee to one member, if the others are no longer elected.
  That is acceptable: the old committee must finalize the change first.

### 5.6 Genesis (A8: built)

Both specs come from one builder, `silt/migration/genesis.py`, from a v1 export
(`export.py`, V2-MIGRATION.md sections 2–5) and a params file in `silt/migration/params/`:

| Spec | Params | Export | Validator | Sudo |
|---|---|---|---|---|
| `silt-mainnet-v2` | `silt-mainnet-v2.params.json` (template; every `REPLACE-…` value must be filled in, or the builder refuses) | v1 block 400,000 | Lee's stash and ML-DSA-65 public key (placeholders) | 2-of-3 steward multisig (enforced) |
| `silt-testnet` | `silt-testnet.params.json` | v1 block 113,430 for now (the real export of Dec 9), re-run on a newer one when there is one | a test stash and a privately generated seat key (below) | a test account |

What the builder does (V2-MIGRATION.md section 8, amended):
- **Balances:** every v1 account's free + immature balance, unchanged. A v1 bond that exists
  at the halt (bonding is still possible on v47 after block 300,000) is returned to free
  balance. No seats, declarations or founding seats.
- **Dust and pots:** balances below the 500-grain ED go to the staking reward pot
  (`silt/sts`). The reward pot needs the ED; any shortfall is paid by `ed_sponsor`, so no
  pallet mints at genesis and the supply is exact (`balancesIssuance` = the v1 supply).
- **Staking:** `validatorCount` 1, `minimumValidatorCount` 1, no invulnerables,
  `slashRewardFraction` 10%, min bonds 1 SILT (nominator) and 1,000 SILT (validator), max
  counts 1,000 and 50,000, and one staker: `(stash, stash, 1,000 SILT, Validator)`. **Exactly
  the minimum, no other backing** (Lee, Dec 10). The stash must hold at least 1,000 SILT plus
  the ED. `ChillThreshold` 90% is written to the raw genesis (staking's genesis config has no
  field for it).
- **Session and engine:** `session.keys = [(stash, stash, {silt: key_hash})]`, with
  `key_hash = blake2_256(0x00 ‖ public key)`; `seats.initialSeats = [{stash, public key}]`.
  Seat parameters are mainnet's: 4,800-slot sessions (deviation 4; enforced on mainnet),
  30 s rounds, no emergency key (deviation 14; refused).
- **Unchanged from V2-MIGRATION.md:** `SiltHeightOffset`, `SiltMinted`, the predecessor
  record, legacy ML-DSA records for every v1 account, `HashedAccountsEnabled`, the sudo
  multisig derivation, the export and runtime pins.
- **Testnet only:** `testnet_transfers` move SILT from a v1 account to test accounts (here
  2,000 SILT to the validator stash, 100 to sudo, 500 to a nominator), so the supply stays
  exact. Refused on mainnet.

**Keys.** The mainnet session key is Lee's: he generates it on his validator machine with
`node-subtensor seat-key generate` and gives only the public key (`seat-key inspect`), which
goes into the mainnet params. Nothing is read from his key folders. The testnet key was
generated with the same command into the Docker volume `silt-testnet-keys-v1`; its public key
is in the testnet params. The testnet stash, sudo and nominator are sr25519 accounts generated
locally; their seeds are in `silt/localnet/testnet/keys/` (ignored by git, mode 0600). None of
them is a public dev key.

**Build and check:**
```
python3 -I silt/migration/genesis.py build --export export.json \
    --params silt/migration/params/silt-testnet.params.json \
    --node <release node-subtensor> [--docker-image IMAGE] --out-dir out/
python3 -I silt/migration/verify_v2.py --rpc http://127.0.0.1:9944 --export export.json \
    --params … --report out/genesis-report.json --expected-genesis 0x… \
    --expected-code-sha256 <SHA256SUMS of silt/repro/build.sh> --rebuilt-spec <your genesis.py build>/….raw.json
```
The verifier rebuilds the raw spec with `genesis.py build`, using its own reproducible build of the
runtime and node (`silt/repro/build.sh linux/amd64 ~/silt-out/ node`, silt/REPRODUCIBLE.md), the same export and the same params. `verify_v2.py` then compares every key and value
of the chain's genesis state with that rebuilt spec, so nothing in the spec can be changed
unseen (W7 R-M2). The build is deterministic: two builds give byte-identical raw specs.
`verify_v2.py` also checks the balances (the stash's 1,000 SILT held by staking), issuance,
`SiltMinted`, the offset, the predecessor record, legacy records, sudo, the validator's bond,
`Session::Validators`, the engine's one key and `ChillThreshold`.

### 5.7 Runtime upgrades: no upstream migrations (G-C1, Dec 10)

**Rule.** A Silt v2 chain never runs an upstream (Bittensor) storage migration. Every v2
chain, mainnet and testnet alike, starts from a fresh genesis written by v2 code, so its
storage is already in the current format from block 0. No upstream migration has anything
to do on one.

**Why the rule exists.** Most upstream migrations are guarded only by `HasMigrationRun`
stamps, and a v2 genesis used to write none. So the FIRST `set_code` on a v2 chain would have
run them against live v2 state. Among other things:
- `migrate_set_first_emission_block_number` would have started subnet emissions;
- `migrate_fix_subnet_hotkey_lock_swaps` would have moved netuid 28's locks to a Bittensor
  hotkey;
- several parameter resets would have run.
The older steps (foundation ownership, deleting netuids 3 and 21, ...) are gated by the
on-chain `StorageVersion` instead. A v2 genesis writes 7, so they skip; a test pins that.
W7 rated this G-C1, high. The rc7 upgrade rehearsal found it before any v2 chain was
upgraded.

**How it is enforced:**
- `pallet-subtensor`'s `on_runtime_upgrade` calls only Silt v2 migrations, today
  `migrate_recheck_child_thresholds` (R-M4). The upstream calls are deleted, not skipped. The
  runtime's `Migrations` tuple is `()`. Shield's `migrate_clear_v1_storage` is not run.
- As a second guard, the v2 genesis stamps every migration name as done
  (`UPSTREAM_MIGRATION_NAMES` and `SILT_MIGRATION_NAMES`). Even if a call crept back in, it
  would find itself done.
- Tests:
  - `on_runtime_upgrade_calls_only_silt_v2_migrations` fails if the hook calls anything outside
    the allow list.
  - `every_migration_name_is_listed` fails if a new migration's name is missing from the
    genesis stamps.
  - `the_first_upgrade_of_a_fresh_v2_genesis_changes_only_allowed_keys` diffs every storage
    key around a full `Executive` upgrade.
  - `this_runtime_upgrades_the_state_of_the_given_spec` does the same on a real chain's state
    (the rc6 testnet spec), then runs try-runtime's checks and five blocks.
- Allowed to change in an upgrade:
  - `HasMigrationRun` stamps;
  - pallet storage versions;
  - `Proxy::AnnouncementValidFrom` (benign: announcements made before an upgrade lapse);
  - the keys of the Silt migration being shipped.
- A new Silt migration must be added to the hook, to `SILT_MIGRATION_NAMES` and to that allow
  list. Its test must apply it to a copy of a real v2 chain's state. The gamma removal
  (`RemoveGammaAndTwapStorage`) will follow this path when Lee approves it.

**Live testnet check.** The rc6 testnet ran no upstream migration. Nothing was stamped at its
genesis, no upgrade has happened yet, and the `on_idle` continuations (alpha v2, storage GC,
staking-hotkey cleanup and restore, total alpha staked) all wait for a kickoff cursor that only
an upgrade writes. The rehearsal asserts that the rc6 state holds no `HasMigrationRun` entry.

### 5.8 The drand beacon: outbound HTTP and whom it trusts (W7 sweep, Dec 10)

`pallet-drand` (inherited from Bittensor) runs an offchain worker on every validating node.
Each block, it fetches the latest round of drand's **quicknet** beacon over HTTPS from the
first that answers of: `api.drand.sh`, `api2.drand.sh`, `api3.drand.sh`,
`drand.cloudflare.com`, `api.drand.secureweb3.com:6875`. It submits the round as an unsigned
transaction. The runtime accepts a round only if its BLS signature verifies against quicknet's
public key in `BeaconConfig`, so the HTTP servers cannot forge randomness. They can only
withhold it, which delays timelocked commit-reveal weights.

What an operator should know:
- A validator makes outbound HTTPS requests to those hosts, so the firewall must allow them,
  and the image needs CA certificates (6.6). Each request tells those hosts the node's IP.
- The randomness is trusted to the **League of Entropy**, the drand network's operators. If a
  threshold of them colluded, they could predict or bias rounds, and so open timelocked
  commits early. Silt uses those rounds only to reveal timelocked data: commit-reveal weights
  and timelocked commitments (`pallet-commitments`). They are never used for block
  production, leader election, finality or emissions.
- `BeaconConfig` can be changed only by Root, through the stewards until day 90 and by nobody
  after (5.5).

## 6. If the only validator is down

### 6.1 What the engine does (phase-3 code as built)

- **No blocks.** Every slot's leader is the one validator, so nothing is produced while it is
  down. Observers keep running and hold transactions in their pools. Finality stops too.
- **No catch-up.** Slots are wall-clock time. Missed slots stay empty forever. On return, the
  node proposes at the current slot. Its timestamp is the slot's time, checked by the runtime
  (`timestamp / SLOT_DURATION == slot`), so block times stay true.
- **The return takes about a minute** (`node/src/service.rs:153`, `node/src/consensus/silt_slots.rs:115-123`).
  The doppelganger window is 2 slots plus 2 finality rounds, about 66 s, during which it only
  listens. It then leaves its first led slot empty as a probe. After that, a block every 3 s,
  and finality resumes from its round journal.
- **The missed-slot rule can't remove it.** Phase 3 counts at most 64 skipped slots per block
  (`MAX_MISSED_LED_SLOTS` 3), but never deactivates the last eligible validator
  (`pallets/seats/src/lib.rs:1003`). With session, the disabling strategy can't disable a lone
  validator either: a third of 1 is 0. The leader rule must ignore disabling if it would leave
  no leader.
- **Sessions and eras** are counted in slots, so after a long outage the next blocks rotate
  through the missed sessions, one per block, until the session matches the clock. `EraPayout`
  uses the pot's inflow, not elapsed time, so rewards stay exact.
- **SILT:** no blocks means no subsidy. The halving goes by height, so the schedule just shifts
  later.
- **The 48 h stall trigger** has nothing to do: the only validator is also the only recent
  producer.

### 6.2 Standby options

| Option | Can it ever double-sign? | Downtime | Verdict |
|---|---|---|---|
| Same key on two machines, doppelganger check only | **Yes.** The check only works if the two can see each other. In a network split both sign. With one validator that is not just a slash: **two conflicting finalized histories** | None | Never |
| Lease (lock service) | Only if the lease service and clocks are right; another moving part that can itself stall the chain | Seconds | No: complex, and a new single point of failure |
| Second machine with its own key, elected through NPoS | Never (different keys can't equivocate) | None, once there are 4 or more validators | Good later, but it can't help at 1. With 2 or 3 validators it makes finality *less* live (3.1) |
| **Cold standby with a fenced handover** | **No**, if the procedure is followed (6.3) | Minutes, done by a person | **Recommended** |

**Recommendation: a cold standby with a fenced handover, plus the signing watermark (6.3).**
- The standby is a synced node **with no key**. That matches the existing v47 standby.
- The key moves only after the primary is fenced.
- Downtime only pauses the chain, which is safe. Double-signing with one validator would break
  safety, which is not.
- This is also the plan V2-LAUNCH.md and the v47 runbook already use, so operations don't
  change.
- Independent validators chosen by election are the long-term answer once 4 or more exist.

### 6.3 The fenced handover and the signing watermark

**Code change (work item 5): a signing watermark next to the key.** Built in
`client/silt-finality/src/watermark.rs`:
- The seat keystore keeps `mldsa65-<KeyHash>.watermark` beside the seed, holding the highest
  sealed slot and the highest `(set_id, round)` voted (SCALE).
- It is written, fsync'd and renamed into place **before** every signature it allows.
- The node refuses to seal at or below the slot. It refuses to vote below the round, and in
  the same round unless its own vote journal already holds a vote of that key in that round
  (then the database voted, and the journal guards the phases).
- An unreadable watermark file stops the node at start.
- **A key with no watermark file signs nothing.** That is any key added with
  `seat-key insert` (an imported seed may have signed elsewhere) or copied without its
  watermark. Keys made by `seat-key generate` (never used) and the public dev keys
  (`--alice`, `seat-key insert-dev`) start at zero.
- **First use:** `--first-use-of-key=i-have-fenced-the-primary` (any other value is refused).
  A key with no file then listens for 65 s (longer than the 60 s gossip resend period), and its
  watermark starts at a **floor, never zero**:
  - slots: the highest slot of any block this node verified;
  - votes: in the set the node's own chain is in, the highest round seen in a verified
    vote, commit, justification or completed round, or announced by a peer in a neighbor
    message, **plus 2 rounds** (the old node may have started a round nobody recorded). A
    peer's unsigned announcement counts only up to 10,000 rounds past what was verified, so
    a lying peer can only push the floor up a bounded amount (a single voter completes
    rounds alone, so a high floor costs nothing). Until the key's first vote the vote floor
    keeps rising with what is heard, and the finality worker listens again after sync
    before voting.
  - The finality voter then **starts above the floor**: a voter that waited in a round it
    can never vote in would stall finality, as the only voter, until the next set.
  - It signs only strictly above the floor (not even in the floor round). The floor is stored,
    so a restart keeps it.
  - Test: `a_first_use_key_never_signs_at_or_below_the_observed_floor`.
- Not built: `--skip-signing-for` (not needed: the first-use floor replaces it).

**Why this fixes the empty-database bug.** The safeguard test (`silt/localnet/safeguard/RESULTS.md`)
found that a node restarted on an empty database during a stall lost its vote journal. It
voted again in rounds it had already voted in, and was slashed. The watermark lives with the
key, not in the chain database, so wiping the database no longer wipes the memory of what the
key has signed.

**Genesis validator, first start.** Lee's key is imported with `seat-key insert` (no watermark
file), so the first start at block 400,001 uses `--first-use-of-key=i-have-fenced-the-primary`
once; nothing has signed with the key before, so the floor is the genesis state. Or generate
the key on the validator with `seat-key generate`, which starts at zero.

### 6.4 Standby procedure

Accepted by Lee on Dec 10.

The standby is a synced node with no seat key: a full node that follows the chain. It never
holds the key while the primary runs.

**Normal path (the primary's disk is readable):**
1. **Fence the primary.** Confirm it is down. Stop and disable its service. If it can't be
   reached, power it off through the provider's console and detach or snapshot its disk.
   Never skip this step.
2. **Copy the key and its watermark together** from the primary's disk (mount the detached
   volume or a fresh snapshot), not from an old backup: an old watermark is dangerous.
   Files: `mldsa65-<KeyHash>.json` and `mldsa65-<KeyHash>.watermark` from the seat-key
   directory, into the standby's seat-key directory (directory mode 0700, files 0600).
3. **Restart the standby** with the key, no special flags. It signs above the copied watermark.
   The doppelganger check (66 s listen, probe slot) is a last net: if the primary was in fact
   still running, the standby refuses to sign.
4. **Never bring the old primary back with the key.** Wipe its keystore before it rejoins as a
   keyless node.

**Dead-disk path (the primary's disk can't be read):**
1. **Fence the primary for good**: power it off at the provider and destroy or detach its disk,
   so it can never come back with the key. This is what the flag's value acknowledges.
2. **Add the key from the offline backup** of the seed: `seat-key insert --seed-file …`. It has
   no watermark, so it will not sign yet.
3. **Restart the standby once with `--first-use-of-key=i-have-fenced-the-primary`.** It listens
   65 s, sets the floor from what it has seen (above), and signs only above it. Slots are
   wall-clock, so new slots are past anything the dead primary sealed; rounds start above the
   highest round anyone has shown a signed vote or commit for.
4. Remove the flag from the service file once the key has signed (the watermark file now
   exists, and the flag would let the next imported key skip its check).
5. Residual risk: a vote the primary made in a round **above** everything the network still
   holds (sent to nobody, or lost). With one validator, such a vote did not finalize anything,
   and a peer would need it to prove an equivocation; nobody has it. This is the risk the
   project accepts to avoid a chain halt with no recovery short of a hard fork.

Test it in the six-node run:
- handover with the disk readable;
- handover with the disk dead (first use);
- a deliberate attempt with the primary still running, which must be refused by the
  doppelganger check;
- an empty-database restart, which must not double-vote.

### 6.5 Bringing up a validator: key first, then start (Dec 10)

The node loads seat keys only at start.

**The order:**
1. Put the key in the seat keystore (`seat-key generate` or `seat-key insert`).
2. Register it from the stash (`Seats.set_validator_key`).
3. Start the node, or restart it if it was already running.
4. Check that the log shows `local voting seats [N]` once the seat is elected.

**When it counts:** the election for the next era runs when the current era's last session
starts. An era is 6 sessions of 4 hours (4,800 slots of 3 s), so the election is 20 hours into
the 24-hour era.
- Do all of these before that block, or wait a whole extra era:
  - the bond;
  - step 2;
  - `Staking.validate`;
  - any `ValidatorCount` change.
- The elected set starts with the next era, 4 hours later.
- Stage T, S-2: seats 2–7 registered just after era 1's election and joined at era 2.

**What goes wrong otherwise:** a node started before its key was inserted is elected, but signs nothing. On the A13 test chain finality stopped while blocks kept coming (W6, Dec 10).

**Warning:** such a node now logs a `⚠️` warning every minute:
- "elected as seat N, but its key … was added to the keystore after this node started …"; or
- "validator node with no seat key …".

**Why there is no live key pickup:** every key must pass the doppelganger listen, the watermark and the first-use floor (6.3) before it signs. Those run at start. Picking a key up mid-run would need a second path through them, and a mistake there could double-sign. A restart is short and safe: the node keeps its database.

**Full nodes follow finality without being reserved peers (fixed Dec 10).** W6 found that a
node started with only `--bootnodes` never finalized: the Silt finality protocol admitted
reserved peers only. Now:
- any connected peer joins the finality protocol in bounded slots (25 in, 15 out, plus all
  reserved peers) and receives commits, so RPC nodes, explorers, siltapp and exchange nodes
  finalize like everyone else;
- votes go only to reserved peers and peers that run as validators. Observers need only
  commits, and this keeps vote traffic off them;
- non-reserved peers are rate-limited (200 messages and 2 MiB per second) before anything is
  decoded, their votes are dropped unverified unless they are validators, and their catch-up
  requests are answered at most every 5 s. Reserved peers have no limits, so strangers can't
  crowd out the validators' own vote exchange;
- undecodable messages, bad signatures, bad commits and bad catch-ups cost reputation, so the
  network layer drops and bans repeat offenders.

**Operator rule:** validators list each other in `--reserved-nodes` (they need each other's
votes). Nobody needs to reserve full nodes. Test: `silt/localnet/finality/observers.sh`
(one validator, three bootnode-only observers; prints finality and gossip bandwidth).

**RPC on a validator.** A validator refuses `--rpc-external`. That is upstream Substrate's
rule and intended: an external RPC on a block producer is a risk. If you must reach a
validator's RPC from outside its container, use `--unsafe-rpc-external --rpc-methods safe`
and publish the port on 127.0.0.1 only (W6's setup), or better, query a separate full node.

**Root CA certificates.** The node loads the system's root certificates at start for its
HTTPS clients (the drand beacon fetch) and exits with "no native root CA certificates found"
without them. On a plain Debian or Ubuntu host or image, install `ca-certificates`. The repo
Dockerfile's runtime images do.

### 6.6 Post-quantum accounts only (Lee, Dec 10)

**The rule:** the runtime refuses every signed transaction whose signer is not a post-quantum
account. It applies at genesis, on every chain this runtime runs (dev, local, A13, testnet,
mainnet).

| Signer | Result |
|---|---|
| Fixed ML-DSA-65 (profile 5), rotating ML-DSA-65 (4) | accepted |
| Falcon-512 / Falcon-1024, fixed (7 / 9) and rotating (6 / 8) | accepted |
| Silt v1 legacy ML-DSA-65 (11), the accounts migrated from v1 | accepted |
| Plain sr25519, ed25519, ecdsa (`MultiAddress::Id`, `Index`, `Address32`, `Address20`) | refused |
| Classical hashed sr25519 / ed25519 (v1 descriptor in `MultiAddress::Raw`) | refused |
| Unsigned and inherent extrinsics | unaffected |
| Derived accounts (multisig, proxy, pure proxy, pots) | unaffected: they never sign; their members do |

**How clients see it:**
- the refusal is `InvalidTransaction::Custom(28)` (`ClassicalSignerRefused` in
  `common/src/transaction_error.rs`). It comes before any signature or fee check, so a
  classical account that holds SILT is refused for its signer, not for fees ("Inability to pay
  some fees" is `Payment`, a different error);
- the metadata constant `HashedAccounts::ClassicalSignersAllowed` is `false`. SDKs and wallets
  read it to refuse a classical signer before submitting;
- `HashedAccounts.register` with a classical descriptor is filtered (`CallFiltered`): such an
  account could never sign, so its 0.1 SILT deposit would be stuck.

**Where:** `runtime/src/hashed_extrinsic.rs` (`CLASSICAL_SIGNERS_ALLOWED`, in `check`). The
ML-DSA, Falcon and legacy profiles reach the carrier signature (64 × `0x4d`) only through
`MultiAddress::Raw` with a valid post-quantum proof. An ordinary account id with the carrier
bytes is refused, even if the id equals a real post-quantum account
(`runtime/src/pq_only_tests.rs`).

**Why a constant, not a flag:**
- a storage flag could be switched back by sudo or a compromised steward key;
- a constant can only change through a runtime upgrade, which everyone can read first.

**Why no dev-only exception:** dev tooling would have needed classical keys only for `//Alice`.
The built-in chains instead fund post-quantum dev keys of the same names. So the rule is the
same everywhere, and there is no build that mainnet or testnet would have to refuse.

**Dev keys (TEST KEYS ONLY):**
- a dev URI (`//Alice`, `//One`, `//A13-3`, any `//a//b//c`) has the master seed
  `blake2_256("silt/dev-uri/v1" ‖ uri)` (`bittensor_core::keys::dev_uri_seed`). From there the
  key is derived exactly as a wallet's, as a fixed ML-DSA-65 account (no registration);
- the built-in chains (`dev`, `local`, `silt-local-*`, `silt-npos-single`, `silt-a13`) fund
  `//Alice`, `//Bob`, `//Charlie` (1,000,000 SILT each), `//Dave`, `//Eve`, `//Ferdie`
  (2,000 each), each seat owner (`//One`, …; 2,000) and on `silt-a13` `//A13-1..8`
  (10,000 each). Sudo is `//Alice`. The table is `node/src/chain_spec/dev_accounts.json`;
- the v1 legacy test account `5D6FeUc…ugsH` (seed `0x01..0x20`) is funded on all of them;
- scripts sign with `silt_pq` (`sdk/bittensor-core/examples/silt_pq.rs`,
  `silt/localnet/PQ-SIGNING.md`);
- anyone can recompute these seeds. Testnet and mainnet never fund them, and `genesis.py`
  refuses a classical key in any genesis role there (sudo, stewards, stash, testnet transfers).

**Why:** DESIGN.md says "post-quantum accounts only". A classical key that holds SILT is a key a
quantum attacker could take. The migration creates only legacy ML-DSA accounts, and v1 removed
sr25519 spending in v32, so no migrated balance is held by a classical key.

**Known limit:** `node-subtensor benchmark overhead` / `benchmark extrinsic` still build sr25519
transactions (`node/src/benchmarking.rs`), which the runtime now refuses. Silt's weights are
already measured; that tool needs a post-quantum signer before it is used again.

## 7. Cleanup list: places that assume the dropped items (read-only, for later)

**This fork (`silt-npos` and the other worktrees):**
- `pallets/seats`: `bond_seat`, probation, admission, committee draw, equal rewards,
  `import_founding_seat`, `FoundingDeadline` (commit `f731aa883` on `silt/v2-migration`),
  emergency key. `pallets/seats/README.md` "Founding seats".
- `silt/DESIGN.md`: "Consensus", "Founding seats: import v46 bonds" (the draft NPoS section
  supersedes them).
- `silt/PHASE3.md` 3.8 (founding seats) and 7 (emergency key); `silt/SAFEGUARD-SEATS.md`.
- **Branch `silt/safeguard-seat`** (`silt-safeguard`):
  - `53af18398` (safeguard seat, weighted voters, steward revoke);
  - `30fa29e4a`, `479d64acc` (doc);
  - `1f6c2b2d2` (`silt/localnet/safeguard/`).
  - Everything except the empty-database finding is obsolete.
- **On `silt/npos` itself:** `1550b8841`..`afdf4a5b1` (SAFEGUARD-SEATS.md). Keep `416c469c8`, a
  gossip fix.
- **Branch `silt/v2-migration`** (`silt-v2-migration`):
  - `silt/V2-MIGRATION.md` sections 3 (`bonds`, voting keys), 4 (`ScpBondedAt`,
    `ScpBondCustody`, `ScpVotingChange`, `ScpCurrentVotingKey` as carried), 5
    (`ScpBondCustody` check; keep it as a total only), 8 rules 3–5 (seat ED, founding seats,
    seat parameters, emergency key, declarations), 9 (`seats`, `seat_key_declarations`,
    `seat_keys`, `rehearsal_bonds`), 13 decisions 4–5, 15 (check 3 "Founding seat", setup
    steps 3 and 5);
  - `silt/migration/genesis.py` (founding seats, declarations, seat keys, rehearsal bonds,
    seats params), `export.py` (bond export; keep reading bonds only to return them to
    balances), `verify_v2.py` (seats, founding key windows), `tests/test_migration.py`,
    `rehearsal-accounts.md`;
  - `primitives/silt-consensus/src/v2_declaration.rs`, `node/src/v2_migration_cli.rs`
    (`sign-declaration-pop`, `declare`, `verify-declarations`), `node/src/seat_cli.rs`
    (seat-key generate stays);
  - commits `0580c799e` (declarations, CLI), `f731aa883` (founding fast path). `e1078e211`
    (hashed accounts on) and `9f1df69e8` (legacy signer) stay.
- **Branch `silt/siltcli-v2`** (`silt-subtensor-cli`):
  - `sdk/python/silt/cli/commands/seat.py` (`seat declare`, `seat status`),
    `sdk/python/silt/intents/seats.py`, `sdk/python/silt/error_descriptions/seats.py`, seat
    parts of `cli/main.py`, `cli/helpers.py`, `cli/context.py`, `client.py`, `_substrate.py`;
  - vectors `tests/unit/vectors/v2-seat-declaration-node.json` and `v2-seat-pop-node.json`;
  - `silt/SILTCLI-V2.md`;
  - commits `115ed18cb`, `6c188a0a5`, `f66b2116c`, `e98986942`. Do not release `seat declare`.
- **`silt-subtensor/silt/V2-LAUNCH.md`** (untracked): switch step 2 (bonds and voting keys
  exported) and step 3 ("Every v46 bond becomes a founding seat"); the table row
  `import_founding_seat`; decision 3 (starting seats); "Dec 15–18 … Founding seats register
  keys".

**Lee's main repo (`project-silt/silt`, `origin/main` `0b6d05e`):**
- `docs/founding-seat-grants.md` (and its html). **Urgent:** the grant window opens Dec 15.
- `docs/join.md` ("bond a founding seat from block 300,000"), `docs/silt-consensus.md`,
  `docs/security.md`, `GOVERNANCE.md`, `docs/tokenomics.md`, `docs/roadmap.md`, `ROADMAP.md`,
  `README.md`, `OVERVIEW.md`, `docs/README.md`, `docs/launch.md`, `docs/network.md`,
  `docs/exchange-integration.md`, `docs/subnet-guide.md`, `docs/browser-wallet.md`,
  `docs/siltcli.md`, `docs/review.md`.
- `docs/llms.txt`, `docs/site/llms.txt`, `docs/site/search-index.js`, `docs/build_site.py`, then
  rebuild `docs/site/*.html`.
- `substrate/clients/SILTCLI.md`, `substrate/clients/siltcli` and `sdk_wallet.py` (the v1
  `participate` bond command): stop recommending it. The v47 chain still accepts the bond, but
  v2 just returns it.
- `substrate/clients/RELEASE-STEWARDS.md`.

**Other repos:**
- `project-silt/project-silt.github.io` (siltnetwork.org; no local checkout found): consensus,
  security, governance, founding-seat pages and llms.txt.
- `project-silt/siltapp`: `index.html` (seat bond, 101 of 150, "Founding seats and the
  bridge"), `chain/milestones.mjs` (block 300,000 "Founding seats open"), `chain/v2.mjs`
  (reads `Seats::EligibleCount`).
- `silt-wallet-v2`: staking screens.

## 8. Staker auto-buy: removed (Dec 10)

Lee decided on Dec 10 to remove auto-buy entirely. Third parties can automate buying with bots
that use the order book like anyone else.

**Why.** The audit (AUDIT-V2.md, O-C1 and O-H2) showed that its price cap rested on the order
book's TWAP, which one tiny self-trade can set. Its slices were predictable, which invites
sandwiching. A protocol-run buyer that reads a price is exactly what DESIGN.md rules out: no
consensus, emission, reward or fee rule reads the alpha price. Off-chain bots carry their own
risk and need no protocol support.

**What went:**
- the pallet (`pallets/autobuy`, runtime index 40, never to be reused);
- the staking `RewardDivert` hook (payouts go straight to the payee, and the `payout_stakers`
  weight is upstream's again);
- the pot and its genesis ED;
- the proxy call group entry;
- the benchmarks and tests.

`silt/AUTOBUY-REMOVAL.md` lists every change.

## 9. Fees: SILT only

DESIGN.md (Lee, Dec 8) says transaction fees are paid in SILT only. The phase 2C code that
raises a short fee by selling the signer's alpha into resting bids is **still on this branch**:
- `pallets/transaction-fee/src/lib.rs` (withdraw that sells alpha);
- `pallets/orderbook/src/lib.rs` (`FeeMarket`, `do_fee_sale`, event `FeeAlphaSold`);
- `primitives/market-interface` (`FeeMarket`);
- `runtime/src/check_nonce.rs`;
- `runtime/tests/fees_in_alpha.rs` and `runtime/tests/alpha_only_coldkey_fees.rs`.

It is removed in this build with the smallest change. A signer short of SILT gets the normal
"cannot pay fees" error. The alpha-fee tests are deleted, and kept fee tests are updated.

## 10. Decisions for Lee

Answered Dec 10: 1 (exactly 1,000 SILT, no extra backing; and the guaranteed seat, decision
4 and deviation 28), 2 (auto-buy removed, section 8), 3 (no finality points; slashes
burned). Still open: 4.

1. **Validator control while the count is 1:** answered: Lee's genesis stash holds a
   guaranteed seat until it ends it (deviation 28).
2. **Auto-buy price cap:** answered: auto-buy is removed (section 8).
3. **Finality era points** (deviation 10) and **burning slashed SILT** (deviation 11): accept?
4. **Founding seat grants page** (window Dec 15): withdraw it, or reword it?
