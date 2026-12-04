# Run the Silt testnet in Docker

One person can reproduce these tests on Docker Desktop or a Linux Docker engine. The four validator containers use different keys, store their voting journals on separate volumes and communicate over internal bridge networks. The wallet clients sign inside their own containers. The commands create disposable test resources and leave the release image available for later runs.

## Build a fresh shared-schedule operator

From the repository root, build the SDK node with the aligned-slot runtime. All participating nodes use the same raw genesis and compatible node binaries. The schedule is selected by the Wasm at genesis.

```sh
docker build --target default-operator --build-arg SILT_BUILD_ALIGNED_SLOTS=true \
  -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:aligned-slots-v33-r1 .
```

For a repeat run on a prepared offline development host, use the same build stage with its previously verified toolchain image, matching operator userspace, and populated Cargo cache. The image tags below identify the local rehearsal inputs. Check the image and binary hashes against the rehearsal record. Keep an existing network’s pinned images available. Offline compilation requires the dependency cache for the native and Wasm targets.

```sh
docker build --network=none --target cached-operator \
  --build-arg SILT_TOOLCHAIN_BASE=silt-sdk-toolchain:snapshot-20261123 \
  --build-arg SILT_CACHED_OPERATOR_BASE=silt-sdk:quantum-accounts-v32 \
  --build-arg CARGO_NET_OFFLINE=true --build-arg SILT_BUILD_ALIGNED_SLOTS=true \
  -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:aligned-slots-v33-r1 .
```

## Build the released node


From the project root, with Docker running and Python 3 available on the host, build the image from the v8 source archive. The Dockerfile checks the archive SHA-256 and each packaged file before compiling. The initial build requires registry access. Run the timed mining test on a native CPU architecture.

```sh
BUILDX_GIT_INFO=0 BUILDX_GIT_LABELS=0 docker build -f packages/silt-testnet/docker/Dockerfile -t silt-operator:v8-local dist
docker run --rm --network none silt-operator:v8-local silt-node wallet genesis --genesis /opt/silt/testnet-spec.json
```

The v8 rehearsal genesis is `abb17a260c444270593766cce063abd84e5dcf7f7f61311f5a5b97101ac681fd`. The timed v9 pilot generates its own spec, genesis and initial difficulty. Each consumes integer grains, with one billion grains to one SILT.

## Exercise the handoff and pay for a service

Choose an unused output directory for each run.

```sh
mkdir solo-results
python3 substrate/localnet/docker_handoff.py --image silt-operator:v8-local \
  --workload substrate/localnet/docker_workload.py --report solo-results/handoff.json
```

The harness mines and funds the four validators, checks their common election and certifies block 22. After block 23 it disconnects all links between the two pairs. Both pairs mine blocks 24–32 and record their block hashes. It restores connectivity with one validator still stopped, checks every canonical block through 49 across the validators and a cold observer, then verifies a signing-key change at a session boundary. The report contains both branch hashes, the winning chain, the finalized height on each side, and the first staking payout.

After recovery, the owner registers SCI and two reviewers grade an assignment. The worker earns SCI while the book is empty, pays a transfer fee from SCI when a funded bid arrives, and buys an authenticated delivery from a service in a different container. The harness checks an altered delivery, a refund with the provider endpoint offline, and settlement across all five nodes. Its output includes the signed transaction IDs and the finalized block hash for each paid action.

## Measure the three-second mining target

```sh
python3 substrate/localnet/docker_mining.py --image silt-operator:v8-local \
  --report solo-results/mining.json
```

The miner benchmarks the packaged nonce loop to select a starting difficulty for this CPU. The run has four 48-block stages and waits for six additional blocks after height 192. A second miner joins at 48, leaves at 96 and rejoins at 144. Three observers sample actual local arrivals. The summary records the distribution per stage, difficulty adjustments and displaced block tips. The public receipts contain the observed heights and hashes. Mining times vary, so allow more time than the nominal ten minutes.

The source archive also includes the operator guide for running on distinct computers. Use the same pilot spec across machines and run each participant locally. Keep each node's private keys and voting journal on its own machine. Results from different CPU types and regions can inform public mining and network settings. An outside security reviewer can use the same release, public receipts and failure scenarios. [Original operator and mining kit](../../../dist/silt-operator-testnet-v8.tar.gz)

## Follow the measured mining chain into staking

The recorded pilot includes a compressed copy of the public genesis specification and mining block envelopes through height 198. To repeat the handoff from that history, run this command from the same project root. Each new validator reconstructs the ledger from the mining blocks and checks the historical hashes before mining its own SILT and bonding.

```sh
python3 substrate/localnet/docker_timed_handoff.py run --image silt-operator:v8-local \
  --prefix substrate/localnet/verified-docker-timed-prefix.json.gz \
  --mining-report substrate/localnet/verified-docker-mining.json \
  --report solo-results/timed-handoff.json
```

This rehearsal uses a 3,000 ms local staking proposal interval. Mining after the saved prefix is driven one block at a time to exercise bonding and the election deterministically. Use the four measured mining stages above for mining-rate estimates. The continuation records the actual last mining height, first staking subsidy, next session and observed staking intervals.

## Compare CPU mining algorithms

Run the CPU benchmark after the network tests finish. Supply the model and memory of the actual machine running Docker. The helper verifies the upstream RandomX v1.2.3 source digest, runs the upstream self-test, then measures both miners with matching core limits. The first invocation needs access to the upstream build dependencies. To reuse an existing source archive, also pass `--archive PATH`.

```sh
python3 substrate/localnet/docker_cpu.py --image silt-operator:v8-local \
  --cpu 'your native CPU model and installed RAM' --report solo-results/cpu.json
```

The hash rates describe different units of work. Use scaling from one to four threads, verification cost and memory to compare the algorithms on your hardware. The released Silt node mines SHA-384 and the RandomX executable runs as a separate benchmark.

## Recorded runs

| Exercise | Evidence |
| --- | --- |
| Native release build and wallet setup | [Image, binary and genesis checks](../../../substrate/localnet/verified-docker-image.json) |
| Network split, validator rotation, research and service settlement | [Canonical hashes, payout and transaction receipts](../../../substrate/localnet/verified-docker-handoff.json) |
| Timed PoW with miners joining and leaving | [Mining summary](../../../substrate/localnet/verified-docker-mining.json) and [original observations](../../../substrate/localnet/verified-docker-mining.tar.gz) |
| Timed PoW history carried into staking | [Public prefix](../../../substrate/localnet/verified-docker-timed-prefix.json.gz) and [handoff receipt](../../../substrate/localnet/verified-docker-timed-handoff.json) |
| SHA-384 and RandomX on the same processor | [CPU and memory measurements](../../../substrate/localnet/verified-docker-cpu.json) |
