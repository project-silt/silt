# W7 audit fixes on silt/npos (Dec 10)

Fixes for W7's findings in AUDIT-V2.md, each committed separately with a test, for W7's read-only re-check. The auto-buy and price removal is listed in `silt/AUTOBUY-REMOVAL.md`.

W7's feature-removal suggestions are Lee's decisions, so they are not acted on here: the order book, Falcon, rotating accounts, and the legacy seats path.

| Finding | Fix | Test | Commit |
|---|---|---|---|
| N-M1, N-M2, N-L1, self-declared authority (gossip), plus the 0797775f8 re-check | Neighbor rounds feed the vote floor only from reserved peers. The cap is 3 rounds past verified (was 10,000). After the listen, only verified input raises the floor. Catch-ups are accepted only as an answer to our own request within 10 s; observers ask for none and verify none. Lists are capped at the set size, duplicate or non-member seats are refused, and the threshold is checked before any verify. Each peer has its own request timer, reserved and validator peers are preferred, and a timed-out request is retried with another peer. At most 4 untrusted authority-role peers are kept (more are disconnected), with 20 verifies/s each and a 2^28 reputation cost per bad signature | `watermark::tests::a_first_use_key_never_signs_at_or_below_the_observed_floor` (u64::MAX neighbor), `gossip::tests::*` (6 new) | `d9171bbe2` |
| Observers lag finality (found by the 3-observer test after N-M2) | Committees of 32 members or fewer gossip a commit every round (was every 10). Observers finalize from commits only, so they now keep up | `silt/localnet/finality/observers.sh` | `0b54d10bc` |
| A-H1 | `pallet_hashed_accounts::Config::Enabled` is `ConstBool<true>`. The admin-utils storage item is inert, and its setter is always closed in both directions. `contains_closed` now recurses into every wrapper: batches, derivatives, `dispatch_as(_fallible)`, `with_weight`, `if_else`, proxy, multisig, scheduler and nested sudo, to depth 8. `dispatch_as`, `dispatch_as_fallible`, `with_weight` and `if_else` are always filtered (nothing uses them), and so are `set_storage`, `kill_storage` and `kill_prefix` | `hashed_tests::post_quantum_accounts_cannot_be_switched_off`, `npos::closed_calls_stay_closed_inside_every_wrapper` | `b890b8bb2` |
| C-H1 | `authorize_upgrade`, `authorize_upgrade_without_checks` and `apply_authorized_upgrade` are always filtered, also under sudo. `StewardCutoff` clears `System::AuthorizedUpgrade` | `npos::an_upgrade_authorized_before_day_90_cannot_be_applied_after_it` | same |
| C-L1 | Covered by A-H1 | same | same |
| C-H2 | Offences are dated by their evidence: a block by its slot's session (`Seats::SessionHistory`), a vote by its set's session (`Seats::SetSession`). That session and its validator count go to `report_offence`, so staking slashes the era it happened in. Proofs older than 162 sessions (the 27-era deferral) are refused | `npos::equivocations_are_dated_by_their_evidence_and_reported_once` | `bb1e20da3` |
| C-M1 | Deduplication on a canonical key, `(seat, slot)` or `(seat, set, round, phase)`, per session (`Seats::ReportedOffences`). Keys expire with their session. The pool tag is the same key | same | same |
| C-L2 | In NPoS mode an equivocating key is banned when the offence is reported. No reporter is paid and the whole slash is burned: NPOS.md 2.x and 5.3 now say so (decision 3) | same | same |
| C-L3 | Block equivocation proofs compare pre-seal hashes | None. No second valid encoding of a signature exists to build one (W7 checked `fips204`) | `b70b74909` |
| C-M2 | In session mode, missed led slots never change `Eligible` mid-session. A seat that misses 3 in a row sits out the next session, but never if it is the only one | `npos::a_seat_that_keeps_missing_sits_out_from_the_next_session_but_never_the_last_one` | `bb1e20da3` (with C-H2: the same seats code) |
| C-M3 | The day-90 gates are in NPOS.md 5.5: the count formula, stall recovery, bags-list and multi-block election, and the no-Root-path test, each a hard gate for the last steward upgrade | Doc only | `4e32f8007` |
| C-L4 | The no-watermark build runs only on Local or Development chain types, never a `Live` spec (mainnet and testnet specs are Live), and never an id naming mainnet, testnet or silt-pq. It prints a banner on stderr at every start | Checked on the nowm build: it refuses the testnet raw spec | `199295b92` |
| G-M2 | genesis.py refuses dev accounts and dev seat keys on mainnet and testnet, and requires distinct stewards and stash | `test_public_dev_keys_are_refused_on_mainnet_and_testnet` | `b8284759d` |
| G-M1 | genesis.py checks sha256(:code) and refuses storage outside an allow list. verify_v2.py takes `--expected-genesis` and `--expected-code-sha256`, hashes the export and params files itself, and checks :code, the storage allow list and empty invulnerables. Still to do (operator step): publish two independent byte-identical rebuilds of the raw spec | Migration tests (37) | `b6e177c69` |

