# Silt v2 consensus: Polkadot's NPoS, starting with one validator

Status: design (Dec 9, 2026). Nothing here is built. Branch `silt/npos`, based on
`silt/phase3-consensus` at `afdf4a5b1`. Local only.

**Lee's final direction (Dec 9, 5:35 pm, binding):** plain Polkadot NPoS that starts with **one
validator, Lee's**, and grows through ordinary elections as people bond and nominate.
- Polkadot's pallets are used as close to verbatim as possible.
- The phase-3 post-quantum engine produces blocks and finalizes them.
- `EraPayout` pays exactly 0.25 SILT/block, all of it to staking.
- The 2-of-3 stewards can cancel slashes until day 90, then nobody can.
- **Dropped:**
  - founding-seat bonding at block 300,000;
  - the v1 bond import;
  - `siltcli seat declare` as a public release;
  - the fading ballast;
  - the inflow cap;
  - the safeguard seat.

  Nobody has bonded on v1, so only balances migrate.

This replaces the seat design (DESIGN.md "Consensus", "Founding seats"), SAFEGUARD-SEATS.md
and the two earlier drafts of this file (`0596c24d5`, `ef5fff32d`).

Credit: `pallet-staking`, `pallet-session`, `pallet-offences`, `pallet-bags-list`,
`frame-election-provider-support` and `sp-npos-elections` are Parity's polkadot-sdk
(Apache-2.0). They are used unchanged at the fork's pinned revision. The research behind them is
the Web3 Foundation's. Block production and finality are phase 3's Silt slots and Silt
finality, modelled on Aura and GRANDPA.

Paths `sdk/…` are in the cargo git checkout `polkadot-sdk-778d4d407c7beeae/cacb431/` (Docker
volume `silt-subtensor-git`).

## 1. Can it ship by Dec 16?

**No.** A one-validator genesis removes some work: there is no multi-validator genesis, no bond
migration and no declarations. But the work that takes time is still there: wiring staking and
session into the engine, and the tests that prove elections can safely add validators.

**Estimate:** about **5 to 6 build days, then about 4 days of testing**. Code could be complete
around Dec 15 to 16 at best. The six-node tests and the 24-hour long run would finish around
Dec 20 to 21. Allowing for the fixes testing always finds, the realistic date is late December
to early January.

**Machine limits:**
- Only one cargo container runs at a time.
- The phase-3 long run (`silt-p3-*`) holds the shared target volume and about 6 GB.
- NPoS builds use their own volume (`silt-npos-target`) with `-m 1500m` and one job.
- Linking the node needs more than 1.5 GB, so release builds wait until the long run ends.
- Builds and network tests can't overlap.

### 1.1 Work list

| # | Work | Days |
|---|---|---|
| 1 | Runtime: add classic `pallet-staking`, `pallet-session` + `historical`, `pallet-offences`, `pallet-bags-list`, on-chain sequential Phragmén. Configs, hold reason, bag thresholds for 9-decimal SILT (`sdk/substrate/utils/frame/generate-bags`), genesis presets with one validator | 1.5 |
| 2 | Engine behind session: `SessionHandler`, set changes from session, leader from the session set, slot-based `ShouldEndSession`, key registry + `set_validator_key` wrapper, era points, offences into `pallet-offences`, 48 h stall trigger. Remove seat economics (bond, probation, admission, committee draw, equal rewards, emergency key, founding seats) | 1.5 |
| 3 | `EraPayout` from the subsidy and fee pot; `Reward` handler paying from the pot; conservation tests | 1 |
| 4 | No-governance plumbing: call filter, steward origin ending at block 2,592,000, validator-count rule (section 3), sudo-removal hook additions | 0.5 |
| 5 | Signing watermark next to the key (section 6.3), which also fixes the empty-database double vote | 0.5 |
| 6 | Node chain specs (`dev`, `local`, `silt-local-fast`, `silt-local-long`), key CLI, RPC. Migration tools: drop seats and bonds, add the one validator (balances only) | 0.5 |
| 7 | Benchmarks: on-chain election and `payout_stakers` at full size against the 2.5 s block limit | 0.5 |
| 8 | Runtime tests: count rule, election, payout, slashing + deferral, steward cancel before and after day 90, filters, stall trigger | 1 |
| 9 | Six-node tests: start with 1 validator; candidates bond and nominate, and the set grows 1 → 4 → more; set handover each time; double-sign slashing of a validator and its nominators; deferral and steward cancel; one of 4 offline (finality continues), two of 4 offline (stall, then trigger); single validator down and back; fenced standby handover; empty-database restart | 2 elapsed |
| 10 | 24-hour long run with the set growing during the run, then the dress rehearsal | 2 elapsed |
| 11 | siltcli-v2 and wallet staking commands (other sessions, in parallel) | 1–2 |

