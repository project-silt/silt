# Build the Silt operator

Run these commands from the root of the chain repository. The operator image includes the node, runtime Wasm, CLI, custody tools and a miner benchmark. The public build uses pinned base images, a dated Debian snapshot, the Rust lockfiles and the aligned-slot runtime.

```sh
export SILT_IMAGE=silt:launch-operator
docker build --target operator -f packages/silt-testnet/docker/SDK.Dockerfile -t "$SILT_IMAGE" .
docker run --rm --network none "$SILT_IMAGE" silt-sdk-node --version
docker run --rm --network none "$SILT_IMAGE" siltcli --help
docker run --rm --network none "$SILT_IMAGE" silt-miner-benchmark 1 1000 32768
```

Build the image before setting a mining start time. The [mainnet operator guide](../../../docs/launch.md) covers generating the raw genesis, verifying the release, preserving data and starting a miner. Other nodes must use the same raw genesis. A Docker tag is local and can be reassigned. Publish the image content digest and signed hashes for the artifacts people actually download.

For an ordinary peer with no Python or shell, use the same Dockerfile with `--target peer`. The image runs the node as an unprivileged user and needs a writable persistent data volume. Keep wallet and validator keys outside either image. Use `--target cached-operator` only for local development with an explicitly supplied matching toolchain and operator base.