**Steward slash-cancel gate.** `cancel_deferred_slash` takes staking's `AdminOrigin`, which is `RootUntilDay90`. It refuses any origin from block 2,592,000. The sudo key is also removed at that block, so nothing can reach Root afterwards. Tested in `npos::validator_slash_is_deferred_and_the_stewards_can_cancel_until_day_90`.

**Also in this round:**
- The two staking rules that read the alpha price now use fixed alpha amounts (`039ad1f14`). The rest of the price and gamma removal waits for Lee's sign-off (AUTOBUY-REMOVAL.md).
- Every runtime is built with `metadata-hash` and the "SILT" digest (`f4c9e71e4`).
- `silt_pq submit` signs in CheckMetadataHash mode 1 (`e5eb9a393`): `SILT_PQ_METADATA_HASH=1` signs with the chain's digest, and `SILT_PQ_METADATA_DIGEST=0x…` signs with a given digest.

## W7's re-check of 4e32f8007 (Dec 10)

W7 confirmed that all four highs are fixed. The table below lists the new findings, each with its fix and test.

| Finding | Fix | Test | Commit |
|---|---|---|---|
| R-M1 | A full authority pool no longer disconnects anyone: the peer is treated as an observer. A validator proves its seat with a hello: (genesis, set, seat, its PeerId) signed by the seat key, sent directly to every peer at each set start, to each new peer, and every 10 rounds. A proven peer gets votes and is outside the pool. A hello is verified once per peer per set. A stranger's bad signature costs 2^20, down from 2^28, so it no longer bans a peer after 6. | `gossip::tests::a_validator_that_proves_its_seat_gets_votes_even_when_the_pool_is_full`, `a_hello_is_bound_to_its_sender_set_and_key`, `new_peers_get_our_hellos_and_bad_signatures_do_not_ban_quickly` | `890326629` |
| R-M2 | verify_v2 takes `--rebuilt-spec` (the verifier's own genesis.py build) and compares every genesis key and value with it. `--expected-code-sha256` is required. | `VerifyStateDiff.test_every_key_and_value_is_compared`, plus a live run on the testnet spec (137 keys) | `75e1c8366` |
| R-M3 | `sp_silt_consensus::dev_keys` lists every dev seat name in the repo, 314 keys (a constant, recomputed by a test). The node refuses `--alice`/`--one`, a dev key in the seat keystore, and `seat-key insert-dev` on a real network: one with a live chain type, an id naming mainnet, testnet or silt-pq, or genesis state holding the predecessor record. Seats refuse rotation to a dev key when the predecessor record exists. genesis.py uses the full list, also on rehearsals. Dev accounts //Four..//Eight and //Emergency are added. | `dev_seat_key_hashes_are_every_dev_name_sorted`, `no_seat_rotates_to_a_public_dev_key_on_a_real_chain`, `test_public_dev_keys_are_refused_on_mainnet_and_testnet` | `11a0fe222` |
| R-M4 | The child-key threshold counts the parent's stake on the same subnet only. | `stake_price_free::the_child_threshold_counts_stake_on_the_same_subnet_whatever_the_price` | `41954534c` |
| C-L2 (partial) | A banned key stays in SeatKeys but comes back with no key bytes. Its seat stays in its set (the threshold doesn't change), but no vote or seal verifies against it, and it leads no slot. | `a_banned_key_signs_nothing_more` | `29f957de0` |
| C-L4 (partial) | The no-watermark build also checks the genesis state for the predecessor record (the chain type and id aren't in the genesis hash). | The nowm build refuses the testnet spec | `11a0fe222` |
| Commit cadence | `commit_every(n)` = ceil(n/32) rounds: 1 up to 32 members, 5 at 150. No cliff. | `commits_thin_out_with_the_committee_without_a_cliff` | `6d2030c02` |
| silt_pq | Mode 1 is the default. `SILT_PQ_METADATA_HASH=0` gives mode 0. Every rehearsal transaction therefore proves the runtime embeds its metadata hash, which covers the metadata-hash test that CI skips under SKIP_WASM_BUILD. | Rehearsals | `322fdd602` |
| Node equivocation detector | Compares pre-seal hashes, as the runtime does. | None (as C-L3) | `29f957de0` |
| Nominator-minimum setter | Compares the new factor with the old factor. | `raising_the_factor_clears_nominations_below_the_new_minimum` | `cc32f060d` |
| Stale comments | vendor staking `ErasRewardPaid`/`UnbondedInEra`; AUTOBUY-REMOVAL.md section 3 | None | this commit |
| SessionHistory | Documented in NPOS.md 5.3: counted from 0, in step with `pallet_session` on every fresh v2 genesis | None | this commit |

**Gamma on the testnet.** When Lee approves gamma, the gamma commit carries `RemoveGammaAndTwapStorage`, a runtime migration. It clears all 13 gamma/TAO-USD items, the TWAP storage and the auto-buy pallet prefix. It is idempotent and has a test. The upgrade is a `set_code` with that migration, never a bare `set_code`.
