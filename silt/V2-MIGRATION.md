# Silt v2 migration: export, genesis, address mapping, emission, seats

Status: spec, plus the first build of the tools (Dec 9, 2026). Branch `silt/v2-migration`. Local
only, like the rest of the fork. `silt/V2-LAUNCH.md` is the plan this implements, and
`silt/DESIGN.md` is binding. If this file and DESIGN.md disagree, DESIGN.md wins.

**Amended on `silt/npos` (Dec 10): NPOS.md 5.6 wins over this file.** Only balances migrate.
There are no founding seats, seat-key declarations, `seat_keys`, `rehearsal_bonds` or
emergency key: the builder makes one NPoS validator bonded with exactly 1,000 SILT, and v1
bonds return to free balance. The sections below on seats (3, 4, 8 rules 3–5, 9, 13
decisions 4–5, 15) describe the superseded seat design; the export, address mapping,
emission, conservation and predecessor rules still hold.

Tools: `silt/migration/export.py` (state exporter), `silt/migration/genesis.py` (genesis
builder) and `silt/migration/verify_v2.py` (checks a running v2 node against the export). All three need only Python 3.10+ and its standard library, so every party can run them
without building anything. The genesis builder also runs the released v2 node binary once, to
turn the plain chain spec into the raw one.

## 1. The whole route

