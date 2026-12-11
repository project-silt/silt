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
| C-M3 | The day-90 gates are in NPOS.md 5.5: the count formula, stall recovery, bags-list and multi-block election, and the no-Root-path test, each a hard gate for the last steward upgrade | Doc only | (docs commit) |
| C-L4 | The no-watermark build runs only on Local or Development chain types, never a `Live` spec (mainnet and testnet specs are Live), and never an id naming mainnet, testnet or silt-pq. It prints a banner on stderr at every start | Checked on the nowm build: it refuses the testnet raw spec | `199295b92` |
| G-M2 | genesis.py refuses dev accounts and dev seat keys on mainnet and testnet, and requires distinct stewards and stash | `test_public_dev_keys_are_refused_on_mainnet_and_testnet` | `b8284759d` |
| G-M1 | genesis.py checks sha256(:code) and refuses storage outside an allow list. verify_v2.py takes `--expected-genesis` and `--expected-code-sha256`, hashes the export and params files itself, and checks :code, the storage allow list and empty invulnerables. Still to do (operator step): publish two independent byte-identical rebuilds of the raw spec | Migration tests (37) | `b6e177c69` |

**Steward slash-cancel gate.** `cancel_deferred_slash` takes staking's `AdminOrigin`, which is `RootUntilDay90`. It refuses any origin from block 2,592,000. The sudo key is also removed at that block, so nothing can reach Root afterwards. Tested in `npos::validator_slash_is_deferred_and_the_stewards_can_cancel_until_day_90`.

**Also in this round:**
- The two staking rules that read the alpha price now use fixed alpha amounts (`039ad1f14`). The rest of the price and gamma removal waits for Lee's sign-off (AUTOBUY-REMOVAL.md).
- Every runtime is built with `metadata-hash` and the "SILT" digest (`f4c9e71e4`).
- `silt_pq submit` signs in CheckMetadataHash mode 1 (`e5eb9a393`): `SILT_PQ_METADATA_HASH=1` signs with the chain's digest, and `SILT_PQ_METADATA_DIGEST=0x…` signs with a given digest.
