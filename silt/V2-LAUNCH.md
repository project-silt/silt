# Silt v2 at block 400,001: launch plan

Status: plan (Dec 9, 2026). Goal (Lee, Dec 9): Silt v2 takes over from the old chain right
after block 400,000 (**Dec 19, about 12:00 UTC (6 am Chicago), ±5 h**; the moment is set by block
400,000, not the clock: block 194,507 was at 00:02 UTC Dec 12 at a 3.15 s average; recheck Dec 17
and 18). **Go/no-go: Dec 15.** If v2 has not passed
the full dress rehearsal by then, the v47 fallback runs (founder-only finality, no new SILT),
and v2 switches in later. This file is local only, like the rest of the fork.

(Dec 11: copied here from the untracked silt-subtensor worktree so it is committed with the v2
code. Sections before "Public endpoints" are the Dec 9 plan and partly superseded: seats became
NPoS, see NPOS.md and DESIGN.md.)

## How the switch works (halt and restart from state)

The old chain and v2 are different codebases, so an in-place runtime upgrade can't carry the
old nodes across. Instead:

1. **The old chain stops by itself at block 400,000.** Under v46/v47, block 400,000 is the last
   PoW block the runtime accepts. After it, only the founding validator (threshold 1, closed
   roster) can make blocks. If the founder service on the droplet is **stopped before 400,000**,
   the old chain freezes at 400,000 forever. Nobody needs another old-chain release.
2. **Export the state at block 400,000.** A deterministic exporter reads the frozen state from
   any archive node: balances, ML-DSA legacy accounts, nonces, total issuance, `ScpBondedAt`
   and `BondScpParticipation` bonds, and the scheduled v46 voting keys.
3. **Build the v2 genesis from the export.** The genesis builder is deterministic: the same
   export gives the same genesis hash. The v2 genesis records the old chain's block-400,000
   hash and state root, so v2 history provably continues the old chain. Every v46 bond
   becomes a founding seat (`import_founding_seat`, DESIGN.md). SILT supply continues from
   exactly 100,000.
4. **Several parties build the genesis independently.** Lee, the droplet, the Mac observer
   and the NYC standby each export, and the hashes must match. Lee then publishes the
   signed genesis hash (see "Signed genesis" below), and v2 nodes start.

So the v2 **release** ships the node, runtime, exporter and genesis builder before 400,000.
The **genesis file** comes after 400,000, built and checked by everyone.

## What exists vs what's missing

| Piece | State |
|---|---|
| Phase 1 strip, phase 2 order book | Done |
| Phase 3 consensus (Silt slots and finality, seats) | C1–C10 in progress (six-node localnet tests running Dec 9); C11 24 h run left |
| `import_founding_seat` pallet path | Done (3.8) |
| Exporter: old chain state at height N → JSON | **Missing** |
| Genesis builder: export → v2 chain spec (genesis records old hash and state root) | **Missing** |
| Legacy ML-DSA-65 accounts keep every address and balance | Check: `hashed-accounts` exists upstream; map old addresses exactly |
| Emission continuity: halving schedule offset so v2 continues at old height 400,000 | **Decide and build** |
| Mainnet v2 chain spec, bootnodes, release packaging (signed, Linux x86-64 and ARM64) | **Missing** |
| siltcli and wallet against v2 | Partly (siltcli-v2 branch) |
| Docs and site: "v2 starts after block 400,000; install by Dec 18" | **Missing** |

## Day-by-day

