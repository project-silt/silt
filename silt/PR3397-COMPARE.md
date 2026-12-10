# Silt v2 accounts: check, renames, deposit, and Subtensor PR #3397

Dec 10, 2026. Branch `silt/npos` (local only). This note covers five things:
- the account-type check;
- the Bittensor strings renamed before genesis;
- the registration deposit;
- a comparison with Subtensor PR #3397;
- what Silt Wallet (W3, Track D) and siltcli (W5, Track F) must support.

Each item says **why**, per `DESIGN.md`. People and agents should both be able to read it.

## Lee's decisions (Dec 10)

- **The receiving prefix is `silt_`.** Bittensor used `tao_`. Why: the prefix is the first thing a user sees on a receiving address, and the Silt chain should not display another chain's ticker. The prefix is not part of the checksum, so changing it does not change the checksum maths (section 2).
- **Domain-separation strings are `silt/…`.** Bittensor used `bittensor/…` and `subtensor/…`. Why: these strings are baked into every signature, account derivation and checksum, and they cannot change after genesis without moving everyone's accounts. Silt-owned strings also make a Silt signature useless on a Bittensor chain and the reverse, which is the purpose of a domain string.

Lee approved both renames. That approval covers the `PROTECTED_REGRESSION` key-derivation vectors in the SDK; changing those normally needs human approval.

## 1. Account types: check and live test

### What Silt v2 supports

| Account | Profile | SDK crypto type | Registration | Rotates |
|---|---|---|---|---|
| Fixed ML-DSA-65 (wallet default) | 5 | 8 | none | no |
| Rotating ML-DSA-65 | 4 | 7 | `HashedAccounts.register`, deposit | every transaction |
| Fixed Falcon-512 / Falcon-1024 | 7 / 9 | 9 / 11 | none | no |
| Rotating Falcon-512 / Falcon-1024 | 6 / 8 | 10 / 12 | `register`, deposit | every transaction |
| Silt v1 legacy ML-DSA-65 | 11 | (none in the SDK) | listed in genesis | no |
| Classical hashed sr25519/ed25519 | v1 descriptor | 4 / 5 | refused since Dec 10 (PQ only, NPOS.md 6.6) | — |

The runtime (`runtime/src/hashed_auth.rs`, `pallets/hashed-accounts`) and the SDK wire up all of these.

The Silt v1 legacy profile works like this:
- The account is `SHA-384("silt-ml-dsa-65-account-v9\0" ‖ pk)[..32]`.
- The signing context is `silt-v2/legacy-mldsa65/v1`.
- Only accounts listed in genesis `hashedAccounts.legacyAccounts` can use it.
- Why: every v1 address and balance must stay the same on v2 (`DESIGN.md`, "Security and accounts").

### What was broken, and the fixes

1. **Every post-quantum account was disabled on the dev, local and single-validator specs.**
   - `AdminUtils::HashedAccountsEnabled` defaulted to `false`. Only `genesis.py` wrote `true`, and only when it had legacy accounts.
   - A fresh dev chain therefore accepted only sr25519.
   - **Fix:** the switch now defaults to `true` (`pallets/admin-utils`). Root can no longer switch it *off*: the call is in `always_closed` (`runtime/src/npos.rs`); switching it on stays allowed.
   - Why: on Silt the PQ accounts are the accounts. Switching them off would freeze every migrated v1 balance and the stewards' own multisig. A sudo mistake must not be able to do that.
   - Tests: `admin_switch_defaults_on_requires_root_and_preserves_authority` (runtime) and the post-quantum switch-off case in `closed_calls_and_sudo_end_at_day_90` (`runtime/tests/npos.rs`).
2. **The dev specs had no Silt v1 account to test.**
   - **Fix:** `node/src/chain_spec/localnet.rs` now funds the public test account `5D6FeUcf…ugsH` and lists it in `hashedAccounts.legacyAccounts`. Its seed is 0x01..0x20, the same vector as `primitives/hashed/src/mldsa_tests.rs`.
   - Why: the legacy signer is the single most important account path at launch, because it holds all migrated balances. It must be testable on every dev chain without building a migration genesis.
