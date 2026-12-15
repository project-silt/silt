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
| Python SDK (`sdk/python`) against v2 | **Not yet.** sdk/python is not a Silt v2 client yet; use siltcli. Its bindings predate the v2 strip (R10-M1); the rework comes after launch |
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
- **Today's public v1 front is NOT the Mac gateway.** The certificate served publicly differs
  from the Mac gateway's, so the public traffic ends somewhere else. Where it ends is being
  confirmed; the switch steps below assume silt-relay-admin until then.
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
- **Python SDK:** sdk/python is not a Silt v2 client yet; use siltcli. Its generated
  bindings still describe removed pallets (R10-M1, after launch).
- **Rollback:** if v2 is no-go after the cut-over, move the `rpc.siltnetwork.org` DNS record
  back to silt-relay-admin (v1), with Lee's OK.

- **History:** `/history/v1/*` stays on `rpc.siltnetwork.org` after the switch, routed on
  silt-observer to the v1 history service, and is also served on `v1-rpc.siltnetwork.org`.
- **Browser wallets:** the v2 RPC on `rpc.siltnetwork.org` must accept WebSocket connections
  from `chrome-extension://` and `moz-extension://` origins (Silt Wallet).

**The silt-observer front: Caddy rules (W6, Dec 12).** The testnet's WebSocket drops came
from the Caddy container being recreated during deploys. That is fixed:
`deploy/v2-front/v2rpc.caddy` now sets `stream_close_delay 30m`. From now on:
- **Change Caddy's config only with `caddy reload`.** Never restart or recreate the container
  to change it.
- **Make no config change in the launch window.** A reload that really changes the config
  still closes every old stream at once, 30 minutes after the reload.
- **Don't restart the node behind Caddy once the Dec 19 announcement is out.** A restart
  drops every client's stream. The one exception is the documented recovery.

## Boot nodes and genesis values (Lee, Dec 14)

- **Boot nodes in the spec.** The mainnet raw spec's `bootNodes` lists two boot nodes, in this
  order, so a node finds peers without `--bootnodes`. Both are DNS names, never IPs; Lee adds
  the DNS records.
  1. `/dns4/boot1.siltnetwork.org/tcp/30333/p2p/12D3KooWEifqScBC1LbHKd1B2Hiyxnno6Gu6EnUwL3nG22w16Yvv`,
     on silt-observer: **final** (Lee approved; W6 made the node key on that machine).
  2. `/dns4/boot2.siltnetwork.org/tcp/30333/p2p/<peer id>`, on the standby node, a
     non-validator host, so new nodes still find the network if the observer is down:
     **peer id pending** (W6 makes the key there).
  The list is `genesis.MAINNET_BOOT_NODES` and `params.boot_nodes`. `genesis.py` refuses a
  mainnet build, and `verify_v2.py` a mainnet check, while the list is empty, holds a `REPLACE-`
  placeholder, has other hosts or another order, or the params differ from it. The list is part
  of the raw spec, so it changes `raw_spec_sha256`: both names and peer ids must be final before
  the genesis is built and signed.
- **StakeThreshold = 10 alpha** (`genesis.APPROVED_GENESIS_VALUES`), written at genesis and
  checked by `verify_v2.py`.