### 1.2 Paths

**A. Recommended: start v2 a little later, with NPoS in genesis.**
- The v47 fallback runs past block 400,000. That is founder-only finality, which is already
  "one validator, Lee's". It mints no new SILT, and operators have nothing to do.
- v2 switches at a later height once the tests pass. The migration tools work at any height.
- The 90-day clock starts at v2 genesis, so the steward window and the one reserve upgrade stay
  intact.
- Costs:
  - no subsidy in the gap (the schedule simply resumes);
  - subnets and the order book wait;
  - the public dates move by about two to three weeks.

**B. Possible now, still not recommended: launch Dec 19 on the phase-3 engine with Lee's single
seat, then switch to staking by the one upgrade.**
- With one validator and no bonds, the upgrade's migration is small: one seat becomes one stash
  with validator intent and a session key.
- It is still a consensus change on a live chain, with a node release that must support both
  modes before the upgrade. It uses up the only reserve upgrade.
- If it fails after day 90, only a hard fork helps.
- Phase-3 `bond_seat` would have to be blocked at launch (call filter) so that no seats appear.
- Only consider it if a v2 launch on Dec 19 is worth that risk.

## 2. What is copied from Polkadot

- **Pallets:** classic `pallet-staking` (`sdk/substrate/frame/staking`), not `staking-async`;
  `pallet-session` with `historical` (`sdk/substrate/frame/session`); `pallet-offences`;
  `pallet-bags-list` as the voter list; `frame-election-provider-support` and
  `sp-npos-elections`.
- **Bonding:** stash, `bond`, `bond_extra`, `unbond`, `rebond`, `withdraw_unbonded`. 32
  unlocking chunks. **28-era unbonding**, slashable until withdrawn.
- **Nominations:** up to **16 targets**. `chill`, `chill_other`, `kick`.
- **Eras:** 6 sessions per era. A session is 4 hours, so an era is 24 hours.
- **Election:** sequential Phragmén. Exposures are paged (512 per page). History depth is 84
  eras.
- **Rewards:** era points (20 per authored block). The era reward is split across validators by
  points. Each validator takes its commission, then the rest goes pro rata to its exposure.
  `payout_stakers` is permissionless.
- **Slashing:**
  - double-signing slashes `min((3k/n)², 1)`, where `k` is the number of offenders out of `n`
    validators in the session (`sdk/substrate/frame/grandpa/src/equivocation.rs:103`,
    `sdk/substrate/frame/babe/src/equivocation.rs:93`);
  - nominators are slashed by their exposure, and slashing spans take the maximum, not the sum;
  - slashed validators are chilled and nominations withdrawn
    (`sdk/substrate/frame/staking/src/slashing.rs:30-48`);
  - every slash is deferred **27 eras** so it can be cancelled before it lands;
  - part of the slash goes to the reporter (`SlashRewardFraction` 10%).
- **Disabling:** `UpToLimitWithReEnablingDisablingStrategy`. No offline slashing; Polkadot
  removed ImOnline.
- **Finality weight:** equal per validator, as in GRANDPA. The threshold is
  `n − floor((n − 1)/3)`.

Relay-chain values (4 h sessions, 6 per era, 28 and 27 eras, 84 history, 16 nominations, 512
page size) come from the polkadot-fellows runtimes, which are not in this checkout. Westend is
(`sdk/polkadot/runtime/westend/src/lib.rs:733-743`, with test values).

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

### 3.2 Validator-count rule (no governance needed)

At every era start, the runtime writes `ValidatorCount` before staking plans the election
(a thin `SessionManager` wrapper; `ValidatorCount` is a public storage value,
`sdk/substrate/frame/staking/src/pallet/mod.rs:392`):

```
c      = eligible candidates: stashes with validator intent, self-bond ≥ MinValidatorBond
         (100 SILT), a registered session key, not chilled, not slashed in the last 28 eras
prev   = the size of the set elected last era
target = 1                                            if c < 4
       = min(c, 100, max(4, prev + ceil(prev / 6)))   otherwise
```

- It is a pure function of chain state, so it needs no governance after day 90.
- It stays at **1 until 4 candidates exist**, then jumps to 4, so the set never sits at 2 or 3
  (3.1).