1. The old chain stops by itself at block **N = 400,000** (V2-LAUNCH.md, "How the switch
   works").
2. **Export** (`export.py`): read the complete state of block N from any archive node and write
   `export.json`. The exporter proves the export is complete and unchanged: it rebuilds the
   state trie from every key and value and checks the root against the block header. It checks
   that the header hashes to the block hash, and that the state names the old genesis hash and
   height N. Every key in the state is classified (section 4). An unknown key or an unsupported
   balance stops the export.
3. **Genesis** (`genesis.py build`): turn `export.json` plus a small signed `params.json`
   (section 9) into the v2 raw chain spec, and print the v2 genesis hash.
4. **Compare:** Lee, the droplet, the Mac observer and the NYC standby each run steps 2 and 3 on
   their own node. The `export_sha256` values must match, and so must the genesis hashes. Lee
   then signs and publishes the genesis hash, and v2 nodes start.

Both tools are deterministic. The same block gives byte-identical `export.json` on every
machine. The same export, params and node binary give the same raw spec and genesis hash.

## 2. Trust chain of an export

| Check | Proves |
|---|---|
| `blake2_256(SCALE(header)) == block_hash` | the header (with its state root) belongs to the agreed block |
| `trie_root_v1(all key/value pairs) == header.state_root` | the export saw **every** key, and no value was changed (a node cannot hide an account) |
| `System::BlockHash(0) == expected old genesis` (`0x3ba9…3b0b`) and `System::Number == N` | the state is the old mainnet's, at height N |
| no child tries (`:child_storage:` keys) | nothing is outside the top trie |
| conservation (section 5) | every grain of SILT is accounted for |

The block hash at height N is the one input that needs agreement. With the founder validator
stopped, block N is the last PoW block, so two miners could still find competing blocks at N.
Each party exports by `--block-hash`; everyone compares the hash first. If the nodes disagree,
Lee names the hash, and every party checks that its own node holds that block.

## 3. Export format `silt-v2-export/1`

`export.json` is canonical JSON (keys sorted, no spaces, ASCII only). Amounts are decimal
strings in grains (1 SILT = 10^9 grains), so JavaScript readers lose no precision. Accounts are
`0x` + 64 lowercase hex characters, the raw 32-byte old account ID. Lists are sorted by account.

```
{
  "format": "silt-v2-export/1",
  "source": { "genesis_hash", "block_number", "block_hash", "parent_hash", "state_root",
              "spec_name", "spec_version", "code_sha256", "timestamp_ms",
              "key_count", "state_version": 1 },
  "accounts": [ { "account", "free", "immature", "nonce" } ],
  "bonds":    [ { "account", "bonded_at", "amount", "voting_key" | null,
                  "voting_key_source": "scheduled" | "current" | null } ],
  "totals":   { "pow_issued", "pos_issued", "minted", "native_burned", "free", "immature",
                "bond_custody", "supply" },
  "records":  { "roster_commitment" | null, "bridge_transition" | null },
  "dropped":  { "<Pallet>::<Item>": <key count>, … }
}
```

- `accounts` has every account with a nonzero `Free` balance, a maturing reward (`Immature`)
  or a `NextNonce`. `immature` is the sum of that account's unmatured mining rewards.
- `bonds` has every `ScpBondedAt` entry. `amount` is the v46 bond (10 SILT, `BOND`).
  `voting_key` is the ML-DSA-65 public key in effect at height N+1:
  `ScpVotingChange[a]` if its start height ≤ N+1, otherwise `ScpCurrentVotingKey[a]`, otherwise
  none. Voting keys can only be scheduled after block 400,000 (`rotation.rs`), so at N = 400,000
  **every bond is exported without a key**. Keys matter only if v2 switches at a later height
  (the V2-LAUNCH.md fallback).
- `export_sha256` is the SHA-256 of the canonical file. The exporter prints it, but it is not
  stored inside the file.
- `--pairs-out` also writes every raw key and value. This is useful for audits, and
  `export.py --pairs-in` re-exports offline from that file. A different machine can repeat the
  whole check without a node.

## 4. What is carried, recorded, dropped or refused

Every key of the state falls into exactly one class. The registry is in `export.py` (`ITEMS`)
and lists all 183 storage items of the v47 runtime source, plus FRAME `System` and the raw keys.

| Class | Items | Rule |
|---|---|---|
| **Carry** | `Silt::Free`, `Silt::Immature`, `Silt::NextNonce`, `ScpBondedAt`, `ScpBondCustody`, `ScpVotingChange`, `ScpCurrentVotingKey`, `ScpVotingOwner` | decoded into `accounts` / `bonds` |
| **Totals** | `Silt::PowIssued`, `Silt::PosIssued`, `Silt::NativeBurned`, `SiltTransactions::NativeTotals` | decoded and cross-checked (section 5) |
| **Record** | `ScpRosterCommitment`, the bridge record `silt/private-scp/pow-transition/v1`, `SiltTransactions::MiningTimestamps[N]`, `:code` (SHA-256) | copied into `source` / `records` |
| **Drop** | `System::*` except the checks above; chain flags and parameters (`Silt::Params`, `ProfileId`, `BootstrapHeight`, `AnchoredLaunch`, `EconomyEnabled`, `SessionsEnabled`, `MiningStartMillis`, …); `SiltTransactions::{Enabled, Difficulty, MinLaunchValidators, StakingSlot, ReleaseStewards, AppliedUpgrade}`; `SiltSubnets::ParallelEnabled`, `SiltDelegation::MemberLayoutComplete`, `SiltParticipation::EqualVotesFrom`, `SiltStake::MiningExits`, `PrivateScpEnabled`, `ScpAdmissionOpen`, `ScpLastSlot`; pallet storage versions; `silt:genesis:message` (recorded by hash) | counted in `dropped`, never affects a balance |
| **Refuse** | everything that holds or owes SILT or alpha and has no v2 mapping yet: `Silt::{Bonds, Nominees, Elected, FirstElection, TerminalPow}`, all of `SiltStake`, `SiltDelegation`, `SiltMarket`, `SiltSubnets`, `SiltRewardBuy`, `SiltServices`, `SiltEconomy`, `SiltCustodyMigration::Offers`, `SiltAccountAuth::PublicKeys`, the SCP escrows (`ScpRewardEscrow`, `ScpUnassigned`, `ScpOutstanding`, `ScpDelayedEscrow`, …) | export fails unless the item is absent or holds its zero value |
| **Unknown** | any other key | export fails |

Why refuse instead of drop: a dropped balance would silently destroy someone's SILT. At block
113,430 every refused item is absent (section 12), and none of them can fill up before 400,000
under v46/v47. Staking, nominations, the market, subnets and services stay closed until the SCP
handoff, and the SCP escrows are written only after 400,000. If one does appear, the exporter
names it and the spec must gain a rule before the migration goes ahead.

## 5. Conservation checks (all must hold to the grain)

The old runtime's own invariant (`lib.rs`, "balances and issuance disagree") is, for the
classes v2 accepts:

```
Σ Free + Σ Immature + ScpBondCustody + NativeBurned  ==  PowIssued + PosIssued  ==  supply_through(N)
```

- `supply_through(N) = issued_through(min(N, 400,000))`: 0.25 SILT per block, so exactly
  **100,000 SILT** at N = 400,000 (v47 mints nothing after 400,000).
- `ScpBondCustody == 10 SILT × |ScpBondedAt|`.
- `NativeTotals.free == Σ Free`, `NativeTotals.immature == Σ Immature`; its `bonds`,
  `nominations`, `candidates` and `nominators` are 0.
- `totals.minted = PowIssued + PosIssued`, and `totals.supply = minted − NativeBurned`. This is
  the SILT that still exists, which v2 must hold to the grain.

## 6. Address mapping (legacy ML-DSA-65 accounts)

- The v2 `AccountId32` of every old account is **the same 32 bytes**. Old address strings use
  ss58 prefix 42 and so does v2, so every address string also stays the same.
- An old ML-DSA-65 account ID is `SHA-384("silt-ml-dsa-65-account-v9\0" ‖ public_key)[..32]`
  (`substrate/consensus/src/lib.rs`, `account_id`). The genesis builder never needs the key. It
  places balances by ID.
- **Legacy signer (built, commit 9f1df69e8).** v2's native accounts derive IDs differently
  (`blake2_256("silt/hashed/v1/account" ‖ descriptor)`), so v2 has a **legacy ML-DSA-65
  profile** (algorithm 11) in its existing ML-DSA signer wire format. It is
  `Address::Raw(SignerAddress)` (5,367 bytes): `account ‖ version 2 ‖ algorithm 11 ‖ generation 0 ‖
  public key ‖ next_commitment ‖ signature`, with the 64-byte `0x4d` Ed25519 carrier signature.
  - The runtime accepts it iff `account == SHA-384(v9 domain ‖ pk)[..32]`, the generation is 0,
    `next_commitment` is the key's commitment (`SHAKE256-64("silt/ms/v2/key" ‖ [2, 4] ‖ pk)`),
    and the signature verifies. The signature is pure ML-DSA-65 under the context
    `"silt-v2/legacy-mldsa65/v1"` over `"silt/ms/v2/transaction" ‖ header ‖ SCALE(call,
    extensions, implicit)`. The payload includes the v2 genesis hash, so no old-chain signature
    can be replayed, and the algorithm byte and context keep it apart from native accounts.
  - Only accounts listed in the genesis field `hashedAccounts.legacyAccounts` may use it. The
    builder lists every old account there (dust included; section 8). Each gets a permanent
    legacy record, which makes it **protected**: ordinary sr25519/ed25519 signatures can never act
    for it, even when its ID happens to be a curve point. Each is also **retained**: its nonce
    starts at 1 and never returns to 0, so a signed transaction cannot be replayed after the
    account empties.
  - It works for every call, including `rotate_seat_key`.
  - Reference: `primitives/hashed/src/mldsa.rs`, `runtime/src/mldsa_legacy_tests.rs`. The v1
    address vector (seed `0x01..0x20` → `5D6FeUc…ugsH`) is a test.
  - siltcli-v2 and the wallet sign with it.
- Old mainnet launched at spec 33 (`silt-pq`), after sr25519 spending was removed in v32, so
  every mainnet account is an ML-DSA-65 account. The exporter does not need to tell them apart.
- **Nonces** are exported for the record but not applied. v2 nonces start at 0. Old signatures
  bind the old genesis hash and domain (`silt-sdk-localnet-v1/action`), so they can never
  verify on v2. A carried nonce would protect nothing.

## 7. Emission continuity

- v2 numbers blocks from 0 (V2-LAUNCH.md decision 1, default). The SILT schedule runs by
  `silt_height = block + SiltHeightOffset`, with **`SiltHeightOffset = N`** (genesis field
  `subtensorModule.siltHeightOffset`). v2 block 1 is height 400,001 and pays 0.25 SILT to the
  seats. The first halving is at height 42,000,001, as on the old chain.
- **`SiltMinted = totals.minted`** (100,000 SILT at N = 400,000). It caps `mintable()` against
  `issued_through(height)` and the 21M limit, so v2 can never mint past the old schedule. It has
  no genesis-config field, so the builder writes the raw key
  `twox128("SubtensorModule") ‖ twox128("SiltMinted")` (u64 LE) into the raw spec. The test
  reads it back from the running node.
- `balances.TotalIssuance` and `subtensorModule.balancesIssuance` both equal `totals.supply`.
  Burned SILT stays burned. It still counts as minted against the cap, but no account holds it.
- `subtensorModule.subnetRegistrationStartBlock = 0`: v2 *is* the post-switch chain, so subnet
  registration opens at block 1 (DESIGN.md, "Subnets are permanent").

## 8. Genesis rules

The builder computes the following, all deterministic and in this order:

1. **Balance per account** = `free + immature + bond_amount` (the bond is restored to the
   account, then held again by the seat). Unmatured mining rewards mature at genesis: on the old
   chain they would have matured within 100 blocks, and those blocks never come.
2. **Dust:** an account without a seat whose balance is below v2's existential deposit (ED =
   500 grains) cannot exist on v2. Its grains go to the **seat reward pot**
   (`PalletId(*b"silt/sts")` = `"modl" ‖ "silt/sts" ‖ 0×20`). That keeps the supply exact, and
   the value goes to chain security. Each dust account is listed in the genesis report.
