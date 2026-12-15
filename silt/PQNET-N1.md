# Silt N1: post-quantum encryption between upgraded nodes

**Status (Dec 14):** on branch `silt/pqnet-n1` (based on rc12 `a420d3731`), local only.
PQ-only, no hybrid phase. **Lee, Dec 14 (later):** N1 continues on its own build machine
(`silt-n1-build`). W7 reviews it right after rc13 freezes. If it clears before genesis, it goes
in the launch node; otherwise it ships as a node update right after launch. Final commit due
Dec 17 12:00Z. The runtime is unchanged. W7's findings and the fixes are in section 8. Section 7 has the launch plan and
test list. Master plan: A12 (`SILT-V2-PLAN.md`). Earlier notes: `silt/PQNET.md`.

**What the launch node does, in one line:** every node link uses post-quantum encryption
(TLS 1.3, X25519MLKEM768), and Noise is refused both ways. Bootnodes, reserved peers and sentry
links are pinned to their ML-DSA-65 keys. PeerIds don't change (Ed25519). The node does **not**
give post-quantum identities to unpinned peers; that's N4 (PQN-2).

Sections 1–3 describe the litep2p mechanism, which still has a hybrid mode for its interop
tests. The node never uses it: `node/src/pqnet.rs` hard-wires `PqMode::PqOnly`.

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
silt-node … [--pq-peer-pin <PEER_ID>=<PIN> …]            # PQ-only, always
silt-node pq-pin --chain <spec> --base-path <dir>       # prints this node's pin
silt-node pq-pin --network-dir <dir>                    # same, given the directory
```

- PQ-only is the only mode; there is no flag for it. `--pq-network` was removed (passing it is a
  command-line error).
- `--pq-peer-pin <PEER_ID>=<PIN>`: repeatable, at most two pins per peer (key rotation). A
  malformed pin stops the node. Every pin is logged at start.
- Pins also come from the chain spec property `siltPqPeerPins` (section 7.2). Both sources are
  merged; the same pin from both counts once.
- Every `--reserved-nodes` and boot node (flag or chain spec) must have a pin, or the node
  refuses to start.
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

In the launch node every `transport="noise"` series stays 0: a non-zero value is a bug. (W7's
earlier hybrid-to-pq-only switch rule no longer applies: there is no hybrid phase.)

## 3. Threat model and limits

- **Recorded traffic (harvest now, decrypt later):** links between two N1 nodes use
  X25519MLKEM768, so recorded traffic stays protected if either X25519 or ML-KEM-768 holds.
  Links with older nodes are classic Noise until they upgrade.
- **PQN-2: an unpinned peer's PQ key is bound only by its Ed25519 identity.** A quantum attacker
  who can forge Ed25519 signatures can bind its own ML-DSA key to a victim's PeerId and
  impersonate that peer until N4 (ML-DSA PeerIds). Pins close this for reserved peers, sentry
  links and bootnodes. Recorded traffic stays protected by the hybrid key exchange either way.
- **Downgrade:** none in the launch node. It never offers or accepts Noise, and `check_noise_link`
  refuses any Noise link in PQ-only mode as a second guard (test
  `pq_only_refuses_any_noise_link_without_redial`). The strip detection and redial machinery
  matters only for litep2p's hybrid mode, which the node doesn't use.
- **Denial of service:** an on-path attacker can always block links. Handshakes are capped:
  one timeout for the whole handshake (`connection_open_timeout`, 10 s in the node by default
  through litep2p), 16 KiB certificate limit (OpenSSL `max_cert_list` plus a DER length check),
  and at most 8 unfinished inbound handshakes per IP address. ML-DSA verification costs more
  CPU than Ed25519; the per-IP cap bounds it per address, not per botnet.
- **Not in N1:** PQ identities (N4), RPC (separate track, the v1 gateways for now).
- **Wording for the launch node** (the old N3 wording, now at launch): "all node links use
  post-quantum encryption; bootnodes, reserved peers and sentry links are post-quantum
  authenticated by pins". "Post-quantum identities for all" only after N4. Public docs are not
  changed on this branch; the coordinator decides when they move from "planned to follow".
- **No rollback to a pre-N1 release.** A node without N1 speaks only Noise, so no launch node
  will link to it. Rolling back means going to the previous PQ-only build.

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

## 7. PQ-only launch plan (Lee, Dec 14)

### 7.1 The diff

The node is hard-wired to PQ-only. Removing the Noise/hybrid code from litep2p was the other
option; it was rejected because it's a much larger diff in already-tested transport code, and
it would break litep2p's own suite and the rust-libp2p interop tests. With PQ-only hard-wired
there's no downgrade surface left:

- **Node** (`node/src/pqnet.rs`, `cli.rs`, `command.rs`, `service.rs`):
  - `MODE = PqMode::PqOnly` is a constant, and `--pq-network` is gone;
  - every boot and reserved node must be pinned, or the node refuses to start;
  - new: `siltPqPeerPins` pins from the chain spec (`spec_pins`), merged with the CLI pins;
  - tests: `launch_mode_is_pq_only`, `spec_pins_parse_and_refuse_malformed`.
- **litep2p** (`silt_pq.rs`): in PQ-only mode, `check_noise_link` refuses with no redial and no
  hint bookkeeping, as a second guard. Test: `pq_only_refuses_any_noise_link_without_redial`
  (55/55 N1 tests pass, Dec 14 03:35Z).
- **Unchanged:** the runtime, sc-network, genesis.

### 7.2 Bootnodes and pins

- **Bootnode pins live in the chain spec.** The property is
  `"siltPqPeerPins": {"<peer id>": ["<pin>", "<optional second pin>"]}`.
  - The chain spec ships in the signed release bundle. A fresh node learns its bootnodes' pins
    from the same signed file as the bootnodes and the genesis, with no extra step.
  - Properties are not part of genesis, so adding pins doesn't change the genesis hash.
- **Making the spec:**
  1. Each bootnode operator starts the bootnode once (or runs `silt-node pq-pin --chain <spec>
     --base-path <dir>`), which creates `peer-ml-dsa-65.seed` (mode 0600) next to the node key.
     They send the release owner the printed pin with their peer id.
  2. Run `silt/pqnet/spec-pins.py spec.json --pin <peer id>=<pin> …`, then
     `spec-pins.py spec.json --check`. The check refuses a bootnode without a pin, a
     non-TCP bootnode, a malformed pin, or more than two pins for one peer.
  3. Sign the release as usual.
- **Validators, sentries and reserved peers:** each operator adds `--pq-peer-pin` for every
  `--reserved-nodes` entry. Pins are exchanged with the peer ids, through the same channel.
- **Back up the seed file with the node key.** Losing it changes the node's pin, and every peer
  that pinned it refuses it until their pins are updated.
- **Rotating a pinned node's PQ key:**
  1. Peers (and the spec, for a bootnode) add the new pin as a second pin and restart.
  2. The node switches to its new seed.
  3. Peers drop the old pin.
- **Changing bootnodes** needs a new signed spec. Old specs keep working as long as their
  bootnodes and pins are live.
- **Standby validator with a new node identity:**
  - It connects out to its pinned reserved peers. They accept it inbound as an unpinned PQ peer
    (PQN-2) until they add its pin.
  - Or it carries the primary's node key and seed file, so existing pins hold.
  - The seat-key fencing rules (NPOS.md 6.3) are unchanged.
- **Peers found through discovery** connect over PQ-TLS unpinned (PQN-2).

### 7.3 Test plan

**Build box** (`silt/pqnet/buildbox.sh`, for silt-repro-tmp at 16 GB). In order:
1. Verify and fetch OpenSSL 3.5.10.
2. Release build of the node.
3. `cargo test --release -p node-subtensor pqnet`.
4. The litep2p N1 tests.
5. The pin test vector checked through `silt-node pq-pin`.
6. The localnet.

It writes a summary to `silt/pqnet/out/summary.txt`.

**Localnet** (`silt/localnet/pqnet/run.sh all`): chain `local`, validators v1–v3 (seats One, Two,
Three), plus full nodes that have only the chain spec. Every check writes a PASS, FAIL or SKIP
line.

| Test | What passes |
| --- | --- |
| `links` | every node has PQ peers and zero Noise links; n4 (no CLI pins) learned v1's pin from the spec; finality advances |
| `wire` | packet capture: ClientHellos offer only X25519MLKEM768 (`00 0a 00 04 00 02 11 ec`) and ServerHellos choose it (`00 33 04 64 11 ec 04 60`) |
| `refuse` | the node won't start with an unpinned reserved node, an unpinned bootnode, a malformed pin, three pins, a `/ws` listen address, `--network-backend libp2p`, or `--pq-network` |
| `wrongpin` | a fresh node whose spec has a wrong pin for v1 counts `pin_mismatch` and never links to v1 |
| `restarts` | v1, v2, v3 restarted one at a time; finality passes +2 after each, and each has 2+ PQ peers again |
| `offline` | v3 down for 2 minutes then back: finality resumes, v3 catches up, no conflicting finalized blocks |
| `standby` | v3 fenced; standby v3b (new node key and PQ key) signs with seat Three; finality resumes |
| `freshsync` | a node with only the spec syncs from zero to the finalized tip, with the same hashes |
| `bootnode` | a new spec naming v2 as the bootnode: a fresh node joins through it |
| `rotate` | v2's PQ key rotated using two pins; v2 relinks to v1 and v3 on its new key |
| `rollback` | `OLD_BIN`: v2 on the previous PQ-only build keeps finality. `PRE_N1_BIN` (rc12): a node without N1 gets 0 peers |

**Testnet** (7 validators, Dec 15–17). Run the same list on real machines:
- restart every validator once, one at a time, with finality watched;
- one validator offline for 30 minutes;
- a standby takeover per NPOS.md 6.3;
- a fresh observer syncing from zero using only the spec;
- a bootnode change (new spec);
- a bootnode PQ key rotation with two pins;
- a rollback of one validator to the previous build;
- a pcap on one link.

Watch `silt_pqnet_*`: every `transport="noise"` series must stay 0, and refusals should be
explainable.

### 7.4 Moving the running testnet to PQ-only (one cutover, not a rolling upgrade)

A PQ-only node and a pre-N1 node can't link at all. Upgrading the testnet one validator at a
time would therefore split it:
- each upgraded validator is cut off;
- finality stalls as soon as neither side has more than 2/3 of the seats.

The cutover:
1. **Before:** every operator sends their peer id and pin (`silt-node pq-pin`, run against
   their existing base path, which creates the seed file). The release owner builds the
   testnet spec with `siltPqPeerPins` for its bootnodes and hands out each validator's
   `--pq-peer-pin` list. Check every config with the new binary on a copy first: the node
   refuses to start if any reserved or boot node is unpinned.
2. **At an agreed time:** all validators and bootnodes stop, switch binaries and flags, and
   start. Expect a short finality stall; the chain and its history are unchanged, since
   networking is off-chain.
3. **After:** check `silt_pqnet_peers{transport="pq"}` on every node and that finality resumes.
   Nodes that missed the cutover can't link until they upgrade.

**Scripts that need pins before they run against the N1 node:** `silt/localnet/up.sh`,
`npos/node.sh`, `testnet/node.sh` and `finality/*.sh` all pass `--reserved-nodes` or
`--bootnodes` without pins today. `silt/localnet/pqnet/run.sh` shows the pattern: a fixed seed
file per node, and `pq-pin` for the pin. The mainnet launch configs in `V2-LAUNCH.md` need the
same.

**Before W7's review:** the node-crate tests, the localnet results, the testnet results, and the
dependency diff, which is unchanged since `5c2b1135e` (openssl-src 3.5.10 path,
tokio-openssl 0.6.5).

## 8. W7's review of `5c2b1135e` (AUDIT-HELPER-N1-pq-networking.md) and the fixes

Each fix is its own commit with its test. The test logs are from the build box
(`silt-n1-build`, Ubuntu 24.04 x86-64, toolchain image `silt-subtensor-toolchain:1.89`).

| Finding | Fix | Test |
| --- | --- | --- |
| **N1-1** links die under send backpressure (`bad write retry`) | `SSL_MODE_AUTO_RETRY \| ACCEPT_MOVING_WRITE_BUFFER \| ENABLE_PARTIAL_WRITE` on the TLS context | `tls_survives_moving_write_buffers_under_backpressure`: yamux-shaped writes from alternating buffers, 4 KiB socket buffers, slow readers, both ways, multi-thread. **Without the fix it fails** (link closed after 12,336 bytes; box log `n1-1-before.log`); with it, it passes. Also `tests/silt_pq_bulk.rs`: 4 substreams × 32 MiB each way through yamux |
| **N1-2** handshake CPU on the network worker; per-IP cap only, IPv6 unlimited | PQ inbound handshakes run on their own tasks (aborted if dropped). Limits per prefix (IPv4 address, IPv6 /64, mapped IPv4 as IPv4): at most 8 unfinished and 10 starts/s (burst 20). Global: at most 64 unfinished and 200 starts/s. Memory bounded at 8,192 prefixes. Reserved and boot node literal IPs are exempt (up to 32 each). A refusal no longer stalls the poll (L-2). The warning is rate-limited to one per 10 s (L-1) | `handshake_limits::*` (8 unit tests: /64 grouping, global cap and release, refill, address spray, exemption, bounded memory, warning limit, validation); `handshake_flood_from_many_addresses_spares_reserved_peers` (120 silent connections from 40 addresses fill the global cap, the rest are refused, and a reserved peer still completes a PQ handshake during the flood) |
| **N1-2 follow-up** outbound PQ handshakes still ran on the network worker | Every queued handshake (inbound, dial, negotiate) runs on its own task when PQ is on (`push_handshake`) | `pq_handshakes_finish_while_the_transport_is_not_polled` (inbound and outbound handshakes complete while nothing polls the transport; **fails without the spawn**); `network_worker_keeps_linking_while_handshakes_stall` (56 handshakes stalled inside PQ-TLS; 8 honest peers link within 2 s; the timeout frees every stalled slot) |
| **N1-2b** global-cap lockout: 8 addresses (or 8 /64s of one /48) × 8 stalled handshakes held all 64 slots | (a) a whole inbound PQ handshake times out after 3 s (`inbound_handshake_timeout`); (b) the global cap on unfinished handshakes is 256 (the 200/s rate bucket stays the CPU limit); (c) an IPv6 /48 shares one cap of 16 across its /64s; (d) when every slot is taken, a newcomer that passes its own limits evicts the oldest unfinished handshake (at least 1 s old) of the prefix holding the most slots, instead of being refused | `eight_ipv4s_of_stalled_handshakes_do_not_lock_out_honest_peers`, `full_slot_table_evicts_stalled_handshakes_for_honest_peers`, `one_ipv6_slash_48_cannot_fill_the_slot_table` (all **fail before the fix**); `handshake_eviction::*` (4 unit tests) |
| **N1-3** non-validators refused at start (sc-cli default listen is `/ws`) | With no `--listen-addr`, the node drops `/ws` from sc-cli's defaults (plain TCP, same port). An explicit `/ws` is still refused | `default_ws_listen_addresses_become_tcp` (node crate); localnet: the full node n4 starts with default flags |
| **N1-4** `verify-openssl.sh` passed on a differing tree | Every check is fatal; build files are compared to a recorded patch; no extra files allowed; requires both GOODSIG and VALIDSIG; alpine pinned by digest | `silt/openssl/test-verify-openssl.sh`: 7 cases (untouched passes; 6 tamperings fail) |
| **N1-5** release build can't build (git-ignored tree, no Perl) | The signed tarball and its `.asc` are committed; the openssl-src build checks the SHA-256 (pure Rust) and unpacks it. `perl` is added to the repro image | `sha256_vectors`; litep2p built and tested from a `git archive` of the commit on the box |
| **N1-6** (rc12, not N1) one `accept()` error ends networking | Not changed here: it's rc12 code, and rc13 isn't mine. For operators: a per-source connection limit on port 30333 (per /64 for IPv6), a high file limit, and an alert on "Litep2p backend terminated" | none |

### N1-7: slot lock-out behind a shared address (decision)

The fixes for N1-2 cover most of it:
- reserved and boot nodes at literal IPs are exempt from the flood limits;
- refusals are logged as a rate-limited WARN that says "don't put the p2p port behind a proxy".

**Decision:** no further code change. Operators must not put port 30333 behind anything that
collapses source addresses (Docker Desktop, rootless Docker, the userland proxy, a TCP proxy or
load balancer). Ordinary Linux Docker port publishing and host networking keep source
addresses. A sentry link is a reserved peer, so it's exempt. The pre-TLS timeout stays at
multistream's 5 s; since N1-2b a whole inbound PQ handshake is limited to 3 s.

**Operator rule (W7):** a boot or reserved node entry must never be an address that many users
share (a NAT gateway, a VPN exit, a cloud load balancer). An exempt address gets up to 32
unfinished handshakes with no rate limit, so a shared one hands that allowance to everyone
behind it. The node logs every exempt address at startup; check that list.

### N1-8: no revocation of a stolen ML-DSA seed for unpinned peers (decision)

**Decision:** documented, with no binding expiry. The seed file sits in the same directory as
the Ed25519 node key (`secret_ed25519`), so whoever can copy one can almost always copy both.
With the node key, the attacker can impersonate the PeerId whatever the binding says: they can
sign a fresh binding for their own ML-DSA key. An expiry in the binding would only help in the
narrow case where the seed leaks and the node key doesn't. It would cost clock-dependent
checks, which adds to the L-8 skew risk, and a renewal loop.

**Operator rule:** if the network directory may have leaked, make a new node key AND a new seed
(a new PeerId and a new pin), and update pins and bootnode lists. Pinned peers refuse the old key
as soon as they drop the old pin. Post-quantum identities that can be revoked come with N4.

### Known limits after N1-2b (W7, Dec 15; documented, not fixed for launch)

- **N1-2c: one bucket for all handshake starts.** Every inbound handshake start, from any
  prefix, takes a token from one global bucket (200/s). About 20 prefixes at their own limit
  (10/s each) can use all of it, and honest newcomers are then refused until the attack stops.
  The bucket is the CPU limit, so it stays. **Later fix:** fair admission per prefix (a prefix
  can't take more than its share of the global rate). **For launch:** watch boot nodes for the
  "refusing inbound handshakes" warning. If a boot node is attacked, rate-limit new
  connections to port 30333 per source in the firewall. Reserved and boot entries at literal
  IPs are exempt from the bucket, so validators keep their links.
- **3 s handshake timeout and slow links.** A PQ handshake takes several round trips (TCP,
  multistream, TLS 1.3 with ~5.5 KB ML-DSA certificates, yamux). A peer with a round trip of
  about 700 ms or more may not finish within 3 s; 5 s would be safer for such peers. The soak
  runs with 3 s; revisit in a node update with the soak's handshake timings.
- **IPv6 test coverage.** `one_ipv6_slash_48_cannot_fill_the_slot_table` goes through the
  real admission path (`reserve_inbound`) but not real IPv6 sockets: the test container can't
  bind extra IPv6 addresses. The IPv4 lockout tests use real sockets.

### Low findings

- **L-1:** the flood warning is rate-limited (one per 10 s, with a count). The per-link
  "peer link open" line is at INFO and still fires once per link; whether to rate-limit it is
  for W7.
- **L-2:** fixed with N1-2: a refused connection no longer returns `Pending`.
- **L-3, L-4:** apply only to hybrid mode, which the node doesn't use.
- **L-5:** the TLS 1.3 cipher suites are restricted to AES-256-GCM and ChaCha20-Poly1305
  (separate commit).
- **L-6 to L-9:** noted for operators. L-7: `pq-pin` run as root creates a root-owned seed, so
  run it as the node user.

### Build-box results (silt-n1-build, Dec 14)

| Step | Result |
| --- | --- |
| litep2p N1 unit tests (`cargo test --lib silt_pq`) | **67/67** |
| litep2p full lib suite | **367 passed**, 1 ignored (upstream) |
| litep2p integration (`silt_pq_bulk`, `silt_pq`, `silt_pq_global`, `mod`, `substream`) | **179 passed**, 2 ignored (upstream); bulk: 128 MiB each way in 10 s |
| N1-1 regression test **without** the fix | **fails** as expected: link closed after 12,336 bytes |
| node release build (`cargo build --locked --release -p node-subtensor`, JOBS=2, 8 GB) | compiles first time; 148 min cold, 77 min with the runtime wasm |
| node `pqnet` tests (`cargo test --release -p node-subtensor pqnet`) | **6/6** |
| shared pin test vector through `silt-node pq-pin` | **PASS** (`b8b62131…c52d`) |
| `silt/openssl/test-verify-openssl.sh` | **7/7** |

**PQ-only localnet** (`silt/localnet/pqnet/run.sh all`: chain `local`, 3 validators with
finality threshold 3 of 3, plus full nodes that have only the spec): **all 24 checks pass,
2 skipped.**

| Check | Result |
| --- | --- |
| links, every node | 3 PQ peers each; zero Noise links opened |
| spec pins | n4 had no `--pq-peer-pin`; it pinned v1 from `siltPqPeerPins` |
| default flags (N1-3) | n4 ran with no `--listen-addr`: plain TCP, PQ links |
| wire | packet capture on v1: the ClientHello offers only X25519MLKEM768 (`00 0a 00 04 00 02 11 ec`), and the ServerHello chooses it (`00 33 04 64 11 ec 04 60`) |
| start refusals | unpinned reserved node, unpinned bootnode, malformed pin, three pins, `/ws` listen, `--network-backend libp2p`, `--pq-network`: all refused |
| wrong pin | a fresh node whose spec has a wrong pin for v1: `pin_mismatch` 26, no link to v1 |
| restarts | v1, v2, v3 restarted one at a time: finality moved past the mark in 88–92 s each, and each relinked to 2+ PQ peers |
| one validator offline 2 min | finality stopped (3 of 3 needed), resumed when v3 came back, v3 caught up, no conflicting blocks |
| standby | v3 fenced; standby v3b (new node key and PQ key) took seat Three; finality resumed |
| fresh sync from zero | a node with only the spec reached the finalized tip (#195) in 35 s, same hashes |
| bootnode change | a new spec naming v2 as the bootnode: a fresh node joined through it in 35 s |
| PQ key rotation with two pins | v2 switched to a new seed; v1 and v3 (both pins) relinked |
| rollback | SKIPPED. No earlier PQ-only build or rc12 x86-64 binary on the box. A pre-N1 node can't link (litep2p test `pq_only_n1_and_old_libp2p_never_connect`) |

The first run had one false FAIL (`spec-pin-learned`). The node had logged the pin; the
script's `docker logs | grep -q` failed under `pipefail` (SIGPIPE). The script was fixed and the
check rerun: PASS. Logs: `/root/logs` and `silt/localnet/pqnet/state/` on the box, copied to the
coordinator's scratchpad, `n1-box-logs/`.
