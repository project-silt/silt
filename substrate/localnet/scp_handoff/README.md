# Private v42 PoW-to-SCP rehearsal

Block 400,000 is the final PoW block. The founding quorum would finalize the first SCP block at 400,001. The private runtime and fixture node require explicit build features. Production activation requires the canonical chain history and authorization from the founding operators.

Build the private node and Wasm with `build_pow_bridge.py`. Supply the pinned genesis, PoW parent height and hash, predecessor Wasm and private quorum roster. Use a new output directory. Run `native_handoff.py --help` for the matching signer, independent client, attendance and rotation options. Use disposable keys.

For a rotation run, use `record_rotations.py RUN NATIVE_WALLET OUTPUT` and pass the resulting path prefix ending in `verified-v42-rotation-` to `replay_browser_finality.mjs`. The browser verifier checks the departing quorum certificate at each change and retains its finalized height across restart. Raw run directories contain private keys and belong outside version control.

Pass `--proof-wallet PATH` to the 65-account paged run to verify a payout from each page independently. The native verifier authenticates the block body and parent trie, including the outstanding round when payment follows a restart. For a deferred page, include `--round HEIGHT` when requesting participation proof keys.