3. **Pot and seat ED:** the pot must hold at least ED, or the seats pallet would *mint* ED at
   genesis and break the exact supply. A founding-seat owner needs `bond + ED`. Any shortfall in
   either comes from `params.ed_sponsor`, one account named in the params (default: Lee's
   founder account). The genesis report shows the exact grains moved. If the sponsor cannot
   cover it, the build fails.
4. **Founding seats:** one per `bonds` entry, ordered by `(bonded_at, account)`. That order sets
   the seat IDs. Each is `{owner, key}`:
   - `key` = the exported `voting_key`, else `params.seat_keys[owner]`, else empty (keyless).
     Setting both to different keys is an error. A `params.seat_keys` entry for an account
     without a bond is an error: only an old-chain bond creates a seat.
   - `key` = the exported `voting_key`, else the key from a verified **seat-key declaration**,
     else `params.seat_keys[owner]` (rehearsals only; reported `"unverified"`). Two different
     keys for one seat is an error.
   - The pallet imports keyed seats as `Active` with no probation and outside the growth cap.
     Keyless seats start `Inactive` with a `FoundingDeadline` of 168 epochs (7 days). The owner
     registers a key with `rotate_seat_key`, signed by the old account through the legacy
     signer. If the seat's first check-in comes before the deadline, the seat joins the eligible
     set at the next epoch start, outside the normal queue and cap, exactly once (commit
     f731aa883). Otherwise the normal rules apply. Genesis needs at least one keyed seat, or the
     build fails.
