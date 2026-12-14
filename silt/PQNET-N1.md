# Silt N1: post-quantum encryption between upgraded nodes

**Status:** written on branch `silt/pqnet-n1` (based on rc12 `a420d3731`), local only. NOT in the
launch node. Plan: public testnet after the Dec 19 launch, then W7's review. Master plan: A12
(`SILT-V2-PLAN.md`). Earlier notes: `silt/PQNET.md`.

**What N1 is, in one line:** post-quantum encryption between upgraded nodes. Older nodes still
connect over classic Noise. PeerIds don't change. N1 does **not** give post-quantum identities;
that's N4.

## 1. What changed

All the transport changes are in the vendored litep2p 0.9.5 (`vendor/litep2p`, see its
`SILT.md`). sc-network is unchanged.

| Where | Change |
| --- | --- |
| `vendor/litep2p/src/silt_pq.rs` (new) | ML-DSA-65 seed file, certificate and binding, TLS context, peer checks, pins, per-IP cap, counters, the process-wide setting |
| `src/transport/tcp/connection.rs` | `negotiate_connection` offers `/silt/pq-tls/1` before `/noise`; `SecureStream` = Noise or TLS; downgrade check after Noise |
| `src/transport/tcp/mod.rs` | builds the PQ state before listening; per-IP cap; one PQ-only redial after a stripped offer; per-peer link counters |
| `src/crypto/noise/mod.rs`, `src/schema/noise.proto` | new payload field `silt_pq_capable = 5117` (uint32, value 1) |
| `src/lib.rs` | with PQ on, TCP is the only transport: WebSocket/QUIC/WebRTC listen addresses are errors, the (empty) WebSocket transport sc-network always adds is dropped |
| `node/src/pqnet.rs` (new), `cli.rs`, `command.rs`, `service.rs` | flags, checks, install, fail-closed start, Prometheus metrics, `silt-node pq-pin` |

### 1.1 Negotiation (one TCP port)

1. multistream-select, dialer offers `/silt/pq-tls/1`, then `/noise`. Old nodes answer `na` to
   the first and take `/noise`.
2. `/silt/pq-tls/1`: TLS 1.3 only, key exchange **X25519MLKEM768 only**, signatures **mldsa65
   only**, both sides send a certificate, no session cache, no tickets, no resumption, no
   certificate compression. After the handshake the node checks that the negotiated group *is*
   X25519MLKEM768 (`SSL_get0_group_name`) and refuses the link otherwise.
3. Then yamux, as before.

`/noise`: stock Noise XX, plus the **PQ-capable flag**: a new protobuf field in the Noise
handshake payload (`silt_pq_capable = 5117`, value 1). It travels inside the Noise handshake,
which encrypts and authenticates it, so a classical on-path attacker can't add or remove it.
Old decoders skip unknown fields (tested against an old-schema prost decoder and rust-libp2p
0.51).

**Downgrade rule:** if both ends flag PQ-capable but the link came up as Noise, the PQ offer was
stripped. Both ends close the link and count `pq_offer_stripped`. The dialer redials at once,
offering PQ-TLS only, and remembers the peer as PQ-capable (dials offer PQ-TLS only from then
on).

**No redial loops (W7):** the PQ-only redial happens at most **once per peer per 60 s**
(`STRIP_RETRY_INTERVAL`); otherwise the dial just fails and sc-network's own reconnect, with its
backoff, dials again PQ-only. After a strip, the PQ-only hint is **held for 10 minutes**
(`STRIP_HINT_HOLD`) even if PQ-only offers are refused, so an attacker can't make the node loop
through strip, redial, refuse, forget. After that, a refused PQ-only offer drops the hint, so a
node that rolled back to an old release is reached over Noise again; a forged refusal gains
nothing, because the authenticated flag catches the next strip. Tests:
`stripped_offer_redials_are_rate_limited`, `strip_hint_is_held_against_forget_loops`.

**Pinned peers and pq-only mode never fall back:** to a pinned peer, and in pq-only mode, the
dialer offers only `/silt/pq-tls/1`, and the listener refuses a Noise link from a pinned PeerId
(`peer_not_pq_capable`). In pq-only mode the listener doesn't offer `/noise` at all.