- **Drand anchor.** `params.drand_round` is one recent quicknet round, picked once when the
  params are finalized for signing and checked against the public beacon. Genesis writes it as
  `Drand::LastStoredRound` and `OldestStoredRound`, so the beacon cannot be anchored at an old
  round; nodes catch up about 49 rounds a block. Mainnet params without it are refused.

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
  URLs built in; siltnetwork.org sends `Access-Control-Allow-Origin: *`), next to the raw
  chain spec.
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
   (the raw spec's `bootNodes` lists the mainnet boot nodes, and `--reserved-only` alone may not stop the node dialling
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
     siltnetwork.org and the wallet's backup address (raw.githubusercontent.com), with the raw
     spec beside them (`.gitattributes` also has `*.raw.json -text`).
   - After publishing, download both files from `https://siltnetwork.org/` AND from
     `raw.githubusercontent.com`, compare their sha256 with the signed originals, and verify
     each with `openssl pkeyutl -verify -rawin -pubin -inkey release-public.pem`. Only then
     may rpc move (endpoint step 3).
5. Start v2; wait for block 1 to be finalized.
6. Endpoint switch steps 1-3 above (each with Lee's OK); step 3 only after step 4 here.
7. **Browser wallet check** (W3), right after `rpc.siltnetwork.org` is switched to
   silt-observer:
   - W3 connects the packaged wallet 4.1 (the shipping build) in Chrome through the public
     `wss://rpc.siltnetwork.org`.
   - **Pass:** the wallet, by itself, does all of the following:
     - fetches `https://siltnetwork.org/mainnet-genesis.json` and `.sig`;
     - passes the signed-genesis check;
     - moves to mainnet without help;
     - shows a known v1 balance (for example Lee's mining account) and its v1 history.
   - Firefox is a separate check, done once its package is released.
   - **On failure:** point the `rpc.siltnetwork.org` DNS record back (Lee's OK) and don't
     announce.
   - Browsers always send an extension Origin on WebSockets, so the front must accept
     `chrome-extension://` and `moz-extension://` origins.
8. **Market indexer** (W6, with Lee's OK), after v2 block 1 is finalized:
   - Start the mainnet siltapp indexer on silt-observer with a **fresh database** and
     `SILTAPP_INDEX_GENESIS` set to the signed genesis hash (`genesis_hash` in
     `mainnet-genesis.json`).
   - Enable the route `https://siltapp.io/market/v1/*`. Wallet 4.1 has it built in.
   - Check that `https://siltapp.io/market/v1/status` reports the v2 genesis hash.
   - Send W4 the genesis hash.
9. **Only then** the public announcement.

**Relaunch (SG-6).** If v2 has to start again from a new genesis, repeat steps 2-9 with
`--sequence` one higher than the highest ever signed (2 for the first relaunch), and replace
both published files. The relaunch file is signed only after the same isolated-node check
(step 3) passes on the new genesis.

**Relaunch: the old database and the signing watermark (H5-3).**

**These steps are for ONE genesis validator (H5-6).** That is v2's launch set: the founder's
validator only. A relaunch with several genesis validators needs its own procedure, decided
and rehearsed before such a relaunch: see the end of this section.

Why the watermark is set aside, from the code:
- Every signature a seat key makes commits to the chain's genesis hash, so signatures from
  two chains can't be confused:
  - block seals sign `("silt/seal/v1", genesis, pre-seal hash)`
    (`primitives/silt-consensus` `seal_payload`);
  - finality votes sign `("silt/finality-vote/v1", genesis, set, round, vote)`
    (`vote_payload`);
  - check-ins, proofs of possession, emergency redraws and gossip hellos also include the
    genesis.
- The node checks votes and seals with its own `client.info().genesis_hash`. The runtime
  checks them with `Seats::GenesisHash`, which it sets at block 1 from block 0's hash, and it
  uses the same value for equivocation proofs.
- The finality gossip protocol is `/<genesis>/silt/finality/1`, so the two chains don't
  even share a channel.
- So a vote or seal from the old chain can't verify on the new one, and it can't be used as
  slashing evidence there.
- This only holds because the relaunch genesis has a **different hash**. A re-signed file for
  the same genesis (a higher sequence, same chain) is not a relaunch: keep everything.
- The watermark file `mldsa65-<key hash>.watermark` records `(seal slot, set, round)` for
  the key, not for a chain.
  - Seal slots are wall-clock time, so they keep rising across chains.
  - Set and round start again at `(0, 1)` on the new chain.
  - **Keeping the old watermark (H5-5)** is safe, but how the key behaves depends on the
    old set:
    - If the old set is **above 0**, the key gets **no voter** on the new chain. The node logs
      "seat N: its key's watermark is in a later set than 0; not voting in this set". It
      still seals blocks, but nothing finalizes until the new chain reaches that set, which
      may be never.
    - If the old set is **0**, the voter starts above the old round and does vote. Finality
      works.
  - The procedure moves the watermark aside in both cases, so the new chain starts from a
    known state.
- Resetting it for the new chain is safe for the reasons above, as long as the key never
  signs on the old chain again.

The steps:
1. **Stop every node of the old chain** (validators, rpc, observers), not only the
   validator. The old chain must not produce or finalize anything more with the key.
2. **Move the old base path aside; never delete it.** Deleting chain data needs Lee's OK.
   For example, `mv <base> <base>.old-<first 8 hex of the old genesis>`.
   - With the default keystore, the old seat keystore is inside it, at
     `chains/<chain id>/seat-keys`. That folder holds the key file `mldsa65-<hash>.json` and
     its watermark `mldsa65-<hash>.watermark`.
   - Record the old watermark's sha256 and its decoded `(seal slot, set, round)`.
   - Leave the moved folder untouched. If the old chain is ever restarted with this key,
     it must use this watermark.
3. **Start on a fresh base path.**
   - Make the new keystore folder `<new base>/chains/<chain id>/seat-keys` (mode 700).
   - Copy only the key file `mldsa65-<hash>.json` (mode 600), **not** the `.watermark`.
   - **Copy the network key as well (H5-4).** Without `--node-key` or `--node-key-file`, the
     node's libp2p identity is `<base>/chains/<chain id>/network/secret_ed25519`, so it
     moved with the base path.
     - A node started with `--validator` **refuses to start** without that file
       (`NetworkKeyNotFound`, sc-cli `node_key_params.rs`). Every other role silently makes
       a new one, which gives it a new peer ID.
     - The peer ID is not tied to a chain, so copy the file (mode 600) to
       `<new base>/chains/<chain id>/network/secret_ed25519`. The validator keeps its peer
       ID, and every peer's `--reserved-nodes` and `--bootnodes` still work.
     - Do the same for each rpc or observer node that others name as a boot node.
     - If the network key is missing, start with `--unsafe-force-node-key-generation` once,
       then update every peer that names the old peer ID.
     - On a node started with `--node-key-file <path>`, nothing moves: keep the flag.
4. **Start once with `--first-use-of-key=i-have-fenced-the-primary`.** "Fenced" here means
   step 1.
   - The key listens for 65 s, then sets its floor at the highest slot and round it has seen
     on the new chain, plus 2 rounds.
   - It writes a new watermark and signs only above it.
   - Remove the flag from the service for every later start. The watermark file now exists,
     so the flag no longer matters, but it must not stay in the unit.
5. **Check:**
   - `chain_getBlockHash(0)` is the new genesis.
   - The local peer ID in the log is unchanged.
   - The log shows "First use of a key without a watermark", then no "not voting" and no
     "later set" line.
   - The finalized height rises.
   - The new watermark shows set 0 and a small round. For one validator, W7 checked the
     floor is set 0 round 2, and the voter starts at round 3.
   - Restart once without the flag and check finality continues.

**Several genesis validators (to be decided before such a relaunch).** Don't start several
validators by first use at the same time.
- A first-use key raises its floor with every verified vote it sees until its own first
  vote, and adds a margin of 2 rounds.
- So one validator's vote can push another's floor past the round it is in, and they can
  stall each other.
- The likely procedure is to give every key a **zero watermark** before the first start,
  instead of first use. That is 24 zero bytes in `mldsa65-<hash>.watermark` (mode 600), the
  same file `seat-key generate` writes.
  - It is safe for the same reason: no signature from the old chain verifies on the new one.
  - **(H5-7) Use it ONLY for a key's first start on a NEW genesis. NEVER use it on a chain
    where that key has already signed.** There it removes the double-signing protection and
    risks slashing.
  - Each key must still run on exactly one node.
  - It has not been rehearsed. Rehearse it on a multi-validator test chain before relying on
    it.

## Operator flags (Dec 12)

- **Adding validators: be in before the era's last session (S-2, stage T Dec 12).**
  - An era is 6 sessions of 4,800 slots (3 s), so 24 hours.
  - Staking elects the next era's validators when the era's **last session starts, 20 hours
    into the era**.
  - Everything a new validator needs must be on chain before that block, or the validator waits
    a whole extra era:
    - the bond;
    - the key (`Seats.set_validator_key`);
    - `validate`;
    - any change to `ValidatorCount`.
  - The new set takes effect when the next era starts, 4 hours after the election.
  - On the testnet, seats 2–7 registered at about #24,200, just after era 1's election at
    #24,000. So they enter at era 2: elected at #52,800, active from #57,600.
  - Mainnet starts with `ValidatorCount = 1`, so no second validator is elected until the
    count is raised.
- **Archive, RPC and indexer nodes:** `--runtime-cache-size 8`. From the v2 release this is
  also the node's minimum (it keeps at least 8 compiled runtimes; the upstream default is 2),
  so the flag only matters for older binaries. Without it the testnet archive node recompiled
  the wasm continuously at the #10,246 upgrade (740% CPU); with it, 6%.
- **New validators syncing from far behind:** sync first as a plain full node from the public
  bootnodes and RPC nodes (not from other fresh validators), then restart at the tip with
  `--validator --reserved-only --reserved-nodes …`. If a node sits "Idle" well behind the tip,
  recreate it rather than restart it (stage T, Dec 11).