3. **Mainnet stewards could be classical keys.**
   - `genesis.py` now refuses a mainnet sudo multisig signatory that a classical key could sign for. Each signatory must be off-curve (fixed ML-DSA-65 or Falcon) or a Silt v1 account.
   - Why: sudo is the most powerful key until day 90. If any steward key were classical, a quantum attacker could forge it.
   - Test: `test_mainnet_stewards_must_be_post_quantum`.

### Live test on a dev chain

Example `sdk/bittensor-core/examples/silt_accounts_live.rs`, run against a `--dev` node built from this branch. For every type it:
- creates the account from a test seed;
- registers it if it rotates (Alice sponsors);
- funds it with 10 SILT;
- transfers 1 SILT out twice;
- for rotating accounts, checks that the generation advanced and the commitment changed after each transfer;
- then spends from the Silt v1 legacy test account with its v1 key. The SDK has no legacy crypto type, so the example builds the legacy envelope (`0x84`, `MultiAddress::Raw` header, `0x4d` carrier).

**Result (Dec 10, `silt-npos-single`, release node at `e31e5987b`): all passed.**
- `HashedAccountsEnabled` was true at genesis, and the deposit read 100,000,000 grains (0.1 SILT).
- Fixed ML-DSA-65, fixed Falcon-512 and fixed Falcon-1024: funded, and two transfers out each.
- Rotating ML-DSA-65, rotating Falcon-512 and rotating Falcon-1024: each registered (Alice sponsoring), funded, and made two transfers out. The key rotated with each transfer: generation 0 → 1 → 2, with a new commitment each time.
- Silt v1 legacy `5D6FeUcf…ugsH`: two transfers signed with its v1 key.
- The same chain also passed the review P-1 live retest (`silt/localnet/attacks/c1_takeover.sh`). Phase 1: the guaranteed seat held against richer keyed and keyless candidates. Phase 2: after the guarantee ended, the keyless candidate was never elected and the set was never empty.

## 2. Bittensor strings renamed before genesis

**Receiving address.** The format is `prefix ‖ base64url_no_pad(descriptor ‖ checksum8)`, where `checksum8 = blake2_256(domain ‖ descriptor)[..8]`.

The prefix is not checksummed, so going from 4 to 5 characters only adds 1 to the length:
- classical: 34 + 8 bytes, 56 characters, now **61** with `silt_`;
- ML-DSA and Falcon: 66 + 8 bytes, 99 characters, now **104** with `silt_`.

No padding or ambiguity is introduced. The checksum domain became `silt/hashed/v1/receiving` (and the ML-DSA/Falcon equivalents).

The old `tao_`, `bth1_` and `bth2_` spellings are now **rejected**. Why: no Silt address was ever issued with them, and accepting them would let users paste Bittensor addresses into a Silt wallet.

The test vectors were recomputed independently with Python `hashlib` and base64:
- `silt_AQEHBwcH…5Pe67H0woWt` (classical);
- `silt_AgQHBwcH…R47Q4qOeF2M` (ML-DSA).

**Domain-separation strings** (code, specs, test vectors, the SDK and its fixtures):

| Was | Now | Used for |
|---|---|---|
| `bittensor/ms/v2/…` | `silt/ms/v2/…` (`tx`, `derive`, receiving) | ML-DSA-65 signing context, key derivation, checksum |
| `bittensor/falcon/v1/…` | `silt/falcon/v1/…` | Falcon signing and derivation |
| `bittensor/hashed/v1/…` | `silt/hashed/v1/…` | classical hashed accounts, receiving checksum |
| `subtensor/safe-multisig/v1`, `safe-derivative`, `safe-pure` | `silt/safe-…/v1` | protected multisig, derivative and pure-proxy accounts |
| `bittensor/pq/extrinsic/1` (Python offline-signing file tag) | `silt/pq/extrinsic/1` | the JSON envelope for offline Falcon signing; off-chain, but wallets exchange it |