### 1.2 Identity (PeerId unchanged)

The PeerId stays the Ed25519 one. Each node has an ML-DSA-65 key from
`<network dir>/peer-ml-dsa-65.seed` (32 bytes, mode 0600, made on first start, refused if group
or others can read or write it, if it's a symlink, or if it isn't 32 bytes).

The self-signed certificate carries a **binding extension** (OID
`2.25.125095292750154723328242760155641101377`, non-critical):

```
version (1 byte = 1) | genesis hash (32) | key length (2, BE) | Ed25519 public key (libp2p protobuf) | Ed25519 signature (64)
signature = Ed25519.sign( "silt-pqnet-n1/ed25519-binds-ml-dsa-65" | 0x01 | genesis (32)
                          | len (2, BE) | Ed25519 key protobuf | len (4, BE) | DER ML-DSA-65 SPKI )
```

A peer is accepted when:
1. TLS CertificateVerify proves the ML-DSA key (OpenSSL);
2. the certificate is a single self-signed ML-DSA-65 leaf of at most 16 KiB, inside its dates;
3. exactly one binding extension parses strictly, its genesis is ours (`wrong_genesis`
   otherwise), and the Ed25519 signature verifies over our genesis and the certificate's SPKI;
4. the PeerId of that Ed25519 key equals the dialed PeerId, when the address names one;
5. if the PeerId is pinned, the SHA-256 of the certificate's DER SPKI is one of its pins
   (`pin_mismatch` otherwise). This applies to inbound links too.

**PQN-1:** `not_before` = now − 2 days (`not_after` = `not_before` + 3,650 days). A peer whose
clock is up to about 2 days ahead is still accepted; 3 days ahead is refused (both tested).

### 1.3 Pins

`pin = SHA-256( DER ML-DSA-65 SubjectPublicKeyInfo )`, as 64 lowercase hex characters. The DER
SPKI is 1,974 bytes: `30 82 07 b2 30 0b 06 09 60 86 48 01 65 03 04 03 12 03 82 07 a1 00` and the
1,952-byte public key.

**Shared test vector:** seed `000102…1f` (bytes 0 to 31) gives the pin
`b8b62131bfbe84433efb2273d7f5b87f7a22854a2cfd366fc2aead86d837c52d`. Check it with plain OpenSSL
3.5+:

```
openssl genpkey -algorithm ML-DSA-65 -pkeyopt hexseed:000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f \
  | openssl pkey -pubout -outform DER | sha256sum
```

(Computed with OpenSSL 3.6.3 on the Mac and checked by the Rust test `pin_test_vector`.)

## 2. How to run it

```
silt-node … --pq-network hybrid                         # default
silt-node … --pq-network pq-only --pq-peer-pin <PEER_ID>=<PIN> …
silt-node pq-pin --chain <spec> --base-path <dir>       # prints this node's pin
silt-node pq-pin --network-dir <dir>                    # same, given the directory
```

- `--pq-network hybrid|pq-only` (default `hybrid`). It's a node setting, never on-chain.
- `--pq-peer-pin <PEER_ID>=<PIN>`: repeatable, at most two pins per peer (key rotation). A
  malformed pin stops the node. Every pin is logged at start.
- In **pq-only** mode every `--reserved-nodes` and boot node (flag or chain spec) must have a
  pin, or the node refuses to start. In hybrid mode each unpinned one gets a warning.
- `--pq-max-pending-handshakes-per-ip <N>` (default 8).
- **Refused at start:** `--network-backend libp2p`; any `/ws`, `/wss`, `/quic*`, `/webrtc*`,
  `/webtransport` or `/tls` in `--listen-addr`, `--public-addr`, `--bootnodes`, chain-spec boot
  nodes or `--reserved-nodes`. `/ws` addresses learned from peers are skipped (the peer is not
  banned; its TCP addresses still work).
- **Fail closed:** the node installs the setting before the network starts (write-once: a second
  install with other values is an error) and, after the network is built, refuses to run unless
  litep2p's TCP transport took it.
- The seed file sits next to the node key in the network directory. Back it up with the node
  key; deleting it makes a new key, which changes this node's pin (peers that pinned it refuse
  it until they update).

