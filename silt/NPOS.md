# Silt v2 consensus: Polkadot's NPoS, adjusted for Silt

Status: design (Dec 9, 2026). Nothing here is built. Branch `silt/npos`, based on
`silt/phase3-consensus` at `afdf4a5b1`. Local only.

**Lee's direction (Dec 9, second message, binding):** don't design our own NPoS. Copy
Polkadot's NPoS as close to verbatim as possible, and change only what Silt needs:
- post-quantum keys;
- a fixed 0.25 SILT/block emission, all of it to staking;
- no governance after day 90;
- a small start of about 7 validators;
- the v1 bond migration.

This replaces the seat design (DESIGN.md "Consensus"), the founder safeguard seat
(SAFEGUARD-SEATS.md), and this file's first draft (own staking pallet, commit `0596c24d5`).

Credit: `pallet-staking`, `pallet-session`, `pallet-offences`, `pallet-bags-list`,
`frame-election-provider-support` and `sp-npos-elections` are Parity's polkadot-sdk
(Apache-2.0). They are used unchanged, from the fork's pinned revision. The research behind
them is the Web3 Foundation's (NPoS, Phragmén, slashing). Block production and finality are
phase 3's Silt slots and Silt finality, modelled on Aura and GRANDPA.

All file paths below are in the cargo git checkout
`polkadot-sdk-778d4d407c7beeae/cacb431/` (Docker volume `silt-subtensor-git`), shortened to
`sdk/`.

## 1. Can it ship by Dec 16?

**No.** The estimate is about **6 to 8 build days plus about 4 days of testing** on this
machine. The earliest believable finish is about Dec 21 to 23, and early January is realistic.
The Dec 15 go/no-go and the Dec 19 switch at block 400,000 (V2-LAUNCH.md) can't be met with
NPoS in genesis without skipping the multi-node long run. This chain can't be fixed after
day 90, so skipping that is not acceptable.

Why it is shorter than the first draft's 8 to 10 days: Polkadot's pallets already do bonding,
elections, rewards and slashing. The work is wiring, plus the Silt-specific pieces.

### 1.1 Work list

| # | Work | Days |
|---|---|---|
| 1 | Runtime: add `pallet-staking` (classic), `pallet-session` with `historical`, `pallet-offences`, `pallet-bags-list`, on-chain election provider. Configs, hold reason, bag thresholds for 9-decimal SILT (`sdk/substrate/utils/frame/generate-bags`), genesis presets | 1.5 |
| 2 | Seats pallet becomes the engine behind session: `SessionHandler`, set changes from session, leader from the session set (skipping disabled validators), slot-based `ShouldEndSession`, key registry and `set_validator_key` wrapper, era points, offence types into `pallet-offences`, automatic stall trigger. Remove seat economics | 2 |
| 3 | `EraPayout` from the existing subsidy and fee pot; `Reward` handler that pays from the pot; leftover recovery; conservation tests | 1 |
| 4 | No-governance plumbing: call filter, steward origin that ends at block 2,592,000, validator-count formula hook, sudo-removal hook additions | 0.5 |
| 5 | Node: chain specs (`dev`, `local`, `silt-local-fast`, `silt-local-long`) with staking genesis, key CLI, RPC | 0.5 |
| 6 | Migration tools (`silt/migration/`): staking and session genesis from v1 bonds and declarations; rerun the account test | 1 |
| 7 | Weights: benchmark the on-chain election and `payout_stakers` at full size in wasm against the 2.5 s block limit | 0.5 |
| 8 | Runtime tests: election, payout, slashing and deferral, steward cancel before and after day 90, filters, validator-count formula, stall trigger | 1 |
| 9 | siltcli-v2 and wallet staking commands (other sessions, in parallel) | 1–2 |
| 10 | Six-node tests: phase-3 T1–T9 again, plus elections and set changes, double-sign slashing of validator and nominators, deferral and steward cancel, 2 of 7 offline, 3 of 7 offline then stall trigger, unbonding | 2 elapsed |
| 11 | 24-hour long run, then the dress rehearsal | 2 elapsed |

**Machine limits:**
- One cargo container at a time.
- The phase-3 six-node long run (`silt-p3-*`) still holds the shared target volume and about 6
  GB of memory.
- NPoS builds must use their own volume (`silt-npos-target`) with `-m 1500m` and one job.
- Linking the node needs more than 1.5 GB, so release builds have to wait until the long run
  ends, or run at a larger limit after it.
- Builds and network tests can't overlap. That is why the days run in series.

