# Testnet rc7 → rc8 upgrade (release note)

rc8 is a node-only fix for nodes that sync the testnet from genesis. The runtime does not change:
the wasm is byte-identical to rc7's, so there is no `set_code`.

- Source: rc7 (`702e2f581`) plus `63c7b3791` and the rc8b commit, cherry-picked. Nothing else.
- Built for Linux x86-64 into the Docker volume `silt-a13-bin-rc8-amd64` (hashes in its `SHA256SUMS`).

## What was wrong

W6 found that a fresh rc7 node syncing the testnet from genesis crashed:
- While it caught up, its observer voter restarted every second on commits for blocks it had
  not imported yet ("voter stopped: chain: unknown block").
- Then the finality task stopped on a missing state ("no finality state at #8; finality
  stops") and took the node down.
- Under both: the testnet kept justifications only at #8, #2758 and #4741. The "last justified
  epoch" lived in memory, restarts reset it, and testnet epochs are 4,800 slots. A syncing
  node therefore went thousands of blocks without finalizing anything.

## What rc8 changes

- While a node is catching up, no voter runs; it finalizes through the justifications it imports.
- A missing finality state is retried; it never ends the finality task.
- A justification is kept at every committee change, at every new epoch and at least every
  256 blocks (`JUSTIFICATION_PERIOD`). This is decided from the chain, so restarts change nothing.
- A long finality jump is finalized in steps of 256 blocks (`FINALITY_STEP`). One step for the
  whole jump ran a 3 GB node out of memory at the testnet tip.

## Syncing the current testnet: about 3 GB, or archive pruning

Why: a node keeps every unfinalized block's state changes in memory until a justification
finalizes them, about 1 MB a block on the testnet. The blocks already on the testnet keep their
old, sparse justifications (#8, #2758, #4741), so up to about 2,750 blocks wait unfinalized
during a sync. That needs about 3 GB of memory. rc8 can't change old blocks; new blocks get a
justification at least every 256 blocks (about 250 MB).

So a node syncing the current testnet from genesis needs either:
- **3 GB or more of memory** with the default pruning; or
- **`--state-pruning archive`**, which writes every state straight to disk and does not hold
  unfinalized states in memory.

## Rollout

A rolling restart onto the rc8 node, any order; rc7 and rc8 nodes interoperate (no wire or
runtime change). Then check that blocks and finality keep advancing.