5. **Seat parameters** come from `params.seats` (mainnet: PHASE3.md section 2 values; 30 s
   rounds per decision 2), plus `emergencyKey`.
6. `sudo.key` = `params.sudo`: `null`, an account, or `{"multisig": {"threshold", "signatories"}}`.
   A multisig's account is pallet-multisig's **safe** derivation (`safe_multi_account_id`:
   `blake2_256(SCALE("silt/safe-multisig/v1", (sorted signatories, threshold)) ‖ attempt)`,
   the first candidate that is not a curve point). So no classical key can ever sign for it, and
   the signatories act through `as_multi` in safe mode. **Mainnet (decision 6):** this must be the
   2-of-3 steward multisig, and the builder refuses anything else. It is **removed after 3
   months**: the report gives `remove_by_block` = 90 days of 3-second blocks = block 2,592,000.
   By then the stewards call `sudo.remove_key` through the multisig. The runtime does not
   enforce it (section 14).
7. Every old account (every exported account and bond owner, dust included) goes into
   `hashedAccounts.legacyAccounts` (section 6). The builder also writes
   `AdminUtils::HashedAccountsEnabled = true` into the raw genesis. It defaults to false, and no
   pallet genesis config sets it. While it is false the runtime refuses every legacy signature,
   so no migrated wallet could transfer or register a seat key. The builder refuses to finish
   if legacy accounts exist and the switch is off; `verify_v2.py` checks it on the live chain.
   The siltcli session found this: its legacy transfer on the e2e chain failed with BadProof.
8. Chain spec: `id` and `name` from params, `chainType: "Live"`, `protocolId` from params,
   `properties` `{ss58Format: 42, tokenDecimals: 9, tokenSymbol: "SILT"}`, `bootNodes` from
   params, no `badBlocks`, no code substitutes. The runtime code is the one built into the
   release node. Its SHA-256 must equal `params.runtime_code_sha256` when that is set
   (mainnet: always).
9. **Predecessor record** (raw key `silt:v2:predecessor`, like the old chain's
   `silt:genesis:message`; keys starting with `:` are reserved by Substrate), SCALE-encoded:
   `(format: u8 = 1, old_genesis: [u8;32], height: u32, block_hash: [u8;32], state_root: [u8;32],
   export_sha256: [u8;32], params_sha256: [u8;32])`. It is in the genesis state, so the v2
   genesis hash commits to the exact old block, its state root, the export and the params.
   Anyone can read it with `state_getStorage`.

**Founding-seat keys at N = 400,000.** No v46 bond has a voting key at 400,000 (section 3), so
only declarations can make seats Active at block 1. Without them, v2 starts with a committee of
one, the risk DESIGN.md "Founding seats" warns about. Keyless seats still join within 7 days
through the founding fast path, once their owners register a key and check in. So:

- **Required (Lee):** the founder bonds once with `BondScpParticipation` from the founder
  account before 400,000, and declares the founding roster's voting key (`founder-public.json`)
  for it. This is the founder's seat (decision 3). On a rehearsal, `params.seat_keys` may give
  the key directly instead.