- `mldsa::TRANSACTION_CONTEXT` is `silt/ms/v2/tx`. A compile-time assert pins its length at 13, because the context length is part of the FIPS 204 signing input.
- The safe-multisig vector changed. Rust (`primitives/hashed/src/safe.rs`) and `silt/migration/siltstate.py` recompute it independently and agree: `09 07 d5 bf…4c ea` for the {1×32, 2×32} 2-of-3 manifest. So **the mainnet stewards' multisig address changes**; `genesis.py` derives it, so nothing needs editing by hand.
- The SDK key-derivation vectors changed (HKDF salts are domain strings). **The same mnemonic now gives different PQ keys than a Bittensor wallet would.** Why that is fine: no v2 account exists yet, and Silt v1 accounts use their own derivation, which is unchanged.
- **Any test wallet W3 or W5 created with the old domains must be recreated.**
- The HKDF vector was checked independently in Python (`7307f1e6…`). The Falcon, hashed and fixture vectors were regenerated from the SDK, and `sdk/python/tests/fixtures/mldsa-zero-next-proof.hex` was regenerated through its `MLDSA_ZERO_NEXT_FIXTURE` hook.

Tests that pass:
- `subtensor-hashed`: 29;
- `pallet-hashed-accounts`: 102;
- `pallet-admin-utils`: 27;
- `bittensor-core` lib: 141;
- `silt/migration`: 36.

- Runtime (`node-subtensor-runtime`, lib and integration): all 497 pass, after the 0.1 SILT deposit updates.

The Python SDK unit tests (`sdk/python/tests`) were updated to `silt_` and to refuse `bth2_` and `tao_`. They were **not run**, because they need the `bittensor_core` pyo3 module built from `sdk/bittensor-core-py`. W5 runs them in its CLI environment.

### Remaining Bittensor leftovers (listed, not renamed)

| Leftover | Where | Suggestion |
|---|---|---|
| `TaoBalance`, `RAO_PER_TAO`, "rao" in doc comments ("in rao") | runtime and pallet types | Rename later; internal only. User-facing units are SILT and "grains" (1e-9). |
| `bittensor-core` crate and `sdk/python/bittensor` package names, `~/.bittensor/wallets` path | SDK | W5 decides; renaming the package breaks imports, so keep it until siltcli is cut. |
| `btcli wallet create …` examples | `docs/design/falcon-accounts.md`, `ml-dsa-accounts-spec.md` | Change to `siltcli` when F8 writes the CLI pages. |
| "TAO/USD price oracle" doc strings | `pallets/admin-utils` | The alpha/SILT price drives nothing (`DESIGN.md`), so remove the oracle with the other price paths. |
| `tao_amount`, `tao_fee`, `tao_in` field names | old JS clones, SDK fixtures | Not on the account path; leave them. |
| sccache key `subtensor/v1` | `.github` | Not a protocol string. |
| Plain sr25519/ed25519 signatures still valid | runtime `MultiSignature` | **Decided: PQ only** (Lee, Dec 10). The runtime refuses every sr25519, ed25519 and ecdsa signer and the classical hashed profiles with `InvalidTransaction::Custom(28)`, at genesis on every chain; metadata constant `HashedAccounts::ClassicalSignersAllowed = false`. Dev chains fund post-quantum dev keys instead of sr25519 `//Alice`. NPOS.md 6.6. |

The other worktrees still use `tao_` and the `bittensor/…` domains and must update in their own sessions: `silt-subtensor-cli` (W5) and `silt-wallet-v2` (W3).

## 3. Registration deposit: 0.1 SILT

`AccountRegistrationDeposit` is now **0.1 SILT** (100,000,000 grains); Bittensor's was 0.2 TAO. `HashedRegistrationDeposit`, `MlDsaRegistrationDeposit` and `DerivedRegistrationDeposit` are all aliases of it.

Why this amount:
- **Storage.** A registration writes a permanent record that is never reaped, even at zero balance, so old signatures cannot be replayed:
  - descriptor, generation and commitment, about 140 bytes;
  - an EVM alias entry and a sufficients reference;
  - about 0.25–0.3 KB in all.
  The deposit pays for state that every node keeps forever.
