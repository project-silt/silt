# Testnet rc6 → rc7 upgrade (release note)

rc7 upgrades the running Silt v2 testnet in place. There is no re-genesis: the accounts,
stakes, subnets and history are all kept.

- Source: `silt/npos` at `702e2f581`.
- Runtime: `spec_version` goes from 500 to 501.
- Built for Linux x86-64 into the Docker volume `silt-a13-bin-rc7-amd64`.

| File | SHA-256 |
|---|---|
| `node-subtensor` | `41f0f472fbaa0522a76df6d6f9a0aafa599f5c43438e1fe86e716dd82e75607e` |
| `silt_pq` | `45489c5fa0d42c107012cdfc9469f156604c783147cfc3a795b8273623585e5d` |
| `runtime-rc7.compact.compressed.wasm` (2,489,857 bytes) | `e6827f6113a44b044779c3210ae36543d465de6136f33c66feac6cd999e5578d` |
| `sudo-set-code-rc7.call.hex` (sha256 of the hex **text file**, not of the call: RC-L1) | `a5ec70ea11d04614304861314cd48f5d9bf916bec117b88204cc7a66de4c100e` |

## Rollout order

1. **Node binaries first, as a rolling restart.**
   - rc6 nodes tolerate rc7's new hello message: they score it as an undecodable message and carry on.
   - The commit cadence is unchanged at three members.
   - Wait until every validator and observer runs the rc7 node.
2. **Then the runtime.**
   - The call is `Sudo.sudo(System.set_code(wasm))`, prepared in `sudo-set-code-rc7.call.hex` as `0x0c000002 ++ compact(len) ++ wasm`.
   - Submit it with `silt_pq submit <ws> <sudo uri> @/path/sudo-set-code-rc7.call.hex --finalized`.
   - The `@file` form is required, because the call is too large for a command-line argument.
   - The 2.5 MB call fits the 10 MiB block length.
3. **Then check:**
   - `state_getRuntimeVersion` reports 501;
   - blocks and finality keep advancing;
   - `SessionHistory`'s last entry equals `Session::CurrentIndex`.

## What the upgrade changes in storage

The rehearsal (`runtime/tests/upgrade_from_spec.rs`, run on a copy of the rc6 testnet state) found exactly two changed keys.

- **`SubtensorModule::HasMigrationRun["migrate_recheck_child_thresholds_r_m4"]`.** This is rc7's only migration (R-M4). It re-derives the child-key suspension flags under the per-subnet rule. The testnet has no child relations, so it only writes the stamp.
- **`Proxy::AnnouncementValidFrom`**, set to the upgrade block + 1. This is a user-visible effect: any pending delayed proxy announcement made before the upgrade can no longer be executed. Its entry and deposit stay, so the delegate can still remove it and recover the deposit. A delegate who still wants the call must announce it again after the upgrade and wait out the delay. The rc6 genesis did not write this value; chains born from later code write it at genesis, so for them the upgrade changes nothing.

No upstream Bittensor migration runs. The calls were deleted (G-C1), and the try-runtime
`All` checks pass on the rc6 state.

## Not in this wasm

The following changes came after `702e2f581`. They only affect a new genesis or tooling, so they do not affect this upgrade:

- `AnnouncementValidFrom` written at genesis;
- the `benchmark` genesis preset gated to benchmark builds;
- the deletion of the Bittensor chain-spec and clone tooling.