### 1.2 Paths

**A. Recommended: start v2 later, with Polkadot NPoS in genesis.**
- The v47 fallback runs past block 400,000: founder-only finality, no new SILT, nothing for
  operators to do. This is V2-LAUNCH.md's planned no-go path.
- v2 switches at a later height once the work above passes. The migration tools work at any
  height. The 90-day clock starts at v2 genesis, so the steward window and the one reserve
  upgrade stay intact.
- Costs:
  - the subsidy pauses in the gap (those heights mint nothing; the schedule resumes);
  - subnets and the order book wait;
  - the public dates move.

**B. Not recommended: launch Dec 19 on the phase-3 engine with a fixed set, and add staking
by the one upgrade.**
- Adding `pallet-staking` and `pallet-session` to a live chain needs a hand-written migration:
  - set up ledgers, session keys, the current era and exposures;
  - switch the engine from seats to session in the same upgrade;
  - ship node code that understands it before the upgrade.
- If anything goes wrong after day 90, only a hard fork helps. It also uses up the only reserve
  upgrade.

**C. Rejected: launch the seat design as built.** It contradicts Lee's Dec 9 direction, and it
would publicly promise permanent, equal-share seats.

## 2. What is copied from Polkadot unchanged

- **Pallets:** `pallet-staking` (classic, `sdk/substrate/frame/staking`), not
  `staking-async`. `pallet-session` (`sdk/substrate/frame/session`), with `historical`.
  `pallet-offences` (`sdk/substrate/frame/offences`). `pallet-bags-list` as the voter list.
  `frame-election-provider-support` and `sp-npos-elections`.
- **Bonding:** stash accounts, `bond`, `bond_extra`, `unbond`, `rebond`, `withdraw_unbonded`.
  At most 32 unlocking chunks. **28-era unbonding.** Slashable until withdrawn.
- **Nominations:** up to **16 targets** (`FixedNominationsQuota<16>`). `chill`, `chill_other`
  with a chill threshold, `kick`.
- **Eras and sessions:** **6 sessions per era**. A Polkadot session is 4 hours, so an era is
  24 hours (deviation 4 gives the length in slots).
- **Election:** sequential Phragmén, run on chain from a bounded snapshot. Exposures are paged
  (`MaxExposurePageSize` 512). `HistoryDepth` is 84 eras.
- **Rewards:** era points (**20 per authored block**). The era reward is split across
  validators by points. Each validator takes its commission, then the rest goes pro rata to
  its exposure, self-stake included. `payout_stakers` and `payout_stakers_by_page` are
  permissionless, so anyone can trigger a payout. Payee choice (Staked, Stash, Account) is as
  in Polkadot.
- **Slashing:**
  - the standard offence formula for equivocation is `min((3k/n)², 1)`, with `k` offenders out
    of `n` validators in the session (`sdk/substrate/frame/grandpa/src/equivocation.rs:103`,
    `sdk/substrate/frame/babe/src/equivocation.rs:93`);
  - nominators are slashed by their exposure;
  - slashing spans cap it at the maximum per span, not the sum;
  - slashed validators are chilled and nominations are withdrawn
    (`sdk/substrate/frame/staking/src/slashing.rs:30-48`);
  - `SlashDeferDuration` is **27 eras**, so a slash can be cancelled before it lands;
  - part of each slash goes to the reporter (`SlashRewardFraction`).
- **Disabling:** `UpToLimitWithReEnablingDisablingStrategy` (at most a third disabled), as on
  Westend (`sdk/polkadot/runtime/westend/src/lib.rs:539`).
- **No offline slashing.** Polkadot removed ImOnline. An offline validator earns no points and
  so loses pay.
- **Finality weight:** **equal per validator**, as in GRANDPA. A block is final with
  `n − floor((n − 1)/3)` precommits. With 7 validators that is 5: no single key can finalize,
  and 2 of 7 offline doesn't stop finality.

The Polkadot relay-chain values above (4-hour sessions, 6 per era, 28/27 eras, 84 history, 16
nominations, page size 512, sequential Phragmén) come from the polkadot-fellows runtimes. They
are not in this checkout, which only has Westend (a test network with shortened values:
`SessionsPerEra` 6, `BondingDuration` 2, `SlashDeferDuration` 1, lines 733–737).

## 3. Deviations from Polkadot

Every change from Polkadot behaviour, with the reason. Anything not listed here is Polkadot's.