- **Seat-key declarations (decision 5; built).** Before 400,000, each bonder declares the
  ML-DSA-65 seat key of its founding seat. A declaration (`silt-v2-seat-key-declaration/1`) is
  two signatures over `m = "silt-v2/seat-key/v1" ‖ old_genesis ‖ account ‖ seat_key`:
  - the **old account** signs `m` with its v1 key (pure ML-DSA-65, context
    `"silt-v2/seat-key/v1"`) and includes its public key, so the verifier checks that the
    account ID derives from it;
  - the **seat key** signs `m` (context `"silt-v2/seat-key-pop/v1"`), its proof of possession, so
    nobody can declare someone else's key or make two seats share one.

  The seat key may not be the account key. Fields are strict:
  `{format, old_genesis, account, address?, account_public_key, seat_key, account_signature,
  seat_pop}`, all `0x` hex.

  How a bonder makes one:
  1. `node-subtensor seat-key generate --seat-keystore-path DIR`.
  2. `node-subtensor v2-migration sign-declaration-pop --seat-keystore-path DIR --key-hash H
     --account <ss58>`, which prints the seat key and its PoP.
  3. `siltcli seat declare`, which signs the account half from the v1 key file and writes the
     declaration. `node-subtensor v2-migration declare` does both halves from a raw v1 seed.

  Lee collects the files into one JSON array, and `params.seat_key_declarations` pins it by
  `{file, sha256}`. Every builder runs `node-subtensor v2-migration verify-declarations` on it
  (`genesis.py` does this itself). That fails on any invalid declaration, a repeated account or
  a repeated seat key. Every declared seat is Active at block 1. **Mainnet keys come only from
  declarations**: `params.seat_keys` is refused there. The founder declares too.
  Reference: `primitives/silt-consensus/src/v2_declaration.rs`, `node/src/v2_migration_cli.rs`.

## 9. `params.json`

```
{
  "format": "silt-v2-params/1",
  "network": "mainnet" | "rehearsal",
  "id": "silt-v2", "name": "Silt", "protocol_id": "silt-v2",
  "boot_nodes": [ "/dns4/…/p2p/…" ],
  "expect": { "old_genesis": "0x3ba9…3b0b", "block_number": 400000,
              "block_hash": "0x…", "export_sha256": "…" },
  "runtime_code_sha256": "…",
  "sudo": null | "<ss58>" | { "multisig": { "threshold": 2, "signatories": [ "<ss58>", … ] } },
  "ed_sponsor": "0x<account>",
  "seats": { "epochLength": 1200, …, "emergencyKey": "0x…" },
  "seat_key_declarations": { "file": "declarations.json", "sha256": "…" },   // relative to params
  "seat_keys": { "0x<account>": "0x<1952-byte ML-DSA-65 key>" },             // rehearsal only
  "rehearsal_bonds": [ "0x<account>", … ]          // rehearsal only
}
```

- `expect` pins the export. The builder refuses an export whose source does not match, so a
  builder cannot build from the wrong block by mistake.
- **`network: "rehearsal"`** exists only for tests on real data from before 300,000, when the
  state has no bonds yet. `rehearsal_bonds` moves 10 SILT of each listed account's own balance
  into a bond, exactly as `BondScpParticipation` would. The chain ID must start with
  `silt-v2-rehearsal`. A `mainnet` params file with `rehearsal_bonds` is refused.
- Lee signs `params_sha256` together with the genesis hash. The params hash is also committed
  in the predecessor record.

## 10. Commands

```
# 1. Export (any archive node; repeat on each machine)
python3 -I silt/migration/export.py --rpc http://127.0.0.1:9944 \
    --block-hash 0x… --expect-genesis 0x3ba9…3b0b --expect-height 400000 \
    --out export.json [--pairs-out pairs.json]
# prints: export_sha256, supply, accounts, bonds

# 2. Genesis (the released v2 node; --docker-image runs a Linux binary from macOS)
python3 -I silt/migration/genesis.py build --export export.json --params params.json \
    --node /path/node-subtensor [--docker-image IMAGE] --out-dir out/
# writes out/silt-v2.plain.json, out/silt-v2.raw.json, out/genesis-report.json
# prints: genesis_hash, params_sha256, export_sha256

# Check any raw spec's genesis hash without a node
python3 -I silt/migration/genesis.py hash out/silt-v2.raw.json

# Before the halt: bonders make declarations; Lee and every builder verify them
node-subtensor v2-migration sign-declaration-pop --seat-keystore-path DIR --key-hash 0x… --account <ss58>
node-subtensor v2-migration declare --seat-keystore-path DIR --key-hash 0x… --legacy-seed-file seed.hex --out d.json
node-subtensor v2-migration verify-declarations declarations.json

# 3. Check a running v2 node: balances, seats, issuance, offset, SiltMinted, record,
#    legacy records and nonces, sudo, founding key windows
python3 -I silt/migration/verify_v2.py --rpc http://127.0.0.1:9944 --export export.json \
    --params params.json --report out/genesis-report.json --expected-genesis 0x… \
    --expected-code-sha256 <SHA256SUMS of silt/repro/build.sh> --rebuilt-spec <your rebuilt raw spec> \
    --expected-params-sha256 <the params hash Lee signed>
```

