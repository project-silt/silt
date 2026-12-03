# Run the Silt SDK testnet

To mine with your own wallet and practise the PoW-to-staking transition on one computer, start with the [persistent personal localnet](PERSONAL-LOCALNET.md).

The SDK node exposes Substrate JSON-RPC and exchanges blocks over the Polkadot SDK peer network. Its runtime starts with zero SILT. A Silt wallet generates a prefix-42 address and signs with ML-DSA-65. Keep the key file and validator voting journal private.

The current checkout packages these operations in [siltcli](../../substrate/clients/SILTCLI.md). The frozen RC1 image uses the individual commands below.

After the first staking block, a funded holder can register a subnet, sponsor a worker's first submission and offer services priced in subnet grains. Workers and reviewers use their own accounts through the public RPC. [SDK holder walkthrough](SDK-HOLDERS.md)

## Build one release and agree on genesis

For a distributed release, verify the node, wallet, runtime and genesis against the separately pinned release signing key before use. [Signed release verification](RELEASE-MANIFEST.md)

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

Distribute the **same raw spec** and compare its checksum over an authenticated channel. It contains the actual runtime Wasm. The supplied rehearsal parameters target three-second blocks, have four seats and mature mining rewards after one block. Each elected candidate needs at least 0.15 SILT of its own. On the fresh v32 four-seat network, any three elected validators can certify a block. Each has one vote. Their minimum self-bonds cover the fixed 0.45 SILT signing floor. The historical v29 runtime also required more than two-thirds of elected backing. The earliest funded election is height 20 and the earliest terminal mining block is 32. If funding arrives late the handoff moves with the funded election. Public mining distribution, maturity, seat count and stake requirements need independent measurements before mainnet.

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

## Rehearse the mainnet handoff rules