| # | Item | Polkadot | Silt | Why |
|---|---|---|---|---|
| 1 | Block production | BABE (sr25519 VRF) | Phase-3 Silt slots: one ML-DSA-65-signed leader per 3 s slot, chosen deterministically from the session's validators, skipping disabled ones | Post-quantum. No sr25519, no VRF (adjustment 1) |
| 2 | Finality | GRANDPA, ed25519 votes | Phase-3 Silt finality: GRANDPA's `finality-grandpa` state machine, ML-DSA-65 votes, checkpoints noted on chain | Post-quantum (adjustment 1). Same protocol and equal weights |
| 3 | Session keys | `impl_opaque_keys!` of app-crypto keys (babe, grandpa, para…), made by `author_rotateKeys` in the node keystore | One key, `silt`: a 32-byte hash of an ML-DSA-65 key. The full key and its proof of possession live in the engine's key registry. Set through a Silt wrapper call. Keys are generated by the node's own seat keystore (`seat-key generate`), not `author_rotateKeys` | The keystore can't hold ML-DSA keys, and app-crypto has no ML-DSA type (4.1) |
| 4 | Slot and session length | 6 s blocks; 4 h sessions (2,400 slots); era 24 h | 3 s slots; **4,800 slots** per session; still 6 sessions = 24 h | Same wall-clock times at Silt's slot time. Counted in slots, like BABE epochs, so empty slots don't stretch them |
| 5 | Election provider | `pallet-election-provider-multi-phase`: off-chain miners, signed and unsigned phases, governance fallback | `onchain::OnChainExecution<SequentialPhragmen>` (`sdk/substrate/frame/election-provider-support/src/onchain.rs:58`) for both the genesis and the regular election. Snapshot bounded (22,500 voters, Polkadot's `MaxElectingVoters`, lowered if the benchmark needs it) | Multi-phase's emergency path is Root-only (`set_emergency_election_result`), and its miners need off-chain workers and deposits. Silt's set is small (≤ 100), so the on-chain solver fits a block. Same algorithm, same result |
| 6 | Validator count | Set by governance (`set_validator_count`, …), several hundred | **`min(100, 7 + floor(era / 3))`**: 7 at genesis, +1 every 3 days, 100 at about day 279. Written into `ValidatorCount` at every era start. `MaxValidatorSet` 100. `MinimumValidatorCount` 4 | Small start (adjustment 4). It must be a formula because nobody can change it after day 90 (adjustment 3) |
| 7 | Era payout | Inflation curve (`pallet-staking-reward-curve`) by staking rate; part to treasury | `EraPayout` returns **exactly the SILT subsidy minted in that era plus the era's fees**, and 0 remainder. Nothing to a treasury. `MaxStakedRewards` unset (100%) | Fixed emission, all to staking (adjustment 2) |
| 8 | When rewards are minted | Minted lazily at `payout_stakers`. Unclaimed rewards after 84 eras are never minted | The subsidy is minted each block into the reward pot, as today (`halving.rs` + `SiltMinted` cap). Payouts are paid out of the pot. Rewards unclaimed after 84 eras, and rounding dust, roll into the next era's payout | Keeps the existing exact supply accounting. Lee: no burn, all emission to staking (4.4) |
| 9 | Fees | 80% treasury, 20% (and tips) to the block author | All fees and tips into the reward pot, paid out by era | Adjustment 2, no treasury. Phase 3 already routes fees to the pot |
| 10 | Era points for finality | Points for blocks (20) and for parachain work; none for GRANDPA votes | Also **points for signing finality**: each signer of a noted finality checkpoint gets `20 × (blocks since the previous noted checkpoint) / (validators in the set)` | Silt has no parachain work. Without this, a validator that never votes would be paid in full. The formula makes voting worth about as much as producing blocks |
| 11 | Slash destination | Treasury (minus the reporter's share) | **Burned** (minus the reporter's share) | No treasury. Burning means nobody profits from a slash |
| 12 | Who can cancel a deferred slash | Governance (`AdminOrigin`) | The **2-of-3 steward multisig until v2 block 2,592,000**, then nobody. Slashes are still deferred 27 eras | Adjustment 3 (4.5) |
| 13 | Root and admin staking calls | Governance can use all of them forever | Permanently blocked by the runtime call filter from genesis, except a few allowed only to sudo or the stewards until block 2,592,000 (4.5) | Adjustment 3: every parameter final or a formula |
| 14 | Stall recovery | Governance calls `pallet_grandpa::note_stalled` (Root), forcing a change to the next session's set | Automatic, no key: after **48 h** with no noted checkpoint, the engine forces a change to the current session's validators minus those that produced no block in the last 4 h, only if those kept are **more than half** of the set. At most once per 48 h of stall. Phase 3's emergency key is removed | No governance after day 90. Polkadot also doesn't chill offline validators, so without this a set with more than a third offline could stall forever. "More than half" stops both sides of a network split from each forcing a set |
| 15 | Key-ownership proofs in offence reports | Trie proofs against `historical` session roots (`KeyOwnerProofSystem`) | The engine resolves offenders from its own set history: 168 sets, which is 28 days of 4-hour sessions, with every key kept forever. `historical` is still used for `IdentificationTuple` (`UnitIdentificationOf`) | Simpler, and phase 3 already keeps this history. The window covers the 28-era bonding duration |
| 16 | Bonding minimums and counts | Set by governance (`set_staking_configs`) | Fixed in genesis: `MinNominatorBond` 1 SILT, `MinValidatorBond` 100 SILT, `MinCommission` 0, `MaxValidatorsCount` 1,000, `MaxNominatorsCount` 50,000, `ChillThreshold` 90% | Adjustment 3. Sized for a 100,000 SILT supply. Polkadot's DOT amounts don't translate |
| 17 | Genesis staking | Chain spec | Built from the v1 export: founding bonds and declared keys (section 6) | Adjustment 5 |

Polkadot features that Silt **doesn't use**: BABE, GRANDPA (the pallet), ImOnline (Polkadot
dropped it too), authority discovery, parachains, beefy, treasury, nomination pools, fast
unstake, delegated staking, governance (OpenGov), and `pallet-authorship`. Era points are
reported straight from the engine through `RewardsReporter::reward_by_ids`
(`sdk/substrate/frame/staking/src/pallet/impls.rs:1729-1737` shows the 20 points Polkadot
gives per block).