- **Spam resistance.** The SILT price is near zero at launch, so a fiat-based amount means nothing; the deposit is set as a share of supply. One million spam registrations would lock 100,000 SILT, the whole supply at block 400,000 (0.25 SILT × 400,000). Daily emission is 7,200 SILT, so an attacker can afford about 72,000 registrations a day, a few tens of MB of state. That is bounded and visible.
- **Existential deposit.** The ED is 500 grains, which only guards against dust; the deposit is 200,000 times the ED. An account cannot be created for the ED alone and then registered for free.
- **Users.** Fixed accounts, the wallet default, need no registration and pay nothing. Only rotating accounts pay. Any account may sponsor a registration, so a wallet or exchange can pay it for new users.
- Halving to 0.1 SILT keeps a new user's first rotating account affordable while SILT is scarce.
- Root can change it with `sudo_set_hashed_account_registration_deposit`, but only until day 90 (`RootUntilDay90`). Existing reserves never change.

The runtime tests use the new constant (`runtime/src/mldsa_tests.rs`, `hashed_tests.rs`). The design docs now say 0.1 SILT.

## 4. Subtensor PR #3397 compared with our pallet

PR #3397 is "Post-quantum key migration (ML-DSA-65, same-address binding, RISC Zero proof)". It was merged Dec 9 into `release-500`, at about 1.9M lines and 3,000+ files. I read it read-only with `gh pr view`/`gh pr diff`.

**Its premise:** Bittensor keeps elliptic-curve keys as the default and migrates an existing address to a PQ key only if the curves break.

**Silt's premise is the opposite:** accounts are post-quantum from genesis, and every v1 balance is already an ML-DSA-65 account. Most of the PR solves a problem Silt does not have.

| PR #3397 adds | Silt has | Adopt? | Why |
|---|---|---|---|
| `pallet-pq-keys`: bind a PQ key to an existing EC address (`PqKeyOf`, commitments, H160 variants, `MigratedAccounts`) | no EC accounts at genesis | **Reject** | Nothing to migrate. Adding it would add a second account model, and with it a second attack surface. |
| RISC Zero succinct-receipt "seed proof" migration (`migrate_with_proof`) | — | **Reject** | Big verifier, trusted setup assumptions and heavy weight, all to prove ownership of EC seeds Silt never used. |
| `bind_with_ec_signature`, root-reversible `set_ec_frozen` | — | **Reject** | Freezing EC keys is the step Silt takes at genesis by issuing PQ accounts. A root switch would also outlive sudo's day-90 end. |
| `bind_sudo_pq_key`, `governance_recover` | stewards' 2-of-3 multisig, now checked PQ at genesis; sudo removed at day 90 | **Reject** | Silt has no governance after day 90. A recovery power that can rebind keys is the custody risk Silt removes. |
| `SudoOverrideMode` (sudo works while accounts are paused; zero-deposit auto-register under sudo) | accounts can no longer be switched off | **Reject** | We removed the pause instead, which is simpler: a sudo key can't brick itself if nobody can switch accounts off. |
| Off-curve auto-register (`off_curve_auto_register`, `can_auto_register`); in the PR only during a `Full` sudo override | fixed accounts need no registration; rotating ones register with a deposit | **Reject** | Only for sudo in the PR. Allowing it for everyone would mean zero-deposit permanent state, the spam the deposit exists to stop. |
| `migrate_classical_in_place` | — | **Reject** | EC migration again. |
| `CheckPqBinding` extension, P-384 rolling signatures | ML-DSA/Falcon signatures directly | **Reject** | P-384 is not post-quantum; the extension guards bindings we don't have. |
| PQ Aura/GRANDPA authority keys (ML-DSA-44/65/87, SLH-DSA; scheme-tagged codec) | Silt's engine already signs blocks and finality with ML-DSA-65 (seats/session keys) | **Reject the code, note the idea** | Our consensus keys are already PQ. A future second scheme (SLH-DSA as a hash-based fallback) is worth a design note, not launch work. |
| Warp-sync PQ checkpoints | Silt node checkpoints | **Consider for A12 (PQNET)** | Signed sync checkpoints matter once networking goes PQ. |
| Keystore zeroize | — | **Adopt (small, later)** | Wiping secret keys from memory is cheap hardening for the node's seat-key store. It fits Track C's security review. |
| `is_valid_fixed_binding` split from `is_valid_stateless`; edwards/ristretto helpers | `is_valid_stateless` (binding + off-curve check together) | **Reject for now** | The split exists only to serve auto-register and on-curve EC accounts. Our combined check is stricter. |
| Pallet storage version + `migrations/mod.rs`, `on_initialize` hook | pallet at the default storage version | **Adopt at the first migration** | Storage versions are free at genesis. Add them with the first change to `MlDsaAccounts`; until then there is nothing to version. |
| `MIGRATED_TX_DOMAIN = b"bittensor/pq-keys/account-tx/v2"` | — | **Reject** | Not used. If Silt ever needs it, it would be `silt/…`. |
| btcli `wallet migrate / pq-status / bind-sudo-pq / set-ec-frozen / recover-pq / authority-keys` | siltcli `wallet` commands | **Adopt only `pq-status`'s idea** | A command that shows an account's type, profile, generation and registration is useful. Everything else serves EC migration. |