| Date | Work | Done when |
|---|---|---|
| Dec 9 | Finish phase 3 C10. Start the C11 24 h run. Write `V2-MIGRATION.md` (exporter format, genesis rules, address mapping, emission offset, seat import) | Spec written; C10 passes |
| Dec 10 | Build the exporter. Run it on a **copy** of real mainnet (current height, from the Mac observer's database). Totals match on-chain issuance to the grain | Export of a real-data copy; totals match |
| Dec 11 | Build the genesis builder. Start a 3-node v2 localnet from the real-data genesis. Every address's balance matches; the founding seats exist | Localnet from real data finalizes |
| Dec 12 | Exporter reproducibility (two machines, same hash). siltcli and wallet against v2. Mainnet v2 chain spec and bootnodes | Same hash on two machines; siltcli sends a transfer |
| Dec 13 | Release packaging and signing script (like v47). Docs and site draft. Security pass on the exporter and genesis | Unsigned bundle staged |
| Dec 14 | **Dress rehearsal:** freeze a copy of mainnet at a height, export on three machines, compare hashes, launch v2 across several nodes, run for 12 h | All pass |
| **Dec 15** | **Go/no-go.** If go: Lee signs; publish the v2 release and announce "v2 starts right after block 400,000; install by Dec 18". If no-go: v47 fallback; set a new date | Decision recorded |
| Dec 15–18 | Operators install. Founding seats register keys. Install on the droplet, Mac observer and standby (ask Lee first) | Installed |
| Dec 18–19 | **Before 400,000:** stop the founder validator on the droplet (ask Lee). At 400,000: export on several machines, compare, Lee signs the genesis hash, start v2 | v2 block 1 finalized |

## Decisions needed from Lee (defaults in brackets)

1. **Block numbering.** [v2 numbers blocks from 0, but emission and halving use
   `400,000 + v2 height`, so the schedule is continuous.]
2. **Phase 3 open question 1, finality speed.** [Keep 30 s rounds.]
3. **Phase 3 open question 2, starting seats.** [Every v46 bond at 400,000 becomes a founding
   seat; the founder's seat uses its existing ML-DSA-65 voting key.]
4. **Who builds the genesis independently.** [Lee's Mac, the droplet and the NYC standby; any
   operator may also check.]

## Fallback

If no-go, nothing changes for operators: v47 already runs founder-only finality with no new
SILT from 400,001. v2 later uses the same halt-and-restart route from whatever height it
switches at. The founder validator then stops at the chosen height instead of 400,000.

## Public endpoints at the switch (Lee, Dec 11)

v2 mainnet keeps **rpc.siltnetwork.org** (wss and https). The v1 chain moves to
**v1-rpc.siltnetwork.org**, which stays up read-only for history.

- **Hosts (MAINNET-INFRA.md 6.5):** at launch, the DNS record for `rpc.siltnetwork.org` moves
  from **silt-relay-admin** to **silt-observer's reserved IP**, which runs the v2 RPC. v1
  stays on **silt-relay-admin**, served as `v1-rpc.siltnetwork.org`; its DNS record and
  certificate are added now, before the launch.
- **rpc.siltnetwork.org never points at a test or rehearsal chain.** The rehearsals (for
  example `silt-v2-rehearsal-h5`) and the public testnet use their own names
  (`testnet-rpc.siltnetwork.org` and rehearsal-specific names), never `rpc`.

The switch goes in this order. **Each droplet step needs Lee's OK at the time.**

1. **v1-rpc goes live as an exact mirror of rpc** on silt-relay-admin (W6 adds the DNS record
   and certificate now):
   `v1-rpc.siltnetwork.org` serves the same v1 HTTPS methods and `/history/v1` as
   `rpc.siltnetwork.org`. Verify it before going on: the same genesis hash, best block and
   history answers from both hosts.
2. **A siltapp release moves its v1 reads to v1-rpc:** `chain/config.mjs` `LEGACY.endpoint`
   and `LEGACY.history`, `live.mjs` `MAINNET.endpoint`, and `history-ui.mjs` `API`. After it
   ships, nothing that reads v1 depends on `rpc.siltnetwork.org`.
3. **rpc points at v2** (after v2 block 1 is finalized): move the `rpc.siltnetwork.org` DNS
   record from silt-relay-admin to silt-observer's reserved IP, where the v2 node's RPC is
   served with WebSocket on (its certificate issued for `rpc.siltnetwork.org` there). siltapp
   sets `V2.endpoint` and `V2.genesis`. Check that `chain_getBlockHash(0)` on
   `rpc.siltnetwork.org` returns the v2 genesis hash Lee signed, and that
   `v1-rpc.siltnetwork.org` still returns the v1 genesis hash with block 400,000 as best.

- **Clients:** siltcli's mainnet network entry uses `wss://rpc.siltnetwork.org` as its
  primary. siltapp, the wallet and the docs say `rpc.siltnetwork.org` is v2 from block 400,001
  and point v1 history to `v1-rpc.siltnetwork.org`.
- **Rollback:** if v2 is no-go after the cut-over, move the `rpc.siltnetwork.org` DNS record
  back to silt-relay-admin (v1), with Lee's OK.

- **History:** `/history/v1/*` stays on `rpc.siltnetwork.org` after the switch, routed on
  silt-observer to the v1 history service, and is also served on `v1-rpc.siltnetwork.org`.
- **Browser wallets:** the v2 RPC on `rpc.siltnetwork.org` must accept WebSocket connections
  from `chrome-extension://` and `moz-extension://` origins (Silt Wallet).

## Signed genesis (Lee, Dec 11)

The v2 genesis hash is signed with the same key and format as the code release:

- **Key:** the ML-DSA-65 release key (`release-public.pem`, fingerprint `f0dc3f15…690f`).
- **File (final schema, W7 SG-1):** `mainnet-genesis.json`, one line of JSON plus `"\n"`,
  exactly these keys in this order, hex lowercase:
  `{"format":"silt-mainnet-genesis-v1","sequence":1,"chain":"silt-mainnet-v2","genesis_hash":"0x<64 hex>","v1_genesis_hash":"0x<64>","v1_height":400000,"v1_block_400000_hash":"0x<64>","export_sha256":"<64 hex, no 0x>","raw_spec_sha256":"<64, no 0x>"}`
- **Made by a tool, never typed:** `python3 -I silt/genesis/make-genesis-manifest.py --export
  export.json --raw-spec silt-mainnet-v2.raw.json --report genesis-report.json --sequence 1`
  recomputes every value from the files (genesis hash from the raw spec, sha256 of the files
  on disk, v1 facts from the export), refuses an export that isn't of v1 block 400,000 or of
  v1 mainnet (genesis `0x3ba972a4…3b0b` pinned, SG-8), requires the raw spec's predecessor
  record to name the same v1 genesis, height, block hash and export sha256 (SG-8), checks the
  genesis report agrees, and writes the exact bytes Lee signs.
- **Sequence (SG-6):** `--sequence` is required. The first launch is 1. **A relaunch** (a new
  genesis after a failed start) uses a number higher than any sequence ever signed, so a
  wallet that saw the old manifest accepts the new one and nobody can replay the old one.
- **Signature:** `mainnet-genesis.sig` = `openssl pkeyutl -sign -rawin` (pure ML-DSA-65,
  empty context) over the exact bytes of the file, newline included.
- **Published:** at the fixed URLs `https://siltnetwork.org/mainnet-genesis.json` and
  `https://siltnetwork.org/mainnet-genesis.sig` (pages repo; Silt Wallet 4.1 has these
  URLs built in; siltnetwork.org sends `Access-Control-Allow-Origin: *`), with copies on the
  GitHub release tag `silt-mainnet-v2-genesis` on project-silt/silt.
- **Checked by:** Wallet 4.1 verifies the signature and compares `chain_getBlockHash(0)` with
  `genesis_hash`.
- **SG-2: rehearsals are NEVER signed with the release key.** They (H5 included) use a test
  key and the format `silt-rehearsal-genesis-v1`; the tool picks it for any
  `silt-v2-rehearsal…` chain and refuses to name the file `mainnet-genesis*`.

## Dec 19 sequence

1. Before block 400,000: stop the founder validator on the droplet (Lee's OK).
2. At 400,000: export on several machines and compare the export hashes; build the genesis
   independently and compare the genesis hashes.
3. **Check the genesis before signing (SG-7). This check MUST NOT be skipped:** wallets
   already on mainnet switch as soon as they see a valid, higher sequence, so a mistaken
   signed file takes them offline until a higher one is published. On the signing machine, start an isolated
   node from the raw spec with **no network at all**: a container run with `--network none`
   (the raw spec lists bootnodes, and `--reserved-only` alone may not stop the node dialling
   them), no seat key, a throwaway base path. Query its RPC from inside the container with
   `docker exec`. Check that `chain_getBlockHash(0)` equals the genesis hash, then run
   `verify_v2.py` against it (also inside the container, or through `docker exec`) with the independently rebuilt spec
   (`--rebuilt-spec`) and the expected genesis, code and params hashes. Stop the node and
   delete its base path. Then write the manifest with `make-genesis-manifest.py --sequence 1`.
   **Lee signs `mainnet-genesis.json`** (he types the passphrase himself).
4. **Publish both files, byte for byte**, before `rpc.siltnetwork.org` points at v2:
   - Publish the EXACT signed bytes: no editor, formatter or git line-ending conversion. Add
     `.gitattributes` with `mainnet-genesis.* -text` to the pages repo beforehand (a commit
     ahead of launch day).
   - The files go in the top folder of `project-silt.github.io` `main`, which serves
     siltnetwork.org and the wallet's backup address (raw.githubusercontent.com); copies (plus
     the raw spec) go on the GitHub release `silt-mainnet-v2-genesis`.
   - After publishing, download both files from `https://siltnetwork.org/` AND from
     `raw.githubusercontent.com`, compare their sha256 with the signed originals, and verify
     each with `openssl pkeyutl -verify -rawin -pubin -inkey release-public.pem`. Only then
     may rpc move (endpoint step 3).
5. Start v2; wait for block 1 to be finalized.
6. Endpoint switch steps 1-3 above (each with Lee's OK); step 3 only after step 4 here.
7. **Only then** the public announcement.

**Relaunch (SG-6).** If v2 has to start again from a new genesis, repeat steps 2-7 with
`--sequence` one higher than the highest ever signed (2 for the first relaunch), and replace
both published files. The relaunch file is signed only after the same isolated-node check
(step 3) passes on the new genesis.

## Operator flags (Dec 12)

- **Archive, RPC and indexer nodes:** `--runtime-cache-size 8`. From the v2 release this is
  also the node's minimum (it keeps at least 8 compiled runtimes; the upstream default is 2),
  so the flag only matters for older binaries. Without it the testnet archive node recompiled
  the wasm continuously at the #10,246 upgrade (740% CPU); with it, 6%.
- **New validators syncing from far behind:** sync first as a plain full node from the public
  bootnodes and RPC nodes (not from other fresh validators), then restart at the tip with
  `--validator --reserved-only --reserved-nodes …`. If a node sits "Idle" well behind the tip,
  recreate it rather than restart it (stage T, Dec 11).