## 4. How it fits together

### 4.1 (a) An ML-DSA-65 key in pallet-session

What session requires (`sdk/substrate/frame/session/src/lib.rs`):
- `Config::Keys: OpaqueKeys + Member + Parameter + MaybeSerializeDeserialize` (line 436).
- `OpaqueKeys` (`sdk/substrate/primitives/runtime/src/traits/mod.rs:1881`) only asks for
  `key_ids()`, `get_raw(id) -> &[u8]`, and optionally `ownership_proof_is_valid(&self, proof)`
  (default `true`). **It does not require app-crypto or `RuntimeAppPublic`.** Only the
  `impl_opaque_keys!` macro and the tuple `SessionHandler` (line 333) need `RuntimeAppPublic`.
- `set_keys(origin, keys, proof)` (line 620) checks `keys.ownership_proof_is_valid(&proof)`.
  The check doesn't receive the caller, so the proof can't bind the account.
- `KeyOwner` is keyed by `(KeyTypeId, raw key bytes)` (line 552). The pallet is
  `without_storage_info` (line 400), so a long key would work, but a 1,952-byte storage key is
  wasteful.
- `integrity_test` (line 461) needs `SessionHandler::KEY_TYPE_IDS` to match `Keys::key_ids()`.

**Smallest change that works, with no polkadot-sdk patch:**
1. `SiltSessionKeys { silt: [u8; 32] }`, with `OpaqueKeys` implemented by hand in the runtime.
   - `key_ids() = [KeyTypeId(*b"silt")]`.
   - `get_raw` returns the 32-byte `KeyHash = blake2_256(scheme ‖ ML-DSA public key)`. That
     is phase 3's `KeyHash`, so the existing keystore file names and key bans still apply.
2. The engine (`pallets/seats`, renamed in docs to "validator keys") keeps the **key registry**
   phase 3 already has (`SeatKeys`, `KeyOwner`, `BannedKeys`), now indexed by `KeyHash` →
   `(stash, full key)`.
3. A wrapper call `set_validator_key(key, pop)` does the work:
   - it checks the proof of possession, which signs `(GenesisHash, caller, KeyHash)` and so
     binds the caller;
   - it stores the full key;
   - it calls `pallet_session::Pallet::<T>::set_keys(Signed(caller), SiltSessionKeys {
     silt: hash }, vec![])` directly. Dispatchable functions are `pub`, so this works.
4. The runtime's `BaseCallFilter` blocks `Session::set_keys` from extrinsics. Then nobody can
   front-run a key registration with a copied proof. `purge_keys` stays open.
