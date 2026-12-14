# OpenSSL for Silt N1 (W7's OpenSSL conditions, Dec 13)

N1's post-quantum node links use OpenSSL, built from source and linked statically. W7's
ruling: openssl-src 300.5.5 (OpenSSL 3.5.5) is fine for compiling and private tests. **Before any
N1 node joins the public testnet or mainnet, the build must use the newest OpenSSL 3.5.x
(today 3.5.10) from the official tarball** (option b).

## Option (b): `vendor/openssl-src`

- `vendor/openssl-src` = the published crate openssl-src `300.5.5+3.5.5` (crates.io checksum
  `3f1787d5…f709`) with:
  - `openssl/` replaced by the official **openssl-3.5.10.tar.gz** tree, unchanged. The tarball's
    SHA-256 is `809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03`. It's signed
    by the OpenSSL release key `B146 647E 45A7 B339 47AB 226B 2A2C 87D1 6169 2D40` (signing
    subkey `C46E D3F2 CBEF DA1F DAAD A442 64ED 7B1D CCE7 1CB2`, signature dated 2026-12-01);
  - the version set to `300.5.10+3.5.10`;
  - the `SILT_DISABLED` configure options (below).
- **The 139 MB `openssl/` tree is not committed.** `sh silt/openssl/verify-openssl.sh --fetch`
  fills it from the verified tarball. Only the build files (`Cargo.toml`, `src/lib.rs`,
  licences, README) are in git.
- **Proof anyone can run:** `sh silt/openssl/verify-openssl.sh` from the repository root (Docker
  and network). It downloads the tarball and signature, checks both, `diff -r`s the tree against
  `vendor/openssl-src/openssl`, downloads the base crate and prints the build-file diff (version
  and options only).
- **Wired (Dec 14):** `[patch.crates-io] openssl-src = { path = "vendor/openssl-src" }` in the
  workspace `Cargo.toml` and in `vendor/litep2p/Cargo.toml` (for standalone tests). The lock
  entry is `openssl-src 300.5.10+3.5.10` (path source, no checksum).
  `EXPECTED_OPENSSL_VERSION_NUMBER = 0x305000a0`. Before building, run `verify-openssl.sh
  --fetch` to fill the tree.
- **Side effect:** the workspace patch also moves `sdk/bittensor-core` (the fernet `vendored`
  feature) to this OpenSSL with these options. Fernet uses AES-128-CBC and HMAC-SHA256, both
  kept, but rebuild and test that crate before its next wheel release.
- **Disabled at build time** (`SILT_DISABLED` in `vendor/openssl-src/src/lib.rs`): DTLS, QUIC,
  SSL 3, TLS 1.0, TLS 1.1, CMS, CMP, OCSP, CT, TS, SRP, SRTP, PSK, RFC 3779, NPN, SCTP,
  engines, DSO, dynamic engines, AFALG, padlock, weak SSL ciphers, RC2, RC4, RC5, MD2, MD4,
  MDC2, Blowfish, CAST, DES, IDEA, SEED, Camellia, Whirlpool, SM2/3/4, GOST, ARIA, OCB, SIV,
  binary-field EC. openssl-src already passes no-shared, no-module, no-tests, no-comp, no-zlib
  and no-legacy.
- **Can't be disabled, or kept on purpose:**
  - TLS 1.2: kept compiled in, refused at run time (the context allows TLS 1.3 only);
  - RSA, DH and ECDSA code: needed by the default provider and X.509 parsing, and never
    negotiated (sigalgs `mldsa65` only, group `X25519MLKEM768` only);
  - X.509 and ASN.1 parsing: needed for certificates (capped at 16 KiB).
  Checked Dec 14: rust-openssl 0.10.81 and openssl-sys 0.9.117 build with the full list (the
  Configure line in the build output shows every option), and all litep2p tests pass.
- **The node logs its OpenSSL version at startup** and refuses PQ networking with any other
  version (`check_openssl_version`). It expects 3.5.10.
- **Advisory watch:** whoever owns the N1 release (W11 now; then the node release owner) checks
  openssl-library.org/news/vulnerabilities and the openssl-announce list **weekly**, and again
  before each release. A High-severity advisory in code N1 uses means a new node release. Any
  other advisory is recorded in PQNET-N1.md §4 with a reachability note.
- **Reproducible builds:** the amd64 and arm64 release builds must still match
  (silt/REPRODUCIBLE.md). OpenSSL builds from this tree with the toolchain image's fixed
  compiler, and adds no timestamps or paths beyond what openssl-src already handles. Check this
  with the first release build that includes N1.
- **Updating:** set `VERSION` and `SHA256` in `verify-openssl.sh`, replace `openssl/` with the new
  tarball tree, set the crate version, update the expected version number, and run the script.
  If openssl-src publishes a current 3.5.x first, use it instead: drop the vendored tree and
  keep `SILT_DISABLED` through a small patch.
