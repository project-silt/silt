# Silt invitation rehearsal for Linux ARM64

This is an offline trial with practice SILT. The enclosed short-window chain is for testing the transition in minutes. For an actual invitation launch, the coordinator and operators agree on a fresh timestamp, mining parameters and genesis.

From the extracted kit directory, verify the checksums, load the images and compare their full IDs with candidate.json.

```sh
sha256sum -c SHA256SUMS
docker image load --input silt-pilot-arm64.docker.tar
docker image inspect --format '{{.Id}}' silt-peer:v20-invite-rc silt-sdk:v20-invite-tls silt-sdk:v20-invite-rc
docker run --rm --network none silt-peer:v20-invite-rc --version
docker run --rm --network none silt-sdk:v20-invite-tls siltcli --help
```

On macOS use `shasum -a 256 -c SHA256SUMS`. To inspect the inputs or repeat the local rehearsal, run these commands in the kit directory.

```sh
tar -xzf silt-sdk-source.tar.gz
tar -xzf operator-tls-source.tar.gz
cd silt-sdk
sha256sum -c FILES.sha256
python3 substrate/localnet/sdk_docker.py --image silt-sdk:v20-invite-rc \
  --live-reconnect-mining --output ../handoff-repeat.json --logs ../handoff-logs
python3 substrate/localnet/sdk_signer_rewards.py --image silt-sdk:v20-invite-rc \
  --output ../outage-repeat.json
```

[Separate-host requirements](SEPARATE-HOSTS.md) specifies the machine details and network access to provide. [Operator commands](SDK-OPERATORS.md) covers mining and the funded election. Use the shell-free peer image for the node and the TLS-hardened silt-sdk:v20-invite-tls for wallet and RPC tools. The base silt-sdk:v20-invite-rc is included to reproduce the build. To run the CLI against a running peer, put the toolbox on its network namespace using Docker's `--network container:PEER_NAME`. Keep validator data on its own persistent volume.

[TLS toolbox backport](OPERATOR-TLS.md), [Build identity and issuance](candidate.json), [DNS interoperability](peer-dns.json), [listener policy](invite-listeners.json), [binary comparison](invite-rebuild.json), [peer packages](peer-os.json), [toolbox packages](operator-os.json), [Rust](rustsec.json) and [wallet](wallet-dependencies.json) contain the verification evidence. [Review summary](V20-REVIEWED.md) describes remaining advisories and deployment scope.