5. `SessionKeys::generate_session_keys` returns empty, as in phase 3. `author_rotateKeys` does
   nothing. **The node signs with its own seat keystore**
   (`<base>/chains/<id>/seat-keys/mldsa65-<KeyHash>.json`, seeds only). It finds its keys by
   `KeyHash` in the current session's set. Operators use `node-subtensor seat-key generate`,
   then `siltcli validator set-key`.

### 4.2 (b) The engine follows session; weights and era points

- **`ValidatorId` = the stash account** (`ValidatorIdOf = ConvertInto`, as Westend line 533).
- **`SessionManager`:** `pallet_session::historical::NoteHistoricalRoot<Runtime, Staking>`,
  wrapped by a thin Silt type. Before calling staking's `new_session`, the wrapper writes
  `ValidatorCount = min(100, 7 + floor(era / 3))`. `ValidatorCount` is a public storage value,
  `sdk/substrate/frame/staking/src/pallet/mod.rs:392`.
- **`SessionHandler`:** the engine pallet implements it directly. That is allowed: only the
  tuple impl needs `RuntimeAppPublic`.
  - `KEY_TYPE_IDS = [silt]`.
  - `on_genesis_session(validators)`: set 0 = those validators with their full keys from the
    registry, weight 1 each.
  - `on_new_session(changed, validators, queued)`: if `changed`, schedule a phase-3 **standard
    change** to `validators` (the log `ScheduledChange { set_id, committee_root, size }`).
    This is pallet-grandpa's rule (`sdk/substrate/frame/grandpa/src/lib.rs:612-636`). If a
    change is still waiting for finality, the newest set replaces the queued one and is
    applied when the pending one is enacted. The set-id → validators history is kept for 168
    sets.
  - `on_disabled(i)`: the validator stops leading slots. It still votes, as in GRANDPA.
- **`ShouldEndSession` / `NextSessionRotation`:** the engine, counted in slots (4,800 per
  session), the way BABE does it. `Staking::NextNewSession = Session`.
- **Leader:** phase 3's seeded rule (`draw.rs`, `slot_leader`) over the session's validators
  instead of `Eligible`.
- **Finality weights:** equal (1 each), unchanged from phase 3. The weighted voter set built on
  `silt/safeguard-seat` is **not** needed.
- **Era points:** in `on_initialize`, after checking the pre-digest, the engine calls
  `RewardsReporter::reward_by_ids([(author_stash, 20)])`. When a checkpoint is noted
  (`note_finality`), each signer's stash gets the finality points from deviation 10. No
  `pallet-authorship`, no ImOnline. Phase 3's equal-share reward pot payout goes away.

### 4.3 (c) Offences into staking's slashing

- Phase 3's proofs stay: `BlockEquivocationProof` and `VoteEquivocationProof`, checked in
  `validate_unsigned`. Nodes report them automatically.
- On dispatch, the engine finds the offender's stash and the session of the offence from its
  set history. It builds `SiltBlockEquivocationOffence` or `SiltVoteEquivocationOffence`, which
  are copies of BABE's and GRANDPA's `EquivocationOffence`:
  - `Offence::ID` = `*b"silt:blk-equivoc"` / `*b"silt:vot-equivoc"`;
  - `TimeSlot` = slot or `(set_id, round)`;
  - `slash_fraction(k) = Perbill::from_rational(3k, n).square()`.
- It then calls `pallet_offences::Pallet::report_offence(reporters, offence)`. The reporter is
  the current block author's stash, as pallet-grandpa does for unsigned reports.
- `pallet_offences::Config`:
  - `IdentificationTuple = pallet_session::historical::IdentificationTuple<Runtime>` (with
    `FullIdentificationOf = pallet_staking::UnitIdentificationOf`);
  - `OnOffenceHandler = Staking`, which is staking's own impl
    (`sdk/substrate/frame/staking/src/pallet/impls.rs:1745-1752`).
- From there it is pure Polkadot: slashing spans, exposure-based nominator slashes, the 27-era
  deferral, chilling, disabling through `SessionInterface::report_offence`, and the reporter's
  share (`SlashRewardFraction`, genesis value 10%). Phase 3's "burn 10 SILT and tombstone"
  is gone. Keys of a slashed validator are still banned in the registry.
- `T::Slash` = burn: lower `TotalIssuance`, as phase 3's `SeatBurnLowersIssuance` does.

### 4.4 (d) Fixed-emission EraPayout and fees

- **Unchanged:** every block, `pallet_subtensor`'s halving schedule (`halving.rs`, height =
  block + `SiltHeightOffset`) mints the 0.25 SILT subsidy through `SiltEmissionSink` into the
  **reward pot** account, and `SiltMinted` keeps the exact cap. Fees and tips also go to the pot
  (`TransactionFeeHandler` → `RewardSink`). The pot counts each era's inflow in `EraInflow`.
