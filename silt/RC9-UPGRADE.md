# Testnet rc8c → rc9 upgrade (release note)

rc9 upgrades the running Silt v2 testnet in place: a new node and a new runtime. There is no
re-genesis.

- Source: `silt/npos` at `07997b182` (HEAD).
- Runtime: `spec_version` goes from 501 to 502.
- Built for Linux x86-64 into the Docker volume `silt-a13-bin-rc9-amd64`.

| File | SHA-256 |
|---|---|
| `node-subtensor` | `e047f1b539a3a37d405bbd2acda6eecdd89122d3fea6cf66d3fd2548aabd4eda` |
| `silt_pq` | `45489c5fa0d42c107012cdfc9469f156604c783147cfc3a795b8273623585e5d` (same as rc7) |
| `runtime-rc9.compact.compressed.wasm` (2,468,402 bytes) | `c056f4f11e7a144ef6882bb2679ed9b736f0d977c40edacf31f7d28704104712` |
| `sudo-set-code-rc9.call.hex` (sha256 of the hex **text file**, not of the call: RC-L1) | `dce4d00fa779bcb05dab3b4b37dd699bea5b2a6eba17f6258bebbf934587e7f9` |

## rc9b (the node to roll out with this runtime)

rc9's node had a finality bug: a node that restarted behind (W6's standby val8) could stop
finalizing for good. It dropped every gossiped commit that arrived before its block, and
gossip delivers each commit only once. rc9b holds such commits and catch-ups until their
blocks are imported (`8f18f0bab`). Same runtime: the wasm is still `c056f4f1…`, and the
`set_code` call is unchanged.

- Source: rc9 (`07997b182`) plus `8f18f0bab`, cherry-picked. Volume `silt-a13-bin-rc9b-amd64`.
- `node-subtensor` `a8140e9416e497d97c901059be4b4fffdb56291c87508123bf1373095b5ac645`.
- Use the rc9b node, not rc9's, in step 1 of the rollout below.
- After the rollout, check: val8 catches up and stays finalized through a restart; one A13
  validator stopped for 3 minutes rejoins voting and finalization.

## What changes

Runtime (since rc7's wasm):
- **R-L3:** small nominations below a raised minimum are cleared in `on_idle`, under its weight
  budget, with a cursor (`SmallNominationSweep`), instead of all at once in the sudo call.
- **R-L5:** every stake decrease queues the parent's child-key threshold re-check.
- **R-M4 fix:** the R-M4 migration is not stamped when it stops at its cap, and weighs every
  read. On the testnet it was already stamped by rc7, so it does not run again.
- The `benchmark` genesis preset (sudo Alice, public dev keys) exists only in benchmark builds.
- The 57 unused upstream migration modules are deleted. The `Migrations` tuple stays `()`.

Node (rc8c plus):
- **R-L1:** proven peers skip the vote-verify budget.
- **R-L2:** commit senders rotate over the rounds that actually send.

## What the upgrade changes in storage

Nothing. The rehearsal (`runtime/tests/upgrade_from_spec.rs`) ran rc9 over a copy of the live
testnet state at #9242 (spec 501, 20,565 keys; the copy's trie root equals the block's state
root):
- **0 keys changed** by the upgrade, allowed or not.
- try-runtime `All` (every pallet's pre/post-upgrade checks and `try_state`) passed.
- 5 blocks were produced after the upgrade.

The one new storage item, `SubtensorModule::SmallNominationSweep`, needs no migration: absent
means no sweep, and only sudo raising the nominator minimum starts one. No storage item is
removed; the deleted migration modules held only migration-local aliases.

## Rollout order

1. **Node binaries first, as a rolling restart** onto the rc9 node. rc8c and rc9 nodes
   interoperate; wait until every validator and observer runs rc9.
2. **Then the runtime:** `Sudo.sudo(System.set_code(wasm))`, prepared in
   `sudo-set-code-rc9.call.hex` (`0x0c000002 ++ compact(len) ++ wasm`). Submit it with
   `silt_pq submit <ws> <sudo uri> @/path/sudo-set-code-rc9.call.hex --finalized`.
3. **Then check:** `state_getRuntimeVersion` reports 502; blocks and finality keep advancing.

Syncing the testnet from genesis still needs 4 GB, or 3 GB with smaller caches or archive
pruning (RC8-UPGRADE.md).
