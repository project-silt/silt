# Silt fork of Subtensor: phase 1 (strip)

Base: opentensor/subtensor `3efc1d78c` (release-499, 2026-12-04), Apache-2.0. Local only; never pushed.

## Removed
- **Root network**: root_register (62), claim_root (121), claim_root_with_hotkey (148), sudo_set_root_claim_threshold (124), unstake_all_alpha (84), set_auto_parent_delegation_enabled (135); root claims, root dividends, TAO weight. The validator slot now goes entirely to subnet validators, and stake weight is alpha only. Kept: root_dissolve_network (120), which is a sudo call and has nothing to do with the root subnet.
- **Baskets/beta**: stake_into_basket (147), swap_basket (150), swap_basket_many (151), all Basket*/Beta* storage, BetaBasketRuntimeApi.
- **Leasing + crowdloan**: register_leased_network (110), terminate_lease (111), pallets/crowdloan (was pallet 27).
- **EVM/Frontier**: Ethereum (21), EVM (22), EVMChainId (23), BaseFee (25), the precompiles crate, vendor/frontier, vendor/evm-gasometer, node Frontier RPC/DB, associate_evm_key (93), the EVM admin calls (58, 62).
- **Limit orders**: pallets/limit-orders (was pallet 32), OrderSwapInterface.
- **Swap user liquidity**: add/remove/modify_position, toggle_user_liquidity, disable_lp (swap calls 1-5).
- Basket admin setters in admin-utils: 105-110, 113, 128-130.

Removed call indices are marked `// Silt: call_index N (...) removed` and must never be reused.
Event and error indices in pallet-subtensor were renumbered.

## Kept for now (phase 2+)
- The balancer swap engine (SubnetTAO/AlphaIn pools) still prices staking; the native order book replaces it in phase 2.
- `// Silt: phase-2` markers: zeroed root fields kept for RPC compatibility, the alpha injection cap, and root guards (netuid 0 kept as a sentinel).
- Not updated: sdk/bittensor-core EVM intents, eco-tests (broken, outside the workspace), CI scripts that name vendor/frontier, the finney/testnet/devnet chain specs, and the generated weights.rs comments.

## Build (no host Rust; Docker)
    docker build -t silt-subtensor-toolchain:1.89 -f silt/toolchain.Dockerfile silt
    silt/dc.sh "cargo build --release -p node-subtensor"
    SKIP_WASM_BUILD=1 silt/dc.sh "cargo test -p node-subtensor-runtime"
`WASM_BUILD_WORKSPACE_HINT=/src` is required because the target dir is a Docker volume outside the repo.
Without it the wasm build resolves fresh crate versions and fails on rustc 1.89.