What Silt has that the PR lacks:
- Silt v1 legacy accounts (profile 11);
- `silt_` receiving addresses for rotating PQ accounts;
- PQ-only stewards at genesis;
- a PQ switch that cannot be switched off.

What Silt lacks that is worth tracking: storage versioning (adopt at the first migration), keystore zeroize (Track C) and PQ warp-sync checkpoints (A12).

## 5. What Silt Wallet (W3) and siltcli (W5) must support

| Item | W3 (Track D) | W5 (Track F) | Why |
|---|---|---|---|
| **Fixed ML-DSA-65 as the default new account** (profile 5, 24-word BIP39, HKDF-SHA512 salt `silt/ms/v2/derive`) | D2 | F6 | No registration and no deposit, and the address never changes, so it is the simplest safe default. |
| **Rotating ML-DSA-65 and Falcon** (profiles 4, 6, 8; register, then each signature commits to the next key) | D2 (advanced) | F6 | For users who want forward security: a stolen current key cannot sign once rotated. Costs 0.1 SILT. |
| **Fixed Falcon-512/1024** (profiles 7, 9) | D2 (advanced) | F6 | Smaller signatures (Falcon-512) or a higher security level (Falcon-1024). |
| **Silt v1 legacy import** (profile 11: account from `silt-ml-dsa-65-account-v9`, context `silt-v2/legacy-mldsa65/v1`) | D2 "import legacy v1" | F6 "legacy account import" | Every migrated balance sits on these accounts, the same address as on v1. Without it nobody can move funds on day one. The Rust SDK has no legacy type yet; `examples/silt_accounts_live.rs` shows the envelope. |
| **Receiving addresses** `silt_…`: 104 characters for rotating PQ, 61 for classical; refuse `tao_`, `bth1_`, `bth2_`, uppercase and whitespace; always show the SS58 account next to it | D3 (send, address book) | F4/F6 (`transfer`, `addr add`) | The descriptor lets a sender check the recipient's key type before paying. Refusing foreign prefixes stops cross-chain paste mistakes. |
| **Signing domains**: `silt/ms/v2/tx` (ML-DSA), `silt/falcon/v1/…`, legacy context; wire format: signed-v4, `MultiAddress::Raw` header, 64-byte `0x4d` carrier signature | D7, D8 (`signPayload` must produce these) | all signing | A signature made with the old `bittensor/…` domain is rejected on Silt. The wallet must use exactly these strings. |
| **Registration flow**: `HashedAccounts.register` (pallet 33, call 0) with `MlDsa65` = 1 / `Falcon` = 2; any account may sponsor; show "0.1 SILT, permanently reserved"; read the live deposit from `HashedAccounts.HashedAccountRegistrationDeposit` | D2, D7 (preview says the deposit is permanent) | F6 | The deposit never comes back. Users must see that before signing (D7: no blind signing). |
| **Rotation**: happens on every transaction for rotating accounts. The wallet must read `MlDsaAccounts.generation` and sign with that generation's key; recovery from the mnemonic alone works at any generation | D2 backup/restore, D11 tests | F6, F7 tests | A wallet that signs with a stale generation is rejected. Recovery must not need signing history. |
| **Fees in SILT only**, shown before signing | D3, D7 | all | `DESIGN.md`: there is no fee payment by selling alpha. |
| **Recreate test wallets** made before Dec 10 | D11 | F7 | The derivation domains changed, so old test mnemonics now map to different accounts. |

Test target for both: rerun `sdk/bittensor-core/examples/silt_accounts_live.rs` against the testnet (B4), and repeat each row from the wallet UI and the CLI.
