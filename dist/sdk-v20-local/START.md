# Silt v20 local operator candidate

This is a resettable network with practice funds. The local candidate uses the production v20 runtime and the four-seat rehearsal profile. One physical Docker host can exercise software recovery while a public testnet needs evidence from separately hosted peers.

## Verify and use an offline copy

From a copy of the operator kit, run `shasum -a 256 -c SHA256SUMS` before loading the image. Extract the source archive and verify its inner inventory as well.

```sh
tar -xzf silt-sdk-source.tar.gz
(cd silt-sdk && shasum -a 256 -c FILES.sha256)
docker image load --input silt-v20-linux-arm64.docker.tar
```

Read the expected image ID and the four binary digests in `candidate.json`. Use the full image ID in the documented launch commands. The short rehearsal parameters and raw genesis are supplied for repeatable, disposable tests. To join an existing network, use *that network's* authenticated raw genesis, bootnodes and first-election anchor. A locally generated test chain has its own chain history.

To rehearse the two partition cases on a Docker host, enter the extracted `silt-sdk` directory and set `SILT_IMAGE` to the verified image ID. Give each attempt a new output path.

```sh
python3 substrate/localnet/sdk_docker.py --image "$SILT_IMAGE" --output controlled.json
python3 substrate/localnet/sdk_docker.py --image "$SILT_IMAGE" --live-reconnect-mining --output live.json
```

The acceptance suite uses four separately keyed operators and a fifth observer. Compare their finalized hashes, the selected mining parent, the staking payment at block 33 and the cold observer's custody result. A failed rehearsal leaves partial evidence. [Operator commands and election verification](silt-sdk/packages/silt-testnet/SDK-OPERATORS.md)

## Rebuild from the frozen inputs

The candidate source contains the SDK Docker recipe, pinned Rust crates, native clients, the input parameters and rehearsal scripts. The SHA-256 of the archive identifies this source snapshot. The private checkout may contain edits outside that build scope. To reproduce the archive in the extracted source directory, run `python3 packages/silt-testnet/snapshot_sdk_source.py ../repacked.tar.gz`. Compare the resulting bytes to the supplied archive.

A build host with the pinned toolchain layers and Cargo registry cached can rebuild with Cargo in offline mode. Docker may resolve base metadata or download the pinned toolchain packages on a fresh builder. Run from the extracted source root with `SILT_SOURCE_ID` set to the source archive SHA-256. Operators can load and run the supplied image fully offline.

```sh
BUILDX_GIT_INFO=0 BUILDX_GIT_LABELS=0 docker build \
  -f packages/silt-testnet/docker/SDK.Dockerfile \
  --build-arg SILT_SOURCE_COMMIT="$SILT_SOURCE_ID" \
  --build-arg CARGO_NET_OFFLINE=true --build-arg SILT_CACHE_INSTANCE=review-v20 \
  -t silt-sdk:v20-operator-rebuild .
```

Compare the four payload hashes and the generated raw genesis with those recorded in the kit. A Docker image ID also covers labels and image metadata and may differ between builds. A clean committed release and independent builds can later use `package_sdk_release.py`.

## Before inviting remote operators

1. Freeze the source intended for distribution and review the v20 Rust, OS and wallet dependency findings. Produce packages for the architectures that participants will run. Record which payloads a separate build reproduced.
2. Choose an operator onboarding window long enough for new miners to earn and bond. Measure miner arrivals, departures, block intervals and propagation on the intended hosts before selecting difficulty and launch heights.
3. Agree on a new public genesis, chain name, unique network settings and reset policy. Publish the checksums, discovery addresses and expected genesis through an authenticated channel. Each operator keeps its own keys, signing journal and persistent state.
4. Rehearse funding, the first election, a split and recovery across separate machines. Operators independently check the same first-election height, hash, seats and backing. Compare finalized blocks, issuance and restart behavior across operators.
5. Provide an authenticated wallet RPC endpoint or let participants use their locally synced nodes. Public RPC needs TLS, resource controls and read/signed-transaction access, with validator administration confined to trusted local interfaces. A public-facing wallet build needs an explicit endpoint permission and genesis verification.

[Preview a longer invitation-only mining window](INVITATION-PILOT.md) · [Pilot genesis verification](invite-preview-verification.json)
