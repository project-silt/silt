# Silt v20 dependency review and invitation candidate

This review covers the Linux ARM64 operator and peer images, the runtime and signing Wasm, and the Silt build of the Talisman extension. The invitation chain uses practice SILT. Its raw short-window spec is for rehearsals. The candidate, both images, checksums and local evidence are collected in the [operator kit](../../dist/sdk-v20-invite-rc/).

## Node and operating system

| Change | Reason and verification |
| --- | --- |
| Upgrade Noise to snow 0.9.7 and remove both Hickory 0.24.4 crates | The peer handshake and older DNS stack appeared in 14 node advisory matches. Backported libp2p adapters preserve the SDK interfaces while both dependency paths now resolve Hickory 0.26.4. See the [transport provenance](../../substrate/sdk-node/vendor/UPSTREAM.md) and the kit’s DNS restart receipt. |
| Use shared system OpenSSL | The old Rust build used bundled OpenSSL 3.6.3. The build now selects Debian’s maintained shared ABI, and the image check compares the actual peer libraries to the audited operator copies by hash. [OpenSSL 3.6 upstream advisories](https://openssl-library.org/news/vulnerabilities-3.6/) |
| Set TCP defaults and reject WebRTC for this release | The SDK could automatically enable a WebRTC listener on an observer. Silt uses TCP and Noise, and the DTLS code in this OpenSSL release has open tracker entries. An unsupported request now gives an operator error. [Node service](../../substrate/sdk-node/src/service.rs) |
| Split the peer from the operator tools | The peer runs as UID 65532 with a dedicated data volume. It contains the node, its runtime libraries, CA certificates and notices. The CLI, shell, Python and package manager are confined to the operator image. |
| Update the operator base and Python HTTP client | The pinned Debian 13 snapshot supplies the interpreter, libraries and package records. The CLI uses Python’s HTTP response parser for RPC. Upstream GH-150752 was backported to the exact installed module, with a source-hash check. The runtime image has no pip. The optional timed relay installs its hash-pinned abi3 wheel in a separate build stage. [PSF advisory](https://github.com/psf/advisory-database/blob/main/advisories/python/PSF-2026-47.json) |

The RustSec normal target graph went from 18 to four vulnerability matches for the node. The two native-wallet matches, two runtime matches and one browser-signer match were traced to their actual algorithms, compiler backends and call paths. Additional native libraries and maintenance notices are covered in the [Rust reachability review](V20-RUST-REACHABILITY.md). That disposition is specific to the tested target, features and compiler.

### Debian tracker accounting

The scanner uses each installed **source** package and version, Debian’s own ordering via `dpkg --compare-versions`, and the matching release dataset. It records every remaining tracker row. The saved feed SHA-256 is `42c1f655a43aebf39f5c2da92a8dc730006f3abab3db8f6133795e5300e6cca7`. The feed was last modified at 01:45 UTC on December 2 (December 1 in Chicago). [Debian Security Tracker](https://security-tracker.debian.org/tracker/)

| Scope | Debian results |
| --- | --- |
| Peer image | Six source packages including the CA bundle. 517 resolved entries and 36 still listed open. Zero known published fixes newer than the installed version in the scanned release. The peer report retains source-level matches even when the affected binary or protocol is absent. |
| Operator image | 63 source packages. 1,145 resolved, 138 open, two undetermined, zero with a newer published Debian fix in the scanned release. The backported HTTP fix remains counted as open by Debian because its source package version is unchanged. |

The [peer-by-peer dependency disposition](V20-RUST-REACHABILITY.md) maps all 36 records to the shipped libraries and network configuration. Three longstanding glibc findings about stack guards and address layout remain relevant as hardening limitations. No release containing this glibc should claim those findings are fixed.

The operator toolbox runs the CLI against the validator’s local RPC for the private pilot. Its 140 open or undetermined entries include tools and modules outside that path. The SQLite shell and PAM namespace entries are the two undetermined cases. The peer contains neither library. Silt’s operator database is ParityDB. Python’s alternate-base64 finding concerns a different alphabet from the service’s `b64decode(..., validate=True)`. The CLI does not run an XML parser or mail service.

**Use `silt-sdk:v20-invite-tls` for wallet and RPC commands.** It adds CPython’s official 3.13 protection against eight compromised intermediate certificate keys to the exact Debian interpreter. A normal local TLS 1.3 connection succeeded, and the compiled module contains the upstream denylist. Debian still counts this entry by package version. The separate `silt-sdk:v20-invite-rc` image is included for build reproduction. The peer image is `silt-peer:v20-invite-rc`. [Upstream advisory](https://security-tracker.debian.org/tracker/CVE-2026-115557) · [Toolbox patch and reproduction](OPERATOR-TLS.md)

## Wallet and deployment

The extension has its own lockfile and build. The production scan fell from eight advisory matches to two and the full workspace from 122 to the same two. The high-severity `bigint-buffer` advisory concerns its native addon. The build disables that addon and emits only the JavaScript browser module. The `elliptic` package and the copy previously embedded by ethers v5 are both absent from the output. These decisions are enforced by checks of the built bundle. Disposable browser tests covered new ML-DSA and recovered sr25519 accounts, funded and empty fee books, and an HTTPS wallet profile accepting the right genesis and rejecting a mismatch. [Wallet dependency inventory](../../tools/silt-wallet/SILT-DEPENDENCIES.json) · [Local browser receipt](../../substrate/localnet/verified-dependency-review-wallet-local.json) · [HTTPS profile receipt](../../substrate/localnet/verified-dependency-review-wallet-https.json)

All 1,528 wallet workspace tests passed, alongside 10 SDK interoperability tests and the extension TypeScript checks. The normal loopback distribution at `dist/silt-wallet` matches the tested 107-file build. The HTTPS profile used an example hostname and a local read-only relay. An actual public wallet build needs the observer’s HTTPS origin and verified launch genesis.

## Local acceptance

- The split produced two different mining blocks at height 32. After reconnecting, five peers agreed on the same finalized block and state root at height 105. The canonical ledger contained 8 SILT of mining issuance at block 32. Block 33 added exactly 0.25 SILT of staking issuance. The runtime Wasm and rehearsal genesis stayed compatible with the earlier image.
- A non-root peer reached the older node through a DNS boot address. Each mined a block the other imported. Both restarted with the same identities and reconnected. The test published zero host ports.
- The assembled node reported TCP listeners for an observer and validator with default network settings. Explicit TCP and TCP/WebSocket worked. Both explicit WebRTC forms exited with a configuration error.
- Three validators kept finalizing during five measured payouts, heights 52 through 56, with one validator stopped. The offline validator and its nominator earned zero. The nominator kept all 0.03 SILT of its principal. The unpaid share went to active participants, with zero burn. Both returning accounts earned again by block 60.
- The recommended TLS-hardened toolbox repeated the DNS restart and outage drills. Blocks 52–56 again gave the offline validator and its nominator zero, principal stayed intact, and both earned again by block 61.
- The optional timed-reveal image built successfully against the new operator toolbox. Its pinned `bittensor-core 0.1.14` abi3 wheel imported with Debian Python 3.13.5. This check covers installation and import.
- A second ARM64 build used the 165 checksummed frozen source files, another compiler cache and Cargo offline on the same physical machine. Both builds produced identical node, native signer, custody tool and runtime Wasm bytes. The short and invitation-preview raw chain specs also matched byte for byte.

For the separate-host run, use the release image IDs and SHA-256 manifest, obtain one authenticated raw spec, and independently verify the first funded election. Keep each signer and its persistent journal on one host. The [host handoff](SEPARATE-HOSTS.md) specifies the host access, ports and tests. A separate-host run and a public wallet endpoint are distinct deployment steps.