### 2.1 Metrics and logs

| Metric | Meaning |
| --- | --- |
| `silt_pqnet_peer_links{peer_id, transport}` | open links per peer, `transport` = `pq` or `noise` |
| `silt_pqnet_peers{transport}` | peers with at least one open link of that kind |
| `silt_pqnet_refusals_total{reason}` | `wrong_genesis`, `pin_mismatch`, `peer_not_pq_capable`, `pq_offer_stripped`, `handshake_failure`, `handshake_limit` |
| `silt_pqnet_links_opened_total{transport}` | links opened since start |
| `silt_pqnet_pq_retries_total` | PQ-only redials after a stripped offer |

Labels never carry remote text. Every link open logs `peer link open (post-quantum encryption)`
or `(classic Noise: peer not upgraded)` with the PeerId (target `litep2p::silt-pq`), and every
10 minutes the node logs `peer links: X post-quantum, Y Noise; refused since start: Z`.

**Switch rule (W7):** move a network to pq-only only once every validator and bootnode shows
`transport="pq"` links in these metrics, and keep one hybrid bootnode for a few weeks.

## 3. Threat model and limits

- **Recorded traffic (harvest now, decrypt later):** links between two N1 nodes use
  X25519MLKEM768, so recorded traffic stays protected if either X25519 or ML-KEM-768 holds.
  Links with older nodes are classic Noise until they upgrade.
- **PQN-2: an unpinned peer's PQ key is bound only by its Ed25519 identity.** A quantum attacker
  who can forge Ed25519 signatures can bind its own ML-DSA key to a victim's PeerId and
  impersonate that peer until N4 (ML-DSA PeerIds). Pins close this for reserved peers, sentry
  links and bootnodes. Recorded traffic stays protected by the hybrid key exchange either way.
- **Downgrade by stripping:** detected by the authenticated Noise flag; the link is closed and
  retried PQ-only. An attacker who can break X25519 *during* the handshake could forge the
  flag's absence; against that, use pins or pq-only mode.
- **Denial of service:** an on-path attacker can always block links. Handshakes are capped:
  one timeout for the whole handshake (`connection_open_timeout`, 10 s in the node by default
  through litep2p), 16 KiB certificate limit (OpenSSL `max_cert_list` plus a DER length check),
  and at most 8 unfinished inbound handshakes per IP address. ML-DSA verification costs more
  CPU than Ed25519; the per-IP cap bounds it per address, not per botnet.
- **Not in N1:** PQ identities (N4), RPC (separate track, the v1 gateways for now), the
  N3 pq-only default.
- **Wording:** N1 = "post-quantum encryption between upgraded nodes". N3 = "all node links use
  post-quantum encryption; pinned peers are post-quantum authenticated". "Post-quantum
  identities for all" only after N4. Public docs keep saying "planned to follow" until N1 ships.

## 4. OpenSSL

- Statically linked, built from source by `openssl-src` (`vendored` feature). rust-openssl
  `=0.10.81`, openssl-sys `=0.9.117`, tokio-openssl `=0.6.5`.
- **openssl-src `300.5.5+3.5.5`** (OpenSSL 3.5.5, 27 Jan 2026), the newest 3.5.x that
  openssl-src offers (checked on crates.io, Dec 13 2026; the crate's newest overall is
  `400.1.0+4.1.0`, and its newest 3.x is `300.6.1+3.6.3`). The lock had `300.5.4+3.5.4`.
