# Silt patch to litep2p 0.9.5

**Source:** litep2p 0.9.5 from crates.io (MIT, `LICENSE`), copied unchanged except for one function.

**The change:** in `src/transport/common/listener.rs`, `AddressType::lookup_ip` builds its resolver from the system's DNS configuration (`TokioResolver::builder_tokio()`: `/etc/resolv.conf` and the hosts file). Upstream builds it from `ResolverConfig::default()`. It falls back to the upstream config only if the system config can't be read.

**Why:** upstream always queried Google Public DNS. On the litep2p backend (the node's default), `/dns4/...` bootnodes and reserved peers therefore had these problems:
- private and internal names never resolved;
- `/etc/hosts` entries and Docker container names never resolved (W6, A13 stage L, Dec 10);
- public names worked only if the host could reach 8.8.8.8.

That last point is a hidden dependency that a mainnet operator behind a firewall would hit.

**Checked on Dec 10** with two nodes and mDNS off (`--bootnodes`, and `--reserved-only` with a `/dns4` reserved peer):
- before the patch: a Docker name gave 0 peers, and nip.io (public DNS) gave 1;
- after the patch: the Docker name gives 1 peer in both modes, and nip.io still works.

**Drop this patch** when the node moves to a litep2p release that uses the system resolver.

# Silt patch 2: N1 post-quantum node links (branch `silt/pqnet-n1`)

**Not in the launch node.** Design, flags, threat model and tests: `silt/PQNET-N1.md`.

- New module `src/silt_pq.rs`: TLS 1.3 with OpenSSL (X25519MLKEM768 only, mldsa65 only),
  ML-DSA-65 key from `peer-ml-dsa-65.seed` (mode 0600), self-signed certificate with an
  Ed25519 binding extension (domain, version, genesis, Ed25519 key, SPKI), pins, per-IP cap on
  unfinished handshakes, counters, and the write-once process-wide setting (`install`).
- `transport/tcp`: multistream offers `/silt/pq-tls/1` before `/noise`; the connection is a
  `SecureStream` (Noise or TLS); after Noise, a stripped PQ offer is detected through the new
  Noise payload field and the dialer redials PQ-only once.
- `crypto/noise` and `schema/noise.proto`: field `silt_pq_capable = 5117`; `handshake` is
  unchanged for other callers, `handshake_with_pq_flag` is new.
- `lib.rs`: with PQ on, TCP is the only transport.
- `NegotiationError` is unchanged (sc-network matches it exhaustively); PQ refusals travel as
  `IoError(PermissionDenied | ConnectionAborted | ConnectionRefused)` with the reason in the
  log and the counters.
- New dependencies: openssl `=0.10.81` (`vendored`), openssl-sys `=0.9.117`, foreign-types 0.3,
  tokio-openssl `=0.6.5`. Fuzz target: `fuzz/` (cargo-fuzz).
- Tests: `src/silt_pq/tests.rs`, `src/transport/tcp/silt_pq_tests.rs`, `tests/silt_pq.rs`,
  `tests/silt_pq_global.rs`. Run them standalone (the dev-dependencies aren't in the
  workspace lock): copy the workspace `Cargo.lock` here and `cargo test --lib silt_pq` /
  `cargo test --test silt_pq --test silt_pq_global`.
