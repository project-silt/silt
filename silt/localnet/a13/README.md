# A13: multi-validator tests (W1 supplies, W6 runs on the testnet before Dec 17)

**Goal:** prove the set can grow past one validator, so `ValidatorCount` can be raised at or soon after launch (NPOS.md 3, deviation 28).

**Division of work:**
- **W1** (this branch) supplies the node build, the test-only build and these scripts.
- **W6** runs the testnet nodes and the tests.

All accounts and keys are test ones. Nothing here touches mainnet.

## Builds

| Build | How | Used for |
|---|---|---|
| rc node | `cargo build --release -p node-subtensor` from `silt/npos` | every test |
| test-only, no signing watermark | `cargo build --release -p node-subtensor --features unsafe-no-signing-watermark` | the double-sign node in test 4 only |
| fast eras (optional) | add `--features fast-runtime` (slash deferral 2 eras instead of 27) | seeing a slash *applied* within the day |

**Why there is a no-watermark build:** normally the signing watermark stops a key from signing twice for the same slot or round. The double-sign test needs exactly that to happen.

The build is guarded so it cannot reach mainnet:
- it refuses any chain id containing `mainnet`, and `silt-pq`;
- it logs `TEST BUILD` at start.

Never ship it.

## Scripts

- `a13.py URL COMMAND`: chain checks and steward actions (`status`, `validate`, `grow N`, `handover OUT`, `liveness MIN`, `slash STASH`, `cancel-slash STASH`). It reads `SUDO_URI` and `STASH_URI` from the environment.
- `add_key.sh PORT STASH_URI KEYSTORE_VOLUME`: generates the node's ML-DSA-65 seat key in its keystore and submits `Seats.set_validator_key` from the stash. Set `SPEC=` to the raw spec. **Why it is needed:** a candidate without session keys is never elected (deviation 28).
- `../attacks/c1_takeover.sh`: the review P-1 retest. It checks that richer candidates, keyed or keyless, can't take the guaranteed seat.

## Tests

1. **Grow 1 → 4 → 7.**
   - Start 6 more nodes.
   - For each stash, run `a13.py validate`, then `add_key.sh`.
   - Run `a13.py grow 4`, then `grow 7`.
   - Pass: the set has N validators, Lee's guaranteed stash is in it, and finality keeps moving.
   - Why: the count is raised by sudo before day 90 and must work first time.
2. **Handover.** With 7 validators and an 8th keyed candidate ready, run `a13.py handover //Out`.
   - Pass: the chilled validator is gone after 2 eras, the set size is unchanged, and finality never stops.
   - Why: validators must be able to leave and be replaced without anyone being in charge.
3. **One validator offline.** With 4 or 7 validators, stop one node and run `a13.py liveness 30`.
   - Pass: blocks and finality continue (3 of 4 is more than two thirds).
   - Then restart the node; it rejoins without double-signing.
4. **Double-sign slash, deferral and steward cancel.**
   - Run a second copy of one validator's key on the no-watermark build, with `--silt-unsafe-skip-doppelganger`, until both copies seal the same slot.
   - Run `a13.py slash STASH`. Pass: a deferred slash is pending, and nominators are not in it.
   - Run `a13.py cancel-slash STASH`. Pass: it's gone.
   - Repeat without cancelling on the fast-eras build. Pass: the slash is applied after 2 eras and the SILT is burned.
   - Why: the deferral is the stewards' only safety net against a wrong slash, and it ends at day 90.
5. **P-1 retest.** Run `c1_takeover.sh` on the rc build. It checks the guaranteed seat with and without keys, and option (c) after the guarantee is ended.

Report results in `SECURITY-REVIEW-V2.md` (W6 closes P-1).