What a verifier must supply (R-L4, W7). Each of these checks is only as independent as its inputs.

- **Build the runtime and the node from source with the reproducible recipe**: `silt/repro/build.sh linux/amd64 ~/silt-out/ node` at the tagged commit (silt/REPRODUCIBLE.md). Use that node for `genesis.py build --node`.
  - `SHA256SUMS` in the output directory gives `--expected-code-sha256`: the sha256 of `node_subtensor_runtime.compact.compressed.wasm`, the bytes under `:code`.
  - An ordinary `cargo build` embeds machine-specific paths (the toolchain directory, `CARGO_HOME`, the checkout). Its wasm does not match, even from the same commit. The recipe pins the image, toolchain, paths and wasm profile, and gives the same bytes on any linux/amd64 host, native or emulated on Apple silicon.
  - Apart from `:code`, the rebuilt genesis state comes from the node's GenesisBuilder.
  - A rebuild with the released binary would only repeat that binary's output.
- **Get `--expected-params-sha256` from Lee's signed announcement**, not from the spec or report under test.
  - The predecessor record inside the spec carries a params hash too.
  - A tampered spec would carry a matching one.
- **Run the node you check with `--state-pruning archive`.**
  - `verify_v2.py` reads the state at block 0.
  - A pruning node discards it after 256 blocks, and the checks then fail to read it.

## 11. Tests

- `python3 -I -m unittest discover -s silt/migration/tests` (stdlib only):
  - trie-root vectors (empty trie, inline and hashed values, branches with values; V0 and V1);
  - SCALE, ss58, twox and old-account-ID vectors;
  - synthetic old states built in the test (Free, Immature, bonds with and without voting keys,
    scheduled keys before and after N+1, burned SILT, dust). Each export is checked against its
    expected totals;
  - refusals: an unknown key, a nonzero `Bonds` entry, a broken state root, a wrong genesis,
    supply off by one grain, `ScpBondCustody` not matching the bonds;
  - genesis rules: balances, dust to the pot, ED sponsor, seat order, key conflicts, rehearsal
    guard, predecessor record encoding.
- Real data (section 12): export a copy of the Mac observer's archive database, rebuild it from
  the pairs file offline, build a rehearsal genesis, start the v2 node on it, and read back
  every balance, the seats, `SiltMinted`, the offset and the predecessor record.

## 12. Results on real mainnet data (Dec 9, 2026)

**Source.** An APFS clone of the Mac observer's archive database
(`~/silt-mainnet/node/chains/silt-mainnet/paritydb`, copied 00:32 UTC). The observer kept
running and was not paused or restarted. The copy ran under the v47 release binary
(`scp-v47-5611970d`) in a separate offline container (no peers). Its tip was block **113,430**
(`0x7200…4c8e`), spec `silt-pq/33`.

**Export** (`export.py --rpc … --height 113430 --pairs-out …`):

| Check | Result |
|---|---|
| keys read | 412 (no child tries) |
| header hash == block hash | ✓ |
| trie root V1 of all 412 pairs == header state root `0x3e23…d9fa` | ✓ (V0 does not match, as expected) |
| `System::BlockHash(0)` == mainnet genesis `0x3ba9…3b0b` | ✓ |
| `:code` SHA-256 | `80f62e06…4dbc`, equal to `predecessorWasmSha256` in the v47 `activation.json` |
| unknown or refused keys | none. Dropped: 18 flag, parameter and storage-version keys, and 267 `System` keys (257 of them `BlockHash`) |
| accounts | 3 with `Free` (one with `NextNonce` 1), 100 `Immature` rewards (all for one miner) |
| Σ Free + Σ Immature | 28,332.5 + 25.0 = **28,357.5 SILT** |
| = `PowIssued` = `supply_through(113,430)` = 113,430 × 0.25 | ✓ to the grain (28,357,500,000,000) |
| `NativeTotals` == the records | ✓ |
| bonds | 0 (v46 starts at 300,000) |
| `export_sha256` | `7681a4f9…6750` |
| offline re-export from the pairs file | byte-identical |

Before the tool existed, the same totals were checked by hand against `NativeTotals` and
`PowIssued` read straight from RPC.