- After that it grows by **at most a sixth per day**: 4, 5, 6, 7, 9, 11, 13, 16, 19, 23, 27,
  32, 38, 45, 53, 62, 73, 86, 100, about 18 days from 4 to 100 if there are enough candidates.
  It never exceeds the number of candidates, and it is capped at 100 (`MaxValidatorSet`).
- If candidates later drop below the target (chilled or slashed), the election simply elects
  all eligible candidates. Polkadot's Phragmén elects up to `ValidatorCount`.
  `MinimumValidatorCount` is 1, so a small set never stops the era.
- If `c` falls below 4 again, the target returns to 1. The single seat goes to the
  most-backed candidate.

**Why rate-limit the growth:** Polkadot has no limit, but its governance sets the count. Silt
has no governance after day 90. A sudden jump to many places would let someone who prepared many
cheap candidates fill the new places at once. A sixth per day keeps at least five-sixths of
yesterday's set in today's.

**What protects the single place before 4 candidates exist:** Phragmén gives the one place to
the most-backed candidate. Lee's validator keeps it only while it has the most backing. So
**Lee should bond and nominate his validator with a large stake at genesis.** That is a plain
Polkadot nomination with no special rule, and it means an attacker needs more SILT behind a
candidate than Lee has. When the set grows to 4, the other 3 places go to whoever has the most
backing. If few independent candidates exist, those places are cheap. Lee (and anyone)
nominating trusted independent candidates is the Polkadot way to keep them honest.

## 4. Deviations from Polkadot

Every difference, with the reason. Anything not listed is Polkadot's.

| # | Item | Polkadot | Silt | Why |
|---|---|---|---|---|
| 1 | Block production | BABE (sr25519 VRF) | Phase-3 Silt slots: one ML-DSA-65-signed leader per 3 s slot, drawn deterministically from the session's validators (disabled ones skipped, unless that would leave no leader) | Post-quantum; no sr25519, no VRF |
| 2 | Finality | GRANDPA with ed25519 | Phase-3 Silt finality: the `finality-grandpa` state machine with ML-DSA-65 votes and checkpoints noted on chain. Equal weights | Post-quantum. Same protocol |
| 3 | Session keys | App-crypto keys from `author_rotateKeys` in the node keystore | One key, `silt`: the 32-byte hash of an ML-DSA-65 key. The full key and proof of possession are in the engine's key registry. Set through the `set_validator_key` wrapper. The node signs from its own seat keystore | The keystore can't hold ML-DSA keys, and app-crypto has no ML-DSA type (5.1) |
| 4 | Slot and session length | 6 s blocks; 4 h sessions (2,400 slots) | 3 s slots; **4,800 slots** per session; 6 sessions = 24 h | Same wall-clock time. Counted in slots, like BABE epochs |
| 5 | Election provider | `pallet-election-provider-multi-phase` (off-chain miners, governance fallback) | `onchain::OnChainExecution<SequentialPhragmen>` (`sdk/substrate/frame/election-provider-support/src/onchain.rs:58`) for genesis and every era; snapshot bounded (22,500 voters, lowered if the benchmark needs it) | Multi-phase's emergency path is Root-only; a set of at most 100 fits an on-chain solve. Same algorithm |
| 6 | Validator count | Set by governance | The rule in 3.2: 1, then 4 or more, growing at most a sixth per era, capped at 100 and at the candidate count | Start with one; no governance after day 90; never stop at 2 or 3 |
| 7 | Era payout | Inflation curve; part to treasury | `EraPayout` returns exactly the subsidy minted in the era plus the era's fees (and recovered leftovers), remainder 0. `MaxStakedRewards` unset | Fixed 0.25 SILT/block, all to staking |
| 8 | Minting | Lazy at `payout_stakers`; unclaimed rewards never minted | Subsidy minted per block into the reward pot as today (`halving.rs`, `SiltMinted`). Payouts come out of the pot. Rewards unclaimed after 84 eras, and dust, roll into the next era | Keeps the exact supply accounting; no burn of emission |
| 9 | Fees | 80% treasury, 20% and tips to the author | All fees and tips to the reward pot | No treasury; all to staking |
| 10 | Era points for finality | Blocks and parachain work only | Plus `20 × (blocks since the previous noted checkpoint) / (validators in set)` to each signer of a noted checkpoint | No parachain work here; without it, a validator that never votes is paid in full |
| 11 | Slash destination | Treasury (minus the reporter's share) | Burned (minus the reporter's share) | No treasury; nobody profits from a slash |
| 12 | Cancelling a deferred slash | Governance | 2-of-3 stewards until v2 block 2,592,000, then nobody | No governance after day 90 |
| 13 | Root and admin staking calls | Governance, forever | Blocked or time-limited (5.5) | Every parameter is final or a formula by day 90 |
| 14 | Stall recovery | Root `pallet_grandpa::note_stalled` | Automatic after 48 h with no noted checkpoint: a forced change to the session's validators that produced a block in the last 4 h, only if they are more than half the set. Phase 3's emergency key is removed | No governance; without it a set with more than a third offline could stall forever. "More than half" stops both sides of a split from forcing a set |
| 15 | Offence key-ownership proofs | Trie proofs against `historical` roots | The engine's own set history (168 sets = 28 days of sessions; keys kept forever). `historical` still gives `IdentificationTuple` (`UnitIdentificationOf`) | Simpler; phase 3 already keeps this history |
| 16 | Staking configs | Governance (`set_staking_configs`) | Fixed in genesis: `MinNominatorBond` 1 SILT, `MinValidatorBond` 100 SILT, `MinCommission` 0, `MaxValidatorsCount` 1,000, `MaxNominatorsCount` 50,000, `ChillThreshold` 90% | No governance; sized for a 100,000 SILT supply |
| 17 | Signing watermark | Node keystore only; slashing protection is the operator's job | The node refuses to sign anything at or below a watermark stored next to the key (6.3) | Makes the empty-database double vote impossible and makes a standby handover safe |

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
- Era points:
  - 20 to the author's stash in `on_initialize`;
  - finality points to the checkpoint signers when `note_finality` lands.

