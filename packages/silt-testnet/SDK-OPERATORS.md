# Run the Silt SDK testnet

The SDK node exposes Substrate JSON-RPC and exchanges blocks over the Polkadot SDK peer network. Its runtime starts with zero SILT. A Silt wallet generates a prefix-42 address and signs with ML-DSA-65. Keep the key file and validator voting journal private.

The current checkout packages these operations in [siltcli](../../substrate/clients/SILTCLI.md). The frozen RC1 image uses the individual commands below.

After the first staking block, a funded holder can register a subnet, sponsor a worker's first submission and offer services priced in subnet grains. Workers and reviewers use their own accounts through the public RPC. [SDK holder walkthrough](SDK-HOLDERS.md)

## Build one release and agree on genesis

Use Docker Buildx 0.10 or newer. The build records `SILT_REVISION` in the image and keeps the checkout’s Git location out of automatic attestations and image labels. [Docker build variables](https://docs.docker.com/build/building/variables/#buildx_git_info)

Run from the release source root with Docker running.

```sh
SILT_REVISION=$(cat SOURCE_COMMIT 2>/dev/null || git rev-parse HEAD)
BUILDX_GIT_INFO=0 BUILDX_GIT_LABELS=0 docker build --build-arg SILT_SOURCE_COMMIT="$SILT_REVISION" -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:rc .
docker run --rm --network none --mount "type=bind,src=$PWD/packages/silt-testnet,dst=/params,readonly" \
  silt-sdk:rc silt-sdk-node build-spec --parameters /params/sdk-testnet-spec.json \
  --runtime-wasm /usr/local/share/silt/runtime.wasm > silt-raw.json
shasum -a 256 silt-raw.json
```

Distribute the **same raw spec** and compare its checksum over an authenticated channel. It contains the actual runtime Wasm. The supplied rehearsal parameters target three-second blocks, have four seats and mature mining rewards after one block. Each elected candidate needs at least 0.15 SILT of its own. A certificate needs three signers, at least 0.45 SILT and strictly more than two-thirds of elected backing. The earliest funded election is height 20 and the earliest terminal mining block is 32. If funding arrives late the handoff moves with the funded election. Public mining distribution, maturity, seat count and stake requirements need independent measurements before mainnet.

If you change the mining window or state-pruning depth, keep the successor election's state available through the first staking block. The node reads that state to verify which validators can sign the handoff. The Docker rehearsal uses archive state and an eight-block gap between the election snapshot and the last mined block.

The [bounded-history rehearsal](../../substrate/localnet/verified-siltcli-bounded.json) also passed the short handoff with one validator retaining 32 blocks and 32 historical states alongside archival peers. At height 71 it still signed and served the latest proof. The archive peer supplied the body, proof and state for block 33. [CLI and reproduction instructions](../../substrate/clients/SILTCLI.md)

An operator with the release's Linux ARM64 Docker image archive can load it offline. Compare the supplied SHA-256 first, then check the image ID against the release report. With the source archive, verify its checksum, extract it, enter `silt-sdk-testnet/` and run `shasum -a 256 -c FILES.sha256`. The `SOURCE_COMMIT` file identifies the Git revision.

```sh
docker image load --input silt-sdk-testnet-linux-arm64.docker.tar
docker image inspect silt-sdk:rc --format '{{.Id}}'
```

To rehearse the entire launch on one Docker host, start in the verified source root and give the report and log directory fresh paths:

```sh
python3 substrate/localnet/sdk_docker.py --image silt-sdk:rc --output silt-acceptance.json --logs silt-logs
```

The rehearsal creates local operator keys, Docker networks and volumes, then removes its containers and volumes on exit. A successful report includes the shared election, both terminal branches, finalized custody and the participant transactions. A failed run writes a partial report with `complete: false`. The nodes in separate containers all share one physical host.

The default rehearsal stops the two mining loops after each side records its own block 32. The validators keep their keys and voting journals. This lets the test check which of exactly two terminal blocks the reconnected network selects. To exercise normal mining during reconnection, repeat with fresh output paths:

```sh
python3 substrate/localnet/sdk_docker.py --image silt-sdk:rc --live-reconnect-mining \
  --output silt-live-mining.json --logs silt-live-mining-logs
```

A miner that adopts a shorter branch can resume mining on it and find a third block 32. In either rehearsal the five nodes must agree on finalized ancestry, block 33 must extend the certified mining block, and its staking reward must enter supply exactly once. Operators running the chain can leave mining enabled through the handoff.

Maintainers can assemble an offline distribution from a clean checkout of the tested commit. Keep the acceptance report and output directory outside that checkout. The packager matches the commit label, image ID, executable hashes and raw spec against the completed run. It exports and reloads that local image, then generates the source archive twice and verifies its contents.

```sh
python3 packages/silt-testnet/package_sdk_release.py --image silt-sdk:rc \
  --acceptance /path/to/silt-acceptance.json --live-acceptance /path/to/silt-live-mining.json \
  --output /path/to/new-release-directory
```

Recipients can run `shasum -a 256 -c SHA256SUMS` inside the distribution directory. Authenticate the digest of `SHA256SUMS` with the distributor before use.

For a compiler-cache-independent check, build the exported sources with the same Dockerfile and a fresh `SILT_CACHE_INSTANCE` value. Cargo can use the registry populated by the first build in offline mode. The recipe fixes the OpenSSL build timestamp. Add `--rebuild-image silt-sdk:rebuild` to the packaging command to require matching SHA-256 values for the node, wallet, custody decoder, runtime Wasm and raw genesis.

```sh
BUILDX_GIT_INFO=0 BUILDX_GIT_LABELS=0 docker build --build-arg SILT_SOURCE_COMMIT="$SILT_REVISION" \
  --build-arg SILT_CACHE_INSTANCE="rebuild-$(date +%s)" --build-arg CARGO_NET_OFFLINE=true \
  -t silt-sdk:rebuild -f packages/silt-testnet/docker/SDK.Dockerfile .
```

## Start an operator

The examples below use the executables from the image. Mount a private data directory writable only by the operator at `/data` and the agreed spec read-only at `/chain/silt-raw.json`. Keep the whole data directory on durable storage. Set up the peer connection with the other operators' reachable multiaddresses. The default RPC port is 9944 and the peer port is 30333. Use the local RPC endpoint for wallet commands.

```sh
silt-wallet keygen /data/operator.key
silt-wallet address /data/operator.key
```

Use the printed **address** for `SILT_ADDRESS` and the boot node's multiaddress for `BOOTNODE`. A founding peer can omit `--bootnodes` while starting. Start an observer by omitting the mining address and signing key.

```sh
silt-sdk-node --chain /chain/silt-raw.json --base-path /data/node --database paritydb --sync full \
  --mine-to "$SILT_ADDRESS" --validator-key /data/operator.key --bootnodes "$BOOTNODE"
```

A boot node helps peers find one another. Checkpoint ballots travel only between directly connected peers. To finalize a block, the leader must collect enough votes in each voting phase from its own signer and connected elected validators. The votes must meet the minimum signer count, the minimum signing stake, and strictly more than two-thirds of the elected backing. An observer can relay blocks but cannot forward votes.

For the four-validator rehearsal, exchange each validator's peer ID and reachable multiaddress. Add the other three with repeated `--reserved-nodes` flags, as in the Docker rehearsal. If blocks sync but finality stalls, compare the local `system_peers` results against those IDs and the elected backing, restore any missing quorum connections, and check that `chain_getFinalizedHead` advances. Recheck connectivity when the validator set changes.

Get the public genesis hash from the local node. Compare it with the other operators, then set `SILT_GENESIS` to that exact `0x`-prefixed hash. These read-only JSON-RPC examples use Python, which is included in the release image.

```sh
cd /opt/silt/substrate/clients
python3 -c 'from sdk_wallet import rpc; print(rpc("http://127.0.0.1:9944","chain_getBlockHash",[0]))'
```

After the miner has earned and matured enough SILT for the bond and fee, submit its signed bond:

```sh
echo '{"Bond":{"amount":150000000}}' > /data/bond.json
python3 sdk_wallet.py --genesis "$SILT_GENESIS" send /data/operator.key /data/bond.json --mined
```

Before the first checkpoint a mined receipt is provisional. Compare each operator's independently computed manifest once sufficient stake is bonded:

```sh
python3 -c 'from sdk_wallet import rpc; print(rpc("http://127.0.0.1:9944","silt_electionManifest",[]))'
```

Compare the genesis hash, eligible election height, full block hash and elected backing. If they differ, leave finality pending while operators sync and examine the discrepancy. After agreement, restart each node with its same data directory and add `--election-anchor HEIGHT:0xHASH`. A new observer needs this same verified election. Each node independently executes the blocks that elected the committee. The manifest selects the common mining history and is an explicit testnet trust assumption.

## Verify payouts and recover

After the switch, `sdk_wallet.py preview` and `send` use finalized state by default. A zero-SILT fee payment requires an executable funded bid and signed price, spending and change limits. Check the canonical receipts and inspect all balances and escrows at one retained finalized height:

```sh
python3 sdk_custody.py --rpc http://127.0.0.1:9944 --height 33
```

Use the actual first staking height if the election was delayed. Compare the output's genesis, block and state root across operators. The report reconstructs custody from individual positions, funded orders, grants, services and tasks and checks it against phase issuance and burns. This full scan is intended for a local synced node.

For a planned restart or relocation, stop the previous signer first and retain the complete node database, key and voting journal together. Start in observer mode if the latest signing history is unavailable. Recover the journal or use the chain's validator-key rotation procedure before resuming signing. Running two instances with copies of a single validator key can violate the committee's honest-stake assumption.

The current SDK build compacts the validator’s local vote records automatically. After 32 recent finalized heights are retained, a batch of at least 32 older heights can be retired at once. Before removing them, the signer saves the highest retired height and its canonical hash in the journal directory and its database. On restart the signer checks those records and the outstanding ballot. Upgrading an active signer preserves unresolved votes and marks its database so that the older executable refuses to sign. Keep the latest journal, database and key together when restoring. Restoring a matching but stale backup of *both* stores cannot detect signatures the key issued after that backup. The archive database, public proofs and block history have their own storage costs. Frozen RC1 retains its original per-height journals. [Retention implementation](../../substrate/sdk-node/src/journal_retention.rs) · [Storage audit](../../AUDIT.md#operational-findings-and-open-work)

The agreed raw genesis fixes the runtime Wasm. A node software update that preserves the protocol can reopen that chain's data. This testnet has no on-chain authority to replace the runtime. Changing its rules requires an agreed new testnet genesis or a future upgrade mechanism. The older v7-to-v8 migration drill exercised the historical host. Archive the exact spec, binaries and public election manifest alongside backups.

Silt uses ML-DSA-65 for transactions and checkpoint signatures. Ordinary prefix-42 addresses still require a Silt-compatible signer. The SDK also generates an Ed25519 peer identity for network connections. This transport identity grants no right to spend SILT or certify blocks. Keep the RPC server local to the operator or expose an explicitly secured endpoint.