**Genesis** (rehearsal params, `silt-v2-rehearsal-113430`). The two accounts with at least
10 SILT got rehearsal bonds and public test seat keys (`Rehearsal-A`, `Rehearsal-B`).
`ed_sponsor` was the largest account. The v2 node binary was the phase 3 C10 build
(`node-subtensor` SHA-256 `7cf30429…3253`, runtime code `9cc61cc5…2eb5`).

- Genesis hash `0x8cbb7884…6e11`, computed by `genesis.py` from the raw spec. The node
  reported the same hash at startup. A second build from the offline export gave a
  byte-identical raw spec and report.
- `verify_v2.py` against both nodes: all 11 checks pass. The 4 accounts on chain are exactly
  the 3 old accounts plus the seat pot. Every balance matches, both seat owners hold the
  10 SILT bond, `Balances::TotalIssuance` = `SubtensorModule::TotalIssuance` = 28,357.5 SILT,
  `SiltMinted` = 28,357.5 SILT, `SiltHeightOffset` = 113,430, and the predecessor record is
  correct. The sponsor paid 500 grains (the pot's ED); there was no dust.
- Two v2 nodes (one founding seat each, mainnet seat parameters, 30 s rounds) produced blocks
  and **finalized** (best #40, finalized #27 at the first check). They minted exactly 10 SILT
  over those 40 blocks (0.25 per block, heights 113,431–113,470).

Not covered by real data: bonds, voting keys, `ScpBondCustody`, `NativeBurned`, dust, and the
v46 bridge record. The unit tests cover them on synthetic states (section 11) until mainnet
passes 300,000.

## 13. Decisions (Lee, Dec 8)

1. Block numbering: v2 starts from 0, with `SiltHeightOffset = 400,000` (V2-LAUNCH.md).
2. Unmatured mining rewards at 400,000 mature at genesis and are credited to the miner.
3. Dust below ED goes to the seat reward pot. ED shortfalls are paid by `ed_sponsor`, the
   founder account.
4. The founder seat: the founder bonds 10 SILT on the old chain before 400,000. Its seat key is
   the founding-roster key.
5. Seat-key declarations before 400,000, so that declared founding seats are Active at block 1.
   Built before the Dec 14 dress rehearsal (section 8): the verifier subcommand and a siltcli
   `declare` command.
   **Fallback approved:** a founding seat that is still keyless gets a one-time fast path. Its
   first key registration within `FOUNDING_KEY_WINDOW` epochs after genesis makes it Active
   from the next epoch, with no probation and outside the growth cap (section 8).
6. `sudo` on v2 mainnet is the **2-of-3 steward multisig**, and it is **removed after 3
   months** (section 8, rule 6).
7. Halt height if no-go: the same tools work for any N (`supply_through` follows v47's
   no-subsidy rule).

## 14. Risks and open items

- **v46 state cannot be tested on real data before go/no-go.** Mainnet reaches 300,000 (the
  bridge to v46, the first bonds) around Dec 15–16, after the Dec 14 dress rehearsal. Bonds,
  `ScpBondCustody`, the roster commitment and the bridge record are covered only by synthetic
  states until then. Re-run the exporter on a copy at about 300,100 and again a day before
  400,000.
- **To do (Lee, Dec 8): the runtime removes sudo itself.** Sudo removal after 3 months must
  be enforced, not promised. Add a runtime constant `SudoRemovalBlock = 2_592_000` (90 days
  of 3-second blocks after v2 genesis) and an `on_initialize` hook that, at that block, clears
  `Sudo::Key` (and emits `KeyRemoved`) if it is still set. From then on, no call can set a
  new sudo key except a runtime upgrade, which itself needs sudo or governance. The genesis
  builder records the removal block in the report. Tests: the key is cleared at exactly that
  block, an earlier `sudo.remove_key` makes the hook a no-op, and the steward multisig can't
  call sudo after it. The user docs (`docs/security.md`, Trust assumptions) already describe
  the enforced rule.
  - Build before the Dec 14 rehearsal (Lee, Dec 8; handed to the fork sessions).
  - Close two side doors, or the docs' "nobody can push an on-chain change" is false: (a) at
    the removal block, cancel every `Scheduler` agenda entry with a Root origin, and refuse new
    Root-origin schedules that target a block at or after it; (b) force-exit `SafeMode` if it is
    active (it is root-only, so nobody could exit it later). Tests for both.
  - Public docs: `GOVERNANCE.md` (repo root) says no council, senate or token vote replaces
    sudo. Keep it that way: the triumvirate is already removed (pallet index 8).
- siltcli `seat declare` and legacy signing in siltcli and the wallet are built by their own
  sessions against the formats in sections 6 and 8.
- `SiltMinted` and the predecessor record are written as raw keys. A later runtime could add
  typed genesis fields instead. The genesis hash would not change if the encoding is the same.

## 15. Dress rehearsal (Dec 14): required end-to-end account test

The rehearsal does not pass without this test. It uses accounts made with today's tools from
fresh test seeds, carries them through the real migration path, and then uses them on v2 with
the same secrets. Never use a real account or seed.

**Setup on the old chain** (a disposable copy of mainnet run by the v47 lab node, or mainnet
itself once it is past 300,000):

1. Create the accounts with the released tools, with signatures checked:
   - one account in **Silt Wallet 3.x** (the 24-word recovery phrase);
   - two accounts with **siltcli v1** (`siltcli wallet create`: encrypted SILTML31 key files
     with a password; siltcli v1 has no seed phrase): `seat` and a funder.
2. Fund them with ordinary v1 transfers sent by siltcli v1. Wallet 3.x can't sign on v1
   mainnet (no finality), so it only receives.
3. `seat` bonds 10 SILT with `siltcli participate` (needs block 300,000 or later).
4. Let both test accounts **receive mining rewards** in the last 100 blocks before 400,000, so
   that they still hold **unmatured** rewards at the halt (`--mine-to` on the lab node).
5. `seat` declares its v2 key: `node-subtensor seat-key generate`, then
   `node-subtensor v2-migration sign-declaration-pop`, then `siltcli wallet import-legacy`
   and `siltcli seat declare`. Check the result with
   `node-subtensor v2-migration verify-declarations`.
6. Export at 400,000, build the genesis with the declaration (section 10), start a v2 validator
   holding `seat`'s key, and run `verify_v2.py`.

**Checks on v2.** Each check is pass/fail and all four must pass:

| # | Check | Pass when |
|---|-------|-----------|
| 1 | Right balance | Silt Wallet v2 (legacy phrase import of the 3.x words) and siltcli v2 (`wallet import-legacy` of the v1 key file) show the v1 address unchanged and a balance equal to the export's free plus unmatured amount (plus the 10 SILT seat hold for `seat`). |
| 2 | Send SILT | Silt Wallet v2 sends from the 3.x account, and siltcli v2 sends from the siltcli v1 account. Both are included in a block, and the balances fall by amount plus fee. |
| 3 | Founding seat | `siltcli seat status` shows `seat` **Active** with its key, and the validator holding the declared key produces and finalizes blocks. |
| 4 | Unmatured rewards | Each send in check 2 spends more than the account's matured v1 balance, so it spends the rewards that were unmatured at 400,000. |

**Lab run (Dec 9, 2026). All four checks passed.**

- Tools: Silt Wallet 3.7.9 and siltcli 1.0.0rc5, both verified against the release key
  (`f0dc3f15…690f`).
- Chain: v47 lab node on a disposable copy of the mainnet archive (tip 119,120), advanced with
  the synthetic `seed_archive_boundary` blocks at 299,999 and 399,959. Everything else was
  real blocks and transactions:
  - the bridge to silt-pq 47 at 300,000;
  - siltcli v1 transfer bank-a → seat, 30 SILT (before #300,211);
  - `seat participate` (#300,211);
  - seat → Wallet 3.x account, 5 SILT (#300,217);
  - rewards mined to the 3.x account (#399,960–399,980) and to `seat` (#399,981–400,000).
- Export at 400,000: 7 accounts, 1 bond, 100,000 SILT.
  - The 3.x account had 5 free and 5.25 unmatured.
  - `seat` had 14.9998 free, 5 unmatured and the 10 SILT bond.
- Genesis `0x15ae46a7…0a365`: `verify_v2.py` passed every check.
- Check 1 passed:
  - Wallet v2 showed the address `5Hfvae6m…rMRMTq` and a balance of 10.25 SILT.
  - siltcli v2 showed `seat` with 20.000 SILT free and 10 held. (The exact free balance is
    19.9998; siltcli displays three decimals.)
- Check 2 passed:
  - Wallet v2 sent 8 SILT (block #46, fee 0.0003).
  - siltcli v2 sent 17 SILT (block 29, fee 0.000345).
  - The on-chain nonces and balances match.
- Check 3 passed: `seat status` shows Active, with key generation 0 and the key present. The
  validator finalized with the declared key.
- Check 4 passed: 8 > 5 matured (3.x account) and 17 > 14.9998 matured (`seat`).

For Dec 14, repeat this on the rehearsal network with the release candidates. The lab
procedure is in `silt/migration/rehearsal-accounts.md`.