### 5.3 Offences into slashing

- Phase 3's block and vote equivocation proofs stay, checked in `validate_unsigned` and reported
  by nodes automatically.
- On dispatch the engine finds the offender's stash and session from its set history and builds
  `SiltBlockEquivocationOffence` or `SiltVoteEquivocationOffence`. These are copies of BABE's
  and GRANDPA's offences: IDs `*b"silt:blk-equivoc"` / `*b"silt:vot-equivoc"`, and
  `slash_fraction = (3k/n)²`.
- It then calls `pallet_offences::report_offence`. The reporter is the block author's stash.
- `pallet_offences`:
  - `IdentificationTuple = historical::IdentificationTuple<Runtime>`;
  - `OnOffenceHandler = Staking` (`sdk/substrate/frame/staking/src/pallet/impls.rs:1745`).
- From there everything is Polkadot: spans, nominator slashes, the 27-era deferral, chilling and
  disabling.
- `T::Slash` burns and lowers `TotalIssuance`. The offender's keys are banned in the registry.

### 5.4 EraPayout and fees

- **Unchanged:** each block, the halving schedule mints the subsidy into the reward pot, and
  `SiltMinted` keeps the cap exact. Fees and tips go to the pot too. The pot records each era's
  inflow.
- **`era_payout` returns `(EraInflow[era] + Recovered, 0)`.** `Recovered` is the pot balance −
  ED − everything still owed to the last 84 eras. When an era expires, its unclaimed part is
  dropped from what is owed, so it is paid again in a later era.
- **Payout:** staking mints each payout and passes the total to `T::Reward`
  (`sdk/substrate/frame/staking/src/pallet/impls.rs:393`). Silt's handler burns the same amount
  from the pot. A payout is therefore a transfer, and issuance stays exact.
- **Invariant (tested):** minted + fees = paid + pot − ED, every block.

### 5.5 Governance calls and day 90

The steward origin is `EnsureSignedBy` the 2-of-3 steward multisig account (the sudo account)
**and** `block < 2,592,000`. It is a custom origin, not a `pallet-collective`. A collective adds
proposals, voting and Root-only membership changes. The multisig already exists and the wallets
can already sign for it.

| Staking call (index) | Polkadot | Silt |
|---|---|---|
| `set_validator_count` 9, `increase_validator_count` 10, `scale_validator_count` 11 | Root | Blocked; the rule in 3.2 owns the count |
| `force_no_eras` 12, `force_new_era` 13, `force_new_era_always` 16 | Root | Sudo until 2,592,000. The sudo-removal hook resets `ForceEra` to `NotForcing` |
| `set_invulnerables` 14, `force_unstake` 15, `set_staking_configs` 22, `set_min_commission` 25, `deprecate_controller_batch` 28, `migrate_currency` 30, `manual_slash` 33 | Root / Admin / Signed | Blocked always |
| `cancel_deferred_slash` 17 | Admin | Stewards until 2,592,000, then nobody |
| `restore_ledger` 29 | Admin | Stewards until 2,592,000 (repairs a ledger from on-chain holds) |
| Everything signed (`bond`, `nominate`, `validate`, `payout_stakers*`, `chill_other`, …) | Signed | Unchanged |