- **Advisories checked (Dec 13 2026, openssl-library.org/news/vulnerabilities):** OpenSSL's own
  3.5 branch is at **3.5.10** (1 Dec 2026); openssl-src lags it. Fixed after 3.5.5, and
  therefore **still present in 3.5.5**:
  - 3.5.6: CVE-2026-2673 (Low, a TLS 1.3 server may pick an unexpected key-exchange group).
    Not reachable here: one group is configured, and the node checks the negotiated group after
    every handshake. Also CVE-2026-28387..28390, 31789, 31790 (DANE, CRL, CMS, 32-bit hex, RSA
    KEM): code N1 doesn't call.
  - 3.5.7: CVE-2026-34180 (ASN.1 primitives over 2 GB; the certificate cap is 16 KiB),
    CVE-2026-7383 (ASN.1 multibyte string conversion; N1 never converts peer name strings), the
    rest CMS, PKCS#7, PKCS#12, CMP, CRMF, QUIC, FFC-DH, AES-OCB/SIV: not called.
  - 3.5.8: CVE-2026-75803, 14457, 18798, 54874, 63072, 63073 (AEAD EVP_Cipher, RPK, QUIC, DTLS,
    CMS, CMP): not called; N1 has no raw public keys, QUIC or DTLS.
  - 3.5.9: thirteen, including CVE-2026-84782 (High, DTLS retransmission) and CVE-2026-72897
    (`SSL_set_SSL_CTX` mid-handshake): N1 uses no DTLS and never calls `SSL_set_SSL_CTX`.
  - 3.5.10: thirteen, including CVE-2026-35190 (TLS 1.3 key share with the Suite B flag; N1
    doesn't set Suite B) and the rest QUIC, CMS, PEM, AES-SIV, DANE: not called.
  - Fixed in 3.5.5 itself (so now closed): CVE-2025-15467 (High, CMS), CVE-2025-66199 (TLS 1.3
    compressed certificates; N1 also turns certificate compression off), and eight more.
- **W7 ruling (Dec 13):** 3.5.5 is fine for compiling and private tests. **Option (b) is
  required before any N1 node joins the public testnet or mainnet:** the newest 3.5.x on the
  day the public build freezes (3.5.10 today) from the signed official tarball, a vendored tree
  provably equal to it, a small openssl-src diff, unused features disabled at build time, a
  startup version check, a weekly advisory watch, and amd64/arm64 builds that still match.
  Status and proof script: `silt/openssl/README.md`, `silt/openssl/verify-openssl.sh`.
- The node logs the linked OpenSSL version at startup and refuses PQ networking if it isn't
  the expected one (`EXPECTED_OPENSSL_VERSION_NUMBER`, 3.5.10 = `0x305000a0`).
- Recheck the advisories weekly and before each release (owner: see `silt/openssl/README.md`).

## 5. Tests

See §6 for the commands and results. Coverage of W7's list:

| W7 test | Where |
| --- | --- |
| old↔N1 both ways | `tcp::silt_pq_tests::{n1_dials_old_over_noise, old_dials_n1_over_noise}`; `tests/silt_pq.rs` against rust-libp2p 0.51 both ways |
| old nodes ignore the flag | `silt_pq::tests::noise_flag::old_decoder_ignores_flag`; the rust-libp2p tests |
| stripped PQ offer, detect and retry | `stripped_offer_detected_by_both_ends`, `stripped_offer_retried_pq_only_and_connects`, `persistent_stripping_never_yields_noise` |
| forged binding / wrong pin (both ways) | `forged_binding_on_attacker_key_is_refused`, `binding_signed_by_other_ed25519_key_names_that_key`, `wrong_pin_refused_by_dialer`, `wrong_pin_refused_by_listener_for_inbound`, `second_pin_allows_key_rotation` |
| replayed certificate without its key | `replayed_certificate_cannot_be_served_without_its_key` (OpenSSL won't pair it; CertificateVerify needs the key) |
| wrong genesis | `wrong_genesis_is_refused`, `genesis_field_changed_without_resigning_is_refused`, `wrong_genesis_refused_both_ways` |
| slow and oversized handshakes | `silent_peer_times_out`, `stall_inside_tls_hits_the_whole_handshake_timeout`, `oversized_certificate_is_refused`, `per_ip_cap_on_unfinished_handshakes` |
| X25519MLKEM768 in use | group checked after every handshake; `classic_key_exchange_is_refused`; localnet log/pcap (§6) |
| clock skew | `clock_skew_within_a_day_is_tolerated`, `clock_far_ahead_is_refused`, `certificate_not_before_is_backdated` |
| pq-only refuses Noise both ways | `pq_only_dialer_refuses_noise`, `pq_only_listener_refuses_noise`, `pq_only_n1_and_old_libp2p_never_connect` |
| pinned peers never fall back; reconnect path | `pinned_peer_never_falls_back_to_noise` (repeated dials), `persistent_stripping_never_yields_noise`; localnet (§6) |
| rollback to the old release | `rolled_back_peer_is_reached_over_noise_again`; localnet (§6) |
| process-wide setting fails closed | `tests/silt_pq_global.rs` |
| TCP only | `websocket_listen_address_is_refused_with_pq`, `websocket_peer_addresses_are_skipped_not_banned`, `pqnet::tests::non_tcp_protocols_are_found` |
| fuzzing the handshake parser | `fuzz/fuzz_targets/silt_pq_certificate.rs` (cargo-fuzz, nightly); stable stand-in `mutated_certificates_never_verify` |
| sentry links, validators restarted one at a time with finality watched | localnet (§6) |

**Chain-spec and launch-config audit (W7 condition 2):** no bootnode, reserved or sentry address
in `silt/` scripts, `node/src/chain_spec`, `silt/migration/params` (mainnet-v2 and testnet) or the
rc12 tree uses `/ws` or `/wss`. The only hit is the Bittensor `…/tcp/30333/ws/…` fixture in
`silt/migration/tests/test_migration.py`, which the genesis tool already refuses.

## 6. Test results

Run on Dec 14, 00:16–00:45 UTC, in a Docker container capped at 2 GB (`silt-pqnet-cargo`,
toolchain image `silt-subtensor-toolchain:1.89`, aarch64). Logs are in the coordinator's
scratchpad, `pqnet-logs/t4.log` through `t10.log`.

| Command (in `vendor/litep2p`) | Result |
|---|---|
| `cargo test --lib silt_pq` | **54 passed**, 0 failed (`t4.log`) |
| `cargo test --features websocket --test silt_pq --test silt_pq_global` | **7 passed**: rust-libp2p interop both ways, pq-only vs old never connect, N1 ping over PQ-TLS, /ws listen refused, /ws peer addresses skipped without a ban, global setting write-once (`t7.log`) |
| `cargo test --features websocket --lib` (all of litep2p) | **355 passed**, 0 failed, 1 ignored (upstream) (`t8.log`) |
| `cargo test -j1 --features websocket --test mod --test substream --test user_protocol --test user_protocol_2 --test custom_executor` | **174 passed**, 0 failed, 2 ignored (upstream) (`t10.log`) |
| `sh silt/openssl/verify-openssl.sh` | signature good (OpenSSL release key), tree == openssl-3.5.10.tar.gz, base crate checksum OK |
| **Option (b) wired: OpenSSL 3.5.10 with the `SILT_DISABLED` options**, `cargo test --features websocket --lib silt_pq` | **54 passed**; `linked_openssl_is_the_expected_one` confirms 3.5.10 (`t11.log`) |
| same, `cargo test -j1 --features websocket --test silt_pq --test silt_pq_global --test mod` | **170 passed**, 0 failed, 2 ignored (`t12.log`) |

The unit tests that matter for review: old↔N1 both ways; stripped offer detected, redialled
PQ-only and rate-limited; persistent stripping never yields Noise; wrong genesis both ways;
wrong pin at the dialer and the listener; pinned peers never fall back; forged and replayed
certificates; oversized certificates; classic-only key exchange refused; silent and stalled
handshakes time out; per-IP cap; clock skew of +1 day accepted and +3 days refused;
`linked_openssl_is_the_expected_one`.

Fix found by the tests: after a stripped connection closes, a redial from the listen port (port
reuse, on in the node) hits our own TIME_WAIT entry (`EADDRNOTAVAIL`). The PQ-only redial now
uses an ephemeral local port, and the test runs with port reuse on, as the node does.

**Not yet run (need a node build at ≥3,300 MB free, or a build box):** node crate compile and
its `pqnet` unit tests, `pq-pin` output against the test vector, and the localnet: a mixed
old/N1 network, pq-only, sentry links, validators restarted one at a time with finality watched,
rollback to the old release, sc-network's reconnect path with pinned and pq-only peers, and a
packet capture showing X25519MLKEM768. The fuzz target (`vendor/litep2p/fuzz`) builds with
nightly cargo-fuzz and hasn't been run; `mutated_certificates_never_verify` (3,000 mutations)
stands in for it on stable.