- **`SiltEraPayout::era_payout(_, _, _)` returns `(EraInflow[era] + Recovered, 0)`**. It
  ignores staked amount, issuance and duration. `Recovered = pot balance − ED −
  Outstanding`, where `Outstanding` is everything owed to earlier eras and not yet paid. When an
  era leaves `HistoryDepth` (84), its unclaimed part (worked out from `ErasRewardPoints` and
  `ClaimedRewards` for at most 100 validators) is dropped from `Outstanding`, so it comes back
  through `Recovered`.
- **Payout:** staking mints each payout (`asset::mint_into_existing` / `mint_creating`,
  `sdk/substrate/frame/staking/src/pallet/impls.rs:410-445`) and hands the total to
  `T::Reward` (line 393). Silt's `Reward` handler burns exactly that amount from the pot. So a
  payout is a transfer from the pot, and issuance and `SiltMinted` stay exact.
  `RewardRemainder` is never used (the remainder is 0).
- **Invariant (tested):** minted subsidy + fees = paid + pot balance − ED, every block.

### 4.5 (e) Governance calls and how each becomes final

Sudo is the 2-of-3 steward multisig until the runtime removes it at v2 block 2,592,000
(V2-MIGRATION.md section 14 to-do). The **steward origin** `EnsureStewardsUntil` is
`EnsureSignedBy` the same multisig account (pallet-multisig's safe derivation) **and**
`block < 2,592,000`. After that height it always fails.

**Why a custom origin and not a 3-member `pallet-collective`:**
- a collective adds proposals, votes, prime members and Root-only membership changes, which is
  more code and more state to freeze;
- the multisig already exists, already is sudo, and the wallets and siltcli can already sign
  it.

Staking calls (`sdk/substrate/frame/staking/src/pallet/mod.rs`, call index: origin):

| Call | Polkadot origin | Silt |
|---|---|---|
| 9 `set_validator_count`, 10 `increase_validator_count`, 11 `scale_validator_count` | Root | **Blocked always.** The count is the formula (4.2) |
| 12 `force_no_eras`, 13 `force_new_era`, 16 `force_new_era_always` | Root | Sudo only, until 2,592,000. The sudo-removal hook also resets `ForceEra` to `NotForcing`, so eras can never be left switched off |
| 14 `set_invulnerables` | Root | **Blocked always.** Invulnerable validators can't be slashed. Genesis has none |
| 15 `force_unstake` | Root | **Blocked always.** It would let sudo unlock anyone's stake |
| 17 `cancel_deferred_slash` | AdminOrigin | **Stewards until 2,592,000**, then nobody (adjustment 3) |
| 22 `set_staking_configs` | Root | **Blocked always.** Values fixed in genesis (deviation 16). `MaxStakedRewards` stays unset |
| 25 `set_min_commission` | AdminOrigin | **Blocked always** (0, fixed) |
| 28 `deprecate_controller_batch` | AdminOrigin | **Blocked always.** No controllers on a fresh chain |
| 29 `restore_ledger` | AdminOrigin | Stewards until 2,592,000 (repairs a corrupted ledger from on-chain holds; no new power) |
| 33 `manual_slash` | AdminOrigin | **Blocked always** |
| 30 `migrate_currency` | Signed | Blocked: nothing to migrate on a fresh chain |
| all others (`bond`, `nominate`, `validate`, `payout_stakers*`, `chill_other`, `reap_stash`, `kick`, …) | Signed | Unchanged |

Session: `set_keys` is blocked (use the wrapper), `purge_keys` stays. Bags-list:
`rebag` and `put_in_front_of` stay (signed, permissionless).

The sudo-removal hook at block 2,592,000 additionally:
- sets `ForceEra = NotForcing`;
- clears `Invulnerables`;
- cancels Root-origin scheduler entries and exits safe mode (already on the to-do).

After that, no staking parameter can change. Each one is either a genesis value or a formula of
the era number.

### 4.6 (f) Genesis and the migration of v1 bonds

**Genesis (built by `genesis.py` from the export and params):**
- `staking`:
  - `validator_count` 7, `minimum_validator_count` 4, `invulnerables` [],
    `force_era` NotForcing, `slash_reward_fraction` 10%;
  - `min_nominator_bond` 1 SILT, `min_validator_bond` 100 SILT, `max_validator_count`
    1,000, `max_nominator_count` 50,000;
  - `stakers`: the 7 genesis validators as `(stash, self_bond, Validator)`, every founding
    ledger as `(stash, 10 SILT, Nominator(genesis validators))`, and any other genesis
    nomination.
- `session.keys`: the 7 genesis validators with their key hash. `session.non_authority_keys`:
  every other declared key, so those bonders can `validate` later with one call.
- The engine's genesis registers the full ML-DSA-65 keys of all of these, from verified
  declarations.
- `GenesisElectionProvider` (on-chain sequential Phragmén) elects set 0 from these stakers.

**v1 → v2 mapping (adjustment 5). Decision:**

| v1 state | v2 |
|---|---|
| `BondScpParticipation` bond (10 SILT, `ScpBondedAt`) | A **bonded stash of 10 SILT nominating the 7 genesis validators** (`StakerStatus::Nominator`), same account. Payee: Staked |
| Declared seat key (`silt-v2-seat-key-declaration/1`, verified) | Registered as that account's Silt session key (`non_authority_keys` plus the registry). Not a validator intent |
| Genesis validator (named in params, declared key, own balance ≥ 100 SILT) | Bonded stash with **validator intent** (`StakerStatus::Validator`), with `self_bond` taken from its own balance. Declaration format `/2` adds a signed `self_bond` field |
| "Permanent" bond | Ends. Normal 28-era unbonding |

**Why nominations, not validator intent, for founding bonds:**
- 10 SILT is below the 100 SILT minimum self-bond.
- With 7 places, almost every founding bonder would be an unelected candidate. Polkadot pays
  unelected candidates nothing.
- As nominators of elected validators they **earn from the first era**, which is what the grant
  page promised, and their stake helps secure the chain.
- Their declared keys are already registered, so any of them can bond up to 100 SILT and
  `validate` without new key steps.

Code changes on `silt/v2-migration` (read-only from here):
- `genesis.py`: `seats.*` / `founding_seats` → `staking.stakers`, `session.keys` /
  `non_authority_keys`, and the engine's key registry. Drop the emergency key, the seat
  parameters and the `FoundingDeadline` fast path.
- `params.json`: `seats` → `staking.genesis_validators` `[{account, self_bond, commission}]`.
- Declarations: accept `/2`.
- `verify_v2.py`: check stakers, exposures, session keys and the reward pot.
- `export.py`: unchanged.

## 5. What happens to existing code

| Code | Fate |
|---|---|
| Phase 3 engine (`pallets/seats` leader, seal, key registry and rotation, check-ins, `note_finality`, equivocation proofs, set changes; `client/silt-finality`; `node/src/consensus/silt_slots.rs`; `primitives/silt-consensus`; seat keystore) | **Kept**, driven by session (4.2). User-facing "seat" → "validator" |
| `bond_seat` (10 SILT), probation, ready queue, admission cap, random 150-seat draw, equal-share rewards and payout cursor, emergency key, founding seats, `FoundingDeadline` | **Removed** (call indices retired with `// Silt:` markers) |
| Safeguard seat (`SAFEGUARD-SEATS.md`; branch `silt/safeguard-seat` incl. weighted voters `53af18398`, revoke-and-replace, `SafeguardReduced`) | **Superseded and not used.** Equal weights make the weighted voter set unnecessary. The gossip fix `416c469c8` is a phase-3 long-run fix and stays |
| This file's first draft (`0596c24d5`: own pallet, weight cap, pro-rata rewards, ballast, inflow cap) | **Replaced** by this version |
| Unused `pallet-staking`/`pallet-session` deps already in `runtime/Cargo.toml` | Now used |

**Must fix before launch** (from `silt/localnet/safeguard/RESULTS.md`): a node restarted on an
**empty database during a stall** voted again in old rounds and was slashed. Under NPoS that
also slashes its nominators. A voter with no journal entry for the current set must not vote
until it has seen a round finish that started after it did. Test it.

## 6. Optional extras (not built; Lee decides)

| Extra | What | For | Against |
|---|---|---|---|
| Fading ballast | Founder bonds about 60,000 SILT at genesis, nominating 7 independent operators; earns nothing; locked; counted weight falls to 0 over 24 months; stewards can swap a target with notice until day 90 | Day one has very little independent stake. The founder's stake would decide the set anyway. A ballast makes that explicit, earns nothing, and ends on a fixed date | Not Polkadot: it needs a custom voter-weight wrapper (`VoterList` score and election snapshot) and an exemption from rewards, which is new consensus-critical code. Equal GRANDPA weights already give "no single key" and "2 of 7 offline". The same effect is close to plain founder nominations (Polkadot-native), minus the fade and the no-earn rule |
| Inflow cap | New stake enters election weight at most 5% a day, pro rata | Slows a sudden stake takeover; gives a visible warning period | Not Polkadot: it needs a custom `CurrencyToVote`/`VoterList` layer with a queue and ramp. Polkadot relies on the 24 h era plus unbonding and slashing instead |

If Lee wants either, the low-risk form is founder **nominations** at genesis (no code). Add
the fade only if he is willing to own a custom voter-weight layer forever.

## 7. Changes from Lee's earlier Dec 9 list (for the record)

Copying Polkadot changes some of the earlier rules:
- Rewards are split **equally per validator by era points**, then pro rata within each
  validator, not pro rata to all stake. A nominator behind a less-backed validator earns more
  per SILT. That is Polkadot's way of pushing stake to spread out.
- Splitting stake into many validators gains nothing beyond what the stake can elect, because
  Phragmén needs real backing for each place.
- There is no "signed at least half the checkpoints" gate. Era points do the same job.
- Finality weight is equal per validator, not stake-weighted.
- There is no weight cap, no ramp and no inflow cap (inflow cap optional, section 6).
- Slashing uses Polkadot's `(3k/n)²` count-based formula with a 27-era deferral, not the
  weight-based draft formula.
- Offline validators are not chilled. They lose points, and the stall trigger (deviation 14)
  handles a mass outage.

## 8. Documentation that must change

Do not edit these from this branch. They are listed for the docs session, once Lee approves.

**This fork:**
- `silt/DESIGN.md`: Consensus, Founding seats, Tokens ("SILT emission pays … the finality
  committee"); draft section added.
- `silt/PHASE3.md` and `silt/SAFEGUARD-SEATS.md`: add superseded notes.
- `pallets/seats/README.md`, `client/silt-finality/README.md`.
- `silt/V2-LAUNCH.md` (`silt-subtensor`, untracked).
- `silt/V2-MIGRATION.md` and `silt/migration/rehearsal-accounts.md` (`silt/v2-migration`).

**Lee's main repo (`project-silt/silt`, `origin/main` `0b6d05e`):**
- `docs/founding-seat-grants.md`. **Urgent:** the window opens Dec 15; the page promises
  equal shares, permanent seats and running a node.
- `docs/silt-consensus.md`, `docs/security.md`, `GOVERNANCE.md`, `docs/tokenomics.md`.
- `docs/roadmap.md`, `ROADMAP.md`, `README.md`, `OVERVIEW.md`, `docs/README.md`.
- `docs/join.md`, `docs/launch.md`, `docs/network.md`, `docs/exchange-integration.md`.
- `docs/subnet-guide.md`, `docs/browser-wallet.md` ("Silt v2 has no nominations or
  elections"), `docs/siltcli.md`, `docs/review.md`; check `docs/alpha-markets.md` and
  `docs/developers.md`.
- `docs/llms.txt`, `docs/site/llms.txt`, `docs/site/search-index.js`, `docs/build_site.py`,
  then rebuild `docs/site/*.html`.
- `substrate/clients/SILTCLI.md`, `substrate/clients/RELEASE-STEWARDS.md`.

**Other repos:**
- `project-silt/project-silt.github.io` (siltnetwork.org; no local checkout found).
- `project-silt/siltapp` (`index.html` seat text, `chain/milestones.mjs`, `chain/v2.mjs`
  reads `Seats::EligibleCount`).
- `silt/siltcli-v2`: `seat` commands → `stake` and `validator` commands.
- `silt-wallet-v2`: staking screens.

## 9. Decisions for Lee

1. **Timing:** path A (v47 fallback past 400,000, v2 with NPoS in genesis, probably early
   January) or path B (section 1.2)?
2. **Founding seat grants** (window opens Dec 15): under NPoS a grantee's 10 SILT is a
   nominator stake, not an equal-share seat. Options:
   - keep the grants as "first stake";
   - stop them;
   - use the money for genesis validators' 100 SILT self-bonds.
3. **The 7 genesis validators:** who they are. Who nominates them at genesis beyond the
   founding bonds? For example the founder, with a plain Polkadot-style nomination. Polkadot
   sizing means the founder's stake will decide the early set either way.
4. **Optional extras** (section 6): fading ballast and/or inflow cap, or neither (recommended:
   neither; founder nominations instead).
5. **Finality era points** (deviation 10) and **burning slashes** (deviation 11): accept?
