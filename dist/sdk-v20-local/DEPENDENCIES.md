# Dependency review for the Silt v20 operator candidate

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

An isolated candidate changes only the snow version and checksum in the node lockfile. Cargo resolved `litep2p` 0.17.0 and `libp2p-noise` 0.45.0 against 0.9.7 in the locked Linux ARM64 graph. The patched crate compiled on the ARM64 macOS host. Rescanning the candidate removed this one match and left 17 for the node. The distributed and running v20 node still uses 0.9.6. [Candidate lockfile patch](snow-0.9.7.patch) · [Dependency comparison](candidate-noise-update.json)

To evaluate the update, copy the supplied patch to `packages/silt-testnet/patches/snow-0.9.7.patch` in a separate checkout, then apply it and resolve the target graph. Then build a new labeled node image from that source, compare the runtime Wasm and raw genesis, and repeat the launch, network split, one-validator outage and recovery tests with the patched peers. Verify a fresh observer and mixed-version reconnect before an intended in-place node binary update.

```sh
git apply --check packages/silt-testnet/patches/snow-0.9.7.patch
git apply packages/silt-testnet/patches/snow-0.9.7.patch
cargo tree --locked --target aarch64-unknown-linux-gnu \
  --manifest-path substrate/sdk-node/Cargo.toml -e normal -i snow@0.9.7
```

## Remaining review before a public launch

- **DNS**. Identify which resolver, DNS security validation, text-record parsing, and record-encoding functions the public bootnode and discovery configurations use. Local Docker exercises peers with local addresses. Review pinned SDK-compatible upgrades and all 13 findings.
- **TLS trust and decompression**. Check which client paths consume the `webpki-roots` store, and which inputs reach `zstd-safe` with legacy support in the node. Update affected transitive versions and test the corresponding network/sync paths.
- **Cryptography**. The `crypto-bigint` advisory concerns timing behavior in specific operations. Map those operations to enabled signers and key material. The `curve25519-dalek` advisory concerns an x86 AVX-512 backend. The packaged node is ARM64 and the browser signer uses Wasm. Evaluate hardware/backend selection separately before offering an x86 operator binary.

The local network operates with practice funds. Public peer exposure still needs remediation or a documented, independently reviewable disposition for each applicable finding. [Complete Rust dependency inventory](rustsec.json)
