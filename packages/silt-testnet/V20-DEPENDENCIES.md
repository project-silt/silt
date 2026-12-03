# Dependency review for the Silt v20 operator candidate

This is the original practice-image scan. For the revised invitation candidate, use the [dependency review and release evidence](V20-REVIEWED.md). The image tags and remaining findings differ.

The December 1 scan used cargo-audit 0.23.0, Cargo 1.100.0 and RustSec database commit `8b46c1ad6c00f8bf237b4b12a64652364eb3b2e8`. It checked each locked version against the normal dependency graph for its target. Advisory counts can overlap across targets. This run covered Rust crates; OS packages and the separate browser extension JavaScript inventory require their own review.

| Target | Vulnerability advisory/package matches |
| --- | ---: |
| Linux ARM64 node | 18 |
| Native wallet | 2 |
| Runtime Wasm | 2 |
| Browser signing Wasm | 1 |

The ARM64 node groups into 13 DNS library findings (12 for `hickory-proto`, one for `hickory-resolver`), and one each for `snow`, `webpki-roots`, `zstd-safe`, `crypto-bigint` and `curve25519-dalek`. The raw report records each advisory ID and its callers. These counts identify affected package versions. Establishing the effect in Silt requires following the enabled features, target CPU and actual call paths.

## Noise transport update

The new match since the v18 scan is `RUSTSEC-2026-0626` on `snow` 0.9.6. Silt's Litep2p dependency uses this library for its peer handshake. The upstream advisory describes inconsistent state following a handshake error. The operator node includes the affected API. Before exposing peers publicly, update the dependency and run peer interoperability and recovery tests. [RustSec advisory](https://rustsec.org/advisories/RUSTSEC-2026-0626.html)

An isolated candidate changes only the snow version and checksum in the node lockfile. Cargo resolved `litep2p` 0.17.0 and `libp2p-noise` 0.45.0 against 0.9.7 in the locked Linux ARM64 graph. The patched crate compiled on the ARM64 macOS host. Rescanning the candidate removed this one match and left 17 for the node. The distributed and running v20 node still uses 0.9.6. [Candidate lockfile patch](patches/snow-0.9.7.patch) · [Dependency comparison](../../dist/sdk-v20-local/candidate-noise-update.json)

The Linux ARM64 candidate `silt-sdk:v20-snow097-874e673c` passed a five-node Docker rehearsal on one host. The native node binary changed. The wallet, custody decoder, runtime Wasm and raw genesis remained byte-identical. Two mining partitions produced different blocks at height 32. After reconnection all five peers agreed on a single chain through block 106, including a fresh observer. Mining had issued 8 SILT at height 32 and staking added 0.25 SILT at 33. In a separate outage the offline validator and its backer earned zero for five payouts, kept their principal, and earned again by block 65. Original and patched peers also reconnected and each imported the other's mined block. [Candidate test results](../../substrate/localnet/verified-sdk-v20-snow-patch.json)

To repeat the checks from the Silt project root, extract the frozen sources to a new temporary directory, apply the patch and build a separate image. The test scripts run from the full checkout. Choose a fresh output path for each run.

```sh
source_root=$(mktemp -d)
tar -xzf dist/sdk-v20-local/silt-sdk-source.tar.gz -C "$source_root"
patch -d "$source_root/silt-sdk" -p1 < packages/silt-testnet/patches/snow-0.9.7.patch
cargo tree --locked --target aarch64-unknown-linux-gnu \
  --manifest-path "$source_root/silt-sdk/substrate/sdk-node/Cargo.toml" -e normal -i snow@0.9.7
BUILDX_GIT_INFO=0 BUILDX_GIT_LABELS=0 docker build \
  --build-arg SILT_SOURCE_COMMIT=de620260-snow-0.9.7-874e673c \
  -f "$source_root/silt-sdk/packages/silt-testnet/docker/SDK.Dockerfile" \
  -t silt-sdk:v20-snow097-874e673c "$source_root/silt-sdk"
python3 substrate/localnet/sdk_docker.py --image silt-sdk:v20-snow097-874e673c \
  --live-reconnect-mining --output patched-handoff.json
python3 substrate/localnet/sdk_signer_rewards.py --image silt-sdk:v20-snow097-874e673c \
  --output patched-outage.json
python3 substrate/localnet/sdk_peer_compatibility.py --original silt-sdk:subnet-v20 \
  --candidate silt-sdk:v20-snow097-874e673c --output mixed-peers.json
```

The long-running practice network and frozen operator archive retain the baseline image. A public rollout still needs a pinned, reproducible patched release, review of the remaining advisories and a separately hosted rehearsal.

## Remaining review before a public launch

- **DNS**. Identify which resolver, DNS security validation, text-record parsing, and record-encoding functions the public bootnode and discovery configurations use. Local Docker exercises peers with local addresses. Review pinned SDK-compatible upgrades and all 13 findings.
- **TLS trust and decompression**. Check which client paths consume the `webpki-roots` store, and which inputs reach `zstd-safe` with legacy support in the node. Update affected transitive versions and test the corresponding network/sync paths.
- **Cryptography**. The `crypto-bigint` advisory concerns timing behavior in specific operations. Map those operations to enabled signers and key material. The `curve25519-dalek` advisory concerns an x86 AVX-512 backend. The packaged node is ARM64 and the browser signer uses Wasm. Evaluate hardware/backend selection separately before offering an x86 operator binary.

The local network operates with practice funds. Public peer exposure still needs remediation or a documented, independently reviewable disposition for each applicable finding. [Complete Rust dependency inventory](../../dist/sdk-v20-local/rustsec.json)