Fresh networks use v32. The following commands reproduce the historical v29 immediate-unstake rehearsal. The live rehearsal starts four chain validators and an observer with disposable identities. It checks immediate spending by a nominator and the validator self-bond protection. Set `demo_dir` and build the native wallet tools as in the [Stocktensor rehearsal](../../docs/bittensor-pilot.md#reproduce-the-stocktensor-run).

```sh
docker build --target default-operator --build-arg SILT_BUILD_LAUNCH_QUORUM=true --build-arg SILT_BUILD_INSTANT_EXIT=true -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:instant-exit-v29 .
python3 substrate/localnet/sdk_instant_exit.py --image silt-sdk:instant-exit-v29 --wallet "$demo_dir/tools/release/silt-wallet" --output "$demo_dir/instant-exit.json"
```

Fresh personal and five-node Docker networks default to `silt-sdk:quantum-accounts-v32`. Run `./silt-testnet up` for the current five-node network. Existing installations use their recorded image and genesis. An upgrade of a running network goes through its own release authorization. [Native staking and withdrawals](../../docs/siltcli.md#nominate-and-withdraw-silt)

The founding validator count was introduced in v28 and remains part of v32. The [mainnet candidate parameters](../../substrate/sdk-node/chain-specs/mainnet-candidate.json) fix the earliest last mining block at 400,000, with four elected validators required to schedule the handoff and a minimum of three signers per certificate. Operators supply the remaining genesis inputs when building a candidate with `silt-sdk-node build-spec --mainnet-candidate --parameters <genesis-inputs.json> --runtime-wasm <runtime.wasm>`.

To reproduce the original v28 test of the four-validator launch threshold on a shorter clock, run the following from the project root with Docker running:

```sh
docker build --target operator --build-arg SILT_BUILD_LAUNCH_QUORUM=true -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:launch-quorum-v28 .
python3 substrate/localnet/sdk_launch_quorum.py --image silt-sdk:launch-quorum-v28 --output /tmp/silt-launch-quorum.json
```

The rehearsal starts four candidate nodes and one observer on isolated Docker networks. Three candidates bond first. After the original cutoff passes, the fourth bonds and the nodes agree on the election checkpoint. After NPoS begins, the test stops one signer and checks the remaining three validators’ signatures, finalized block hashes, and cumulative issuance. The result file records the heights and hashes observed during that run.

## Test a popular validator going offline

The v32 localnet candidate gives each elected chain validator one vote. Build the v32 node and the matching host wallet from the candidate checkout. Set `demo_dir` to a fresh working directory for the build and receipt. The script creates four fresh validators and three separate wallets. Each wallet nominates 0.5 SILT to the same validator. After it starts earning, the script stops that validator, observes the other three across an election, brings it back and compares the nodes’ finalized history and reward payments.

```sh
demo_dir=$(mktemp -d)
cargo build --locked --release --manifest-path substrate/clients/wallet/Cargo.toml --target-dir "$demo_dir/tools"
docker build --target default-operator -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:quantum-accounts-v32 .
python3 substrate/localnet/sdk_equal_votes.py --version 32 --image silt-sdk:quantum-accounts-v32 \
  --wallet "$demo_dir/tools/release/silt-wallet" --output "$demo_dir/v32-outage.json"
```

For the stake-weighted comparison, run the same script with `--version 29 --image silt-sdk:instant-exit-v29` and a separate output path. On a v32 node, `siltcli validators` reports each validator’s active SILT backing and its share of the checkpoint votes. An existing chain needs compatible node binaries and an authorized runtime upgrade before it can use the new voting rule.

For a fresh network with four or more seats, the minimum signer count must be smaller than the seat count. The minimum self-bond multiplied by the minimum signer count must cover the absolute signing-stake floor. The genesis builder checks both settings. On an existing network whose settings fail either check, upgrading to v30 preserves stake-weighted voting. The CLI reads the rule at the chosen block so operators can verify which rule is active.

In the upgrade rehearsal, all nodes ran the new host binary with the original v29 Wasm. One validator held 75% of the backing. Stopping it held the v29 chain at block 48. It returned before the nodes installed v30 at block 51. Block 53 was the first checkpoint using equal votes. The same validator then went offline again, and the other three finalized through 58. A fresh archive node replayed the change from genesis and agreed with the other five on block 61. [Upgrade and replay results](../../substrate/localnet/verified-sdk-v29-v30-equal-votes-upgrade.json)

To exercise the combined v31 candidate, add `--build-arg SILT_BUILD_KEY_MIGRATION=true` to the v30 Docker build and give the image the tag `silt-sdk:key-migration-v31`. Use `--version 31 --image silt-sdk:key-migration-v31` with the same rehearsal. The JSON field `allSignedPayout` contains the seven individual credits and their total for the heavily backed seat on a block where all four signed.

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

A boot node helps peers find one another. Checkpoint ballots travel only between directly connected peers. To finalize a block, the leader must collect enough votes in each voting phase from its own signer and connected elected validators. On v32 the signers must cover strictly more than two-thirds of the elected seats and meet the configured minimum signer count and fixed signing-stake floor. An observer can relay blocks but cannot forward votes.

With SDK v14, each staking block credits the signatures for the preceding checkpoint. The runtime verifies them against the elected keys and backing that applied to that checkpoint. It divides the full subsidy and fees among those signers and their backers. The allocation uses whole grains, with remainder grains assigned deterministically. The burn counter does not change for a missed vote. The validator and its nominators keep their full principal.

If the parent certificate lacks an elected signer, the new producer can request its previously issued commit before building the paying block. Nodes check the parent, round, signing key and signature before counting it. On the first vote for a new staking block, a validator declines a proposal that drops a signer from its verified parent certificate for the same round. The updated v14 host also checks the validator’s own saved commit, even when the certificate it received omitted that vote. The host verifies it against the parent hash, round, signing key and historical committee before applying this preference. A retry can honor a previously agreed block. Finalized block validity is independent of each node’s local certificate. A stopped signer can be paid for a commit it made before shutdown. An unreachable or excluded signature can miss the deadline. A missing signer increases the shares paid to the others. The chain can verify inclusion but cannot determine why a signature is missing. Use `siltcli rewards` to see the finalized result. SDK v13 instead burned unpaid entitlements. SDK v12 used the included signing stake to divide the entire reward before peer recovery was introduced.

To reproduce the signing-reward test on a local Docker host, select a fresh output filename. The script creates four validators, an observer and two nominator wallets, shuts down one validator, then restarts it from the same database. The JSON records the block hashes, balances and signer identities used to check each payout.

```sh
docker build -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:active-signing-v14 .
python3 substrate/localnet/sdk_signer_rewards.py --image silt-sdk:active-signing-v14 --output signer-outage-local.json
```

To exercise a late reply, build a separate image with `--build-arg SILT_BUILD_DELAYED_COMMIT=true` and a fresh tag. Run the same command with that image, `--delayed-commit` and a fresh output filename. One test validator delays its outgoing reply for 1.2 seconds after signing. The receipt records the original certificate, the producer that retrieved the signature and the finalized payout. [Recorded delayed reply](../../substrate/localnet/verified-sdk-delayed-commit-v13.json.gz)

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

Before rehearsing a populated SDK state on v20, run this read-only check from the Silt checkout. Set `SILT_RPC` and `SILT_GENESIS` to the endpoint and expected genesis of the source chain. Supply the host build of `silt-custody` or put the decoder on your path. The default selects the finalized tip. The optional `--height` selects an earlier finalized state on a node that retains it.

```sh
python3 substrate/localnet/sdk_staking_capacity.py --rpc "$SILT_RPC" --genesis "$SILT_GENESIS"
```

The check counts every funded bond and nomination because the election reads both, including candidates who ultimately lose. It also measures unique recipients of the current and outgoing elections. The latter can keep earning through a rotation, even after some participants have unbonded. The JSON includes the block hash and each population. Exit status zero means they fit the v20 testnet envelope of 1,024 positions and there is room for the minimum founding signers. It is one input to an upgrade rehearsal. If any population exceeds the bound, rehearse that exact state and its exit path separately. Existing principal, top-ups and exits keep their ordinary semantics. [Population check](../../substrate/localnet/sdk_staking_capacity.py)

For a planned restart or relocation, stop the previous signer first and retain the complete node database, key and voting journal together. Start in observer mode if the latest signing history is unavailable. Recover the journal or use the chain's validator-key rotation procedure before resuming signing. Running two instances with copies of a single validator key can violate the committee's honest-stake assumption.

The current SDK build compacts the validator’s local vote records automatically. After 32 recent finalized heights are retained, a batch of at least 32 older heights can be retired at once. Before removing them, the signer saves the highest retired height and its canonical hash in the journal directory and its database. On restart the signer checks those records and the outstanding ballot. Upgrading an active signer preserves unresolved votes and marks its database so that the older executable refuses to sign. Keep the latest journal, database and key together when restoring. Restoring a matching but stale backup of *both* stores cannot detect signatures the key issued after that backup. The archive database, public proofs and block history have their own storage costs. Frozen RC1 retains its original per-height journals. [Retention implementation](../../substrate/sdk-node/src/journal_retention.rs) · [Storage audit](../../AUDIT.md#operational-findings-and-open-work)

The agreed raw genesis fixes the runtime Wasm. A node software update that preserves the protocol can reopen that chain's data. This testnet has no on-chain authority to replace the runtime. Changing its rules requires an agreed new testnet genesis or a future upgrade mechanism. The older v7-to-v8 migration drill exercised the historical host. Archive the exact spec, binaries and public election manifest alongside backups.

Silt uses ML-DSA-65 by default for transactions and for validator checkpoint signatures. An imported Bittensor spending key uses classical sr25519. Ordinary prefix-42 addresses still require a Silt-compatible signer. The SDK also generates an Ed25519 peer identity for network connections. This transport identity grants no right to spend SILT or certify blocks. Keep validator RPC private. A separate HTTPS observer can serve wallets. [Verify wallet RPC and private peer connections](TRANSPORT-SECURITY.md)
