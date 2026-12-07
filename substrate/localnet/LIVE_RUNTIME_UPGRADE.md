# Upgrading a running Silt network

Silt can activate a release that operators approved when they chose the chain's genesis. Everyone starts with the predecessor runtime and a commitment to the exact successor. Once the height and NPoS requirements are met, anyone can submit the approved Wasm bytes. The network continues from its current database and genesis. A full node joining later can recover both versions by syncing from block zero.

## What this release authorizes

The optional `scheduled_upgrade` genesis field contains the Blake2b-256 hash of the successor Wasm, its runtime spec version, and its earliest activation height. The v23 predecessor checks the hash, the network and transaction formats, and the versions of inherited runtime APIs. The successor may add new APIs. A finalized NPoS block can include the upgrade with its required consensus data. All ordinary user transactions wait for another block. The upgrade consumes the authorization once. Signed transactions still have to satisfy their nonce, fee, price and expiry rules whenever they are included. [Runtime implementation and tests](../runtime/src/sdk/upgrade.rs)

This mechanism supports a planned release whose bytes are known before genesis. An existing v22 chain lacks this entry point. The two versions tested here share the same economic storage layout. The v24 to v25 rehearsal changes how subnet stake is stored and exercises a holder’s withdrawal while conversion is in progress. Each future migration needs its own budget and recovery rehearsal. [Stake storage migration](STAKE_LAYOUT_UPGRADE.md) · [Steward-authorized upgrades](../../docs/launch.md#publishing-and-approving-upgrades)

## Funded market result

V23 finalized block 459 with 2,048 orders still open. Block 460 contained the approved upgrade once. Block 461 executed the successor and produced its first execution receipt. The validator, pruning observer and a fresh archive observer agreed on the three block hashes and state roots. The validator and the fresh archive independently produced byte-identical custody reports for 65 spendable SILT accounts, 36 unchanged storage commitments, and both native and alpha stake. The two blocks each issued 0.25 SILT, split into 0.234375 for the signer and 0.015625 for its nominator. [Custody comparison](verified-sdk-v23-v24-live-custody.json)

A bid cancellation signed at block 457 finalized at 462. The packaged client tracked it across the 2,835,326-byte upgrade transaction. A buyer filled an old ask at 463 and a delegator withdrew their full 400,000 SOAK grains at 464. All three nodes agreed on the remaining 1,023 bids and 1,023 asks at 470. The validator reopened the same database and finalized 472. [Finalized release and holder receipts](verified-sdk-v23-v24-live-upgrade.json) · [Market workload and disk measurements](MARKET_DISK.md)

A second network ran the same release with four elected validators. Three finalized the upgrade at height 55 while the fourth was offline. All four kept their 0.15 SILT bonds. The returning validator earned 0.0625 SILT at height 62. A transfer queued under v23 waited for its preceding nonce and settled at v24 block 63 after a single submission. The independent observer and all four validators agreed on the history. To repeat this test, pass `--live-reconnect-mining --quorum-upgrade-only` to `sdk_docker.py` with the same dual-runtime image and a fresh output file. [Quorum, signing rewards and pending transfer receipt](verified-sdk-v23-v24-quorum-upgrade.json)

## Reproduce the local procedure

Build both releases from the checkout. The Docker operator image includes the node, the holder tools and both Wasm files. Inspect the image ID and both hashes before creating the test chain. The host also needs Python 3 and the matching host `silt-wallet` and `silt-custody` binaries.

```sh
docker build --provenance=false --build-arg SILT_BUILD_PRE_UPGRADE=true \
  -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:live-upgrade .
docker run --rm --network none silt-sdk:live-upgrade sha256sum \
  /usr/local/share/silt/pre-upgrade.wasm /usr/local/share/silt/runtime.wasm
market_run=$(mktemp -d)
cargo build --locked --release --bins --manifest-path substrate/clients/wallet/Cargo.toml \
  --target-dir "$market_run/tools"
python3 substrate/localnet/sdk_market_soak_node.py --image silt-sdk:live-upgrade \
  --with-scheduled-upgrade --home "$market_run/chain" --wallet "$market_run/tools/release/silt-wallet"
```

The launcher starts a new one-validator Docker network with loopback RPC, elects a funded signer through PoW and leaves it producing finalized NPoS blocks. The local `connection.json` identifies the genesis, RPC endpoint, immutable image, election anchor and test containers. The chain directory also contains the test signing keys. Keep that directory private. [Disposable launcher](sdk_market_soak_node.py)

Use the genesis and RPC endpoint of this fresh network for all subsequent commands. Start a separate observer with a 256-block retention window. Run the market until the workload has recorded both quiet periods, confirmed every trade and saved a signed cancellation for the successor. Leave both nodes running.

```sh
connection="$market_run/chain/connection.json"
SILT_GENESIS=$(jq -er .genesis "$connection")
SILT_RPC=$(jq -er .endpoint "$connection")
SILT_IMAGE=$(jq -er .image "$connection")
python3 substrate/localnet/sdk_live_upgrade.py observer \
  --rpc "$SILT_RPC" --genesis "$SILT_GENESIS" --image "$SILT_IMAGE" \
  --author "$(jq -er .container "$connection")" --network "$(jq -er .network "$connection")" \
  --anchor "$(jq -er .anchor "$connection")" --spec "$market_run/chain/chain.json" \
  --data "$market_run/pruned" --pruning 256 --output "$market_run/observer.json"
python3 substrate/localnet/sdk_market_soak.py run --home "$market_run/chain" \
  --wallet "$market_run/tools/release/silt-wallet" --accounts 64 --per-side 16 \
  --equilibrium-blocks 32 --observer-db "$market_run/pruned" \
  --observer-rpc "$(jq -er .rpc "$market_run/observer.json")" --output "$market_run/disk.json"
```

Pause user transactions while comparing the adjacent states. The validator keeps finalizing and paying signing rewards throughout.

```sh
python3 substrate/localnet/sdk_live_upgrade.py enact --genesis "$SILT_GENESIS" \
  --rpc "$SILT_RPC" --image "$SILT_IMAGE" --output "$market_run/activation.json"
```

The command checks the live predecessor and genesis commitment, submits the successor through the ordinary transaction pool and waits for finality. Its receipt includes the SCALE extrinsic hash and three consecutive finalized block hashes. At the activation block, the new code and the consumed authorization are visible. At the first child block, the v24-only audit API confirms a block has actually executed under the successor.

The custody verifier compares the last old state, the activation block and its first child. It reads raw market, balance, stake and escrow records. It computes the staking subsidy for each beneficiary from the signing evidence so that a normal increase in spendable SILT can be verified exactly. Use the SHA-256 values from the release image that you verified before genesis.

```sh
SILT_ACTIVATION_HEIGHT=$(jq -er .activationHeight "$market_run/activation.json")
SILT_OLD_SHA256=$(docker run --rm --network none "$SILT_IMAGE" sha256sum /usr/local/share/silt/pre-upgrade.wasm | cut -d ' ' -f 1)
SILT_NEW_SHA256=$(docker run --rm --network none "$SILT_IMAGE" sha256sum /usr/local/share/silt/runtime.wasm | cut -d ' ' -f 1)
python3 substrate/localnet/sdk_upgrade_custody.py --rpc "$SILT_RPC" --genesis "$SILT_GENESIS" \
  --wallet "$market_run/tools/release/silt-wallet" --decoder "$market_run/tools/release/silt-custody" \
  --height "$SILT_ACTIVATION_HEIGHT" --old-wasm-sha256 "$SILT_OLD_SHA256" \
  --new-wasm-sha256 "$SILT_NEW_SHA256" --output "$market_run/custody.json"
python3 substrate/localnet/sdk_market_soak.py post --home "$market_run/chain" \
  --wallet "$market_run/tools/release/silt-wallet" --output "$market_run/after.json"
```

Check the observer against the validator's three finalized checkpoints. To verify a fresh sync, repeat the `observer` command with an empty directory, `--pruning archive` and a new connection file. Run the same custody verifier against that observer's RPC. The two custody reports should be identical.

```sh
python3 substrate/localnet/sdk_live_upgrade.py check-peer --genesis "$SILT_GENESIS" \
  --rpc "$(jq -er .rpc "$market_run/observer.json")" --activation "$market_run/activation.json" \
  --output "$market_run/observer-check.json"
```

When the checks finish, stop each observer using its own connection file and data directory. Stop the validator last. These commands flush the databases and retain them on disk for inspection. [Live upgrade driver](sdk_live_upgrade.py) · [Independent custody verifier](sdk_upgrade_custody.py)

```sh
python3 substrate/localnet/sdk_live_upgrade.py stop-observer \
  --connection "$market_run/observer.json" --data "$market_run/pruned"
python3 substrate/localnet/sdk_market_soak_node.py --stop --home "$market_run/chain"
```