The sudo-removal hook at block 2,592,000 also:
- resets `ForceEra`;
- clears `Invulnerables`;
- cancels Root-origin schedules;
- exits safe mode.

### 5.6 Genesis

- **Balances:** from the v1 export, unchanged (V2-MIGRATION.md). Any 10 SILT bond that does
  exist at the halt (bonding is still possible on v47 after block 300,000) is simply returned
  to the account's free balance. `genesis.py` rule 1 already adds the bond to the balance.
- **Staking:**
  - `validator_count` 1, `minimum_validator_count` 1, `invulnerables` [],
    `force_era` NotForcing, `slash_reward_fraction` 10%;
  - min bonds 1 and 100 SILT, and the counts from deviation 16;
  - `stakers`: Lee's stash `(stash, self_bond, Validator)`. Optionally Lee's other accounts as
    nominators of it (decision 2).
- **Session:** `keys = [(stash, stash, SiltSessionKeys { silt: KeyHash })]`. The engine's
  genesis registers the full key.
- **The key in the repo:** chain specs and tests use a placeholder test key (dev seed
  `//Lee-Validator`). The mainnet key is generated by Lee on his validator machine and goes
  only into the mainnet `params.json` as a public key. Nothing is ever read from his key
  folders.
- **Sudo:** the steward multisig, removed at block 2,592,000.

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

**Code change (work item 5): a signing watermark next to the key.**
- The seat keystore keeps `mldsa65-<KeyHash>.watermark` beside the seed, holding the highest
  sealed slot and the highest `(set_id, round, phase)` voted.
- It is written and fsync'd **before** every signature, as the vote journal already is.
- The node refuses to sign at or below the watermark.
- **A key with no watermark file refuses to sign** unless the node is started once with an
  explicit `--first-use-of-key` flag.

**Why this fixes the empty-database bug.** The safeguard test (`silt/localnet/safeguard/RESULTS.md`)
found that a node restarted on an empty database during a stall lost its vote journal. It
voted again in rounds it had already voted in, and was slashed. The watermark lives with the
key, not in the chain database, so wiping the database no longer wipes the memory of what the
key has signed. On restart the voter starts above the watermark round.

**Handover runbook (standby takes over):**
1. **Fence the primary.** Confirm it is down. Stop and disable its service. If it can't be
   reached, power it off through the provider's console, and detach or snapshot its disk.
   Never skip this step.
2. **Move the key and its watermark together.** Take them from the primary's disk (mount the
   detached volume, or use a fresh snapshot), not from an old backup. A stale watermark is
   dangerous.
3. **If the primary's disk can't be read,** start the standby with `--skip-signing-for 10m`.
   For 10 minutes it signs nothing; after that it seals only new slots. Slots are wall-clock, so
   seals can never collide with anything the dead primary signed. It votes only in rounds above
   the highest round seen in any commit or justification on the network, plus a margin of 100.
   Without the primary nobody else can have voted for that key, so this is safe.
4. **Start** the standby with the key. The doppelganger check (66 s listen, probe slot) is a
   last safety net: if the primary was in fact still running, the standby refuses to sign.
5. **Never bring the old primary back with the key.** Wipe its keystore before it rejoins as a
   keyless node.

Test it in the six-node run:
- handover with the disk readable;
- handover with the disk unreadable;
- a deliberate attempt with the primary still running, which must be refused by the
  doppelganger check;
- an empty-database restart, which must not double-vote.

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

## 8. Decisions for Lee

1. **Timing:** path A (v47 fallback, which is already one validator, until NPoS passes its long
   run, likely late December to early January) or path B (Dec 19 on the phase-3 engine, staking
   by the one upgrade)?
2. **Lee's genesis stake:** how much SILT to bond behind his validator at genesis. While there is
   one place, it goes to whoever has the most backing.
3. **Founding seat grants page** (window Dec 15): withdraw it, or reword it as "help to run a
   validator candidate"?
4. **Finality era points** (deviation 10) and **burning slashes** (deviation 11): accept?
5. **Standby:** accept the cold standby with fenced handover (6.3), and the signing-watermark
   code change?
