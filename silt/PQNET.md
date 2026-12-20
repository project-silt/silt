# Silt v2: post-quantum networking and RPC (A12), plan

> **Superseded.** This was the plan. The launch node ships the post-quantum transport; see `silt/PQNET-N1.md` on the `node-launch` branch. `/pq-rpc` was retired.

Status: **plan only** (Dec 10, 2026). Nothing here is built on `silt/npos`. Local only.

## 1. Where things are

**Silt v2 today (this branch):** blocks, finality votes and accounts are post-quantum
(ML-DSA-65). The network transport is not:
- `sc-network` and `litep2p` / `libp2p` from the polkadot-sdk fork (rev `cacb4310`); the
  handshake is Noise with X25519 and the node identity is ed25519 (PHASE3.md: "libp2p node
  identity stays ed25519");
- `node/src/service.rs` picks the backend with `--network-backend`;
- RPC is plain WebSocket/HTTP on 9944.
A quantum attacker who records traffic today could later read it (gossip and RPC content is
mostly public anyway) and could impersonate a node identity, which matters for the reserved
links between a validator and its sentries.

**Silt v1 (Lee's main repo, read only), two layers:**
1. **In the node:** forks of `litep2p 0.17.0` and `sc-network 0.62.0`
   (`substrate/sdk-node/vendor/`, see `vendor/UPSTREAM.md`). `src/silt_tls.rs` replaces Noise
   with TLS 1.3, `X25519MLKEM768` key exchange and `mldsa65` signatures (OpenSSL 0.10.82,
   vendored). The peer ID is derived from a self-signed ML-DSA-65 certificate
   (`peer-ml-dsa-65.seed`). Hooks: `transport/tcp/connection.rs` (handshake), `lib.rs`,
   `transport/manager/mod.rs`, `protocol/libp2p/identify.rs` (local peer ID),
   `sc-network …/litep2p/mod.rs` (`initialize`). Classical peers are refused
   (`substrate/localnet/verified-native-pq-discovery.json`).
2. **Sidecars (mainnet deployment):** HAProxy roles rendered by
   `packages/mainnet/pq_transport.py` (TLS 1.3 only, `X25519MLKEM768`, `mldsa65`; enrolled
   ML-DSA-65 certificates for validator, relay and tunnel links), started by
   `packages/mainnet/start-tls-gateway.py`. RPC goes through `silt-pq-origin` /
   `silt-pq-bridge` (Go, `tools/silt-wallet/transport/`): an inner TLS 1.3 session with
   `X25519MLKEM768` and a pinned ML-DSA-65 leaf, carried over `wss://…/pq-rpc`. The wallet
   (WebAssembly) and the CLI (`SILT_RPC_CERT`) use it.

**Warning:** in the v1 checkout, `packages/mainnet/`, `substrate/sdk-node/vendor/` and
`substrate/sdk-node/peer-tls/` are **untracked**. Lee should commit or back them up before
anything is ported from them.

## 2. Plan

### Step 1, for Dec 19: v1 sidecars in front of v2 (no Rust change)

- **Peers:** each v2 node listens only on loopback (`--listen-addr /ip4/127.0.0.1/tcp/30333`),
  with `--reserved-only`, `--no-mdns`, no public address, and reserved peers pointed at local
  dial ports of the HAProxy roles (`peer-origin` for the public bootnode, `validator-listen` /
  `validator-dial` and `enrolled-peer-*` for the validator and its sentries).
- **RPC:** `silt-pq-origin` and `silt-pq-bridge` and the HTTPS carrier unchanged, pointed at
  the v2 node's 9944. Update the method allow list (`origin/private_rpc.go`) for v2: the
  staking, session and order-book calls and the new metadata; drop the methods v2
  removed.
- **What changes for users:** the genesis hash and the bootnode peer IDs. Certificates and
  wallet pins stay the same.
- **Limits, stated in the docs:** inside the tunnel the link is still Noise/ed25519; peer
  identity rests on the gateway's certificate pins; reserved-peer lists are managed by hand.
  Kademlia must not learn or dial public addresses (loopback-only listening plus
  `--reserved-only` prevents that; test it).

Tests (local, Docker, ≤ 3 GB): a v2 validator and two followers connected only through the
gateways; a stock node with Noise must fail to connect; the wallet and siltcli over
`/pq-rpc` submit a transfer and a `bond`; capture traffic on the bridge network and confirm
the TLS group is `X25519MLKEM768`.

Effort: about 1 day once the sidecar code is in git. **Decision point Dec 12** (master plan):
if step 1 can't be tested by then, v2 launches with the v1 gateways for RPC only and the risk
goes into the docs.

### Step 2, after launch (January): post-quantum transport inside the node

- Port `silt_tls.rs` and its five hook points to the litep2p and sc-network versions v2
  actually builds (check `Cargo.lock`: `litep2p 0.9.5`, `sc-network 0.51.1`; the manifest pins
  `litep2p 0.7.0`, so fix that mismatch first). v1 patched 0.17 / 0.62, so the internals
  differ and the patch needs rework.
- Force the litep2p backend (`--network-backend litep2p`) and disable WebRTC and WebSocket
  transports, as v1 does.
- Peer IDs change from ed25519 (`12D3…`) to ML-DSA-65 (`Qm…`): bootnodes, reserved peers,
  `key inspect-node-key` and tooling change. Check identify and Kademlia with the larger keys.
- OpenSSL (vendored) becomes part of the reproducible release build.
- Ship it as a node release (no runtime change). Nodes upgrade before a set date; after it,
  classical peers are refused. Keep the sidecars for RPC.

Tests: the six-node multi-validator run (January) with the PQ transport; mixed old and new
nodes before the cut-over date; refusal of classical peers after it.

### Step 3, later: PQ RPC without the Go bridge

Optional. A TLS 1.3 listener with `X25519MLKEM768` inside the node's RPC server, once the
OpenSSL dependency from step 2 is in. Until then the Go transport stays.

## 3. Credit

The v1 transport uses OpenSSL 3.5 (ML-KEM, ML-DSA), HAProxy, and forks of Parity's `litep2p`
and `sc-network`, under their upstream licences.

## Bootnode and reserved-peer addresses: DNS (Dec 10)

**DNS names work** in `--bootnodes`, `--reserved-nodes` and the chain spec's `bootNodes`, on both network backends. Use `/dns4/<name>/tcp/30333/p2p/<peer id>`. The node resolves names through the host's own DNS configuration (`/etc/resolv.conf` and `/etc/hosts`). That covers public names, private and internal names, and Docker container names on a user-defined network.

**Why this needed a fix:** litep2p 0.9.5 (the default backend) always asked Google Public DNS. In practice that meant:
- private names, `/etc/hosts` entries and Docker names never resolved (W6 hit this in A13 and had to use fixed IPs);
- public names worked only while the host could reach 8.8.8.8, a hidden dependency for mainnet operators behind a firewall.

Silt now carries a one-function patch (`vendor/litep2p/SILT.md`). The fix needs a node built from `silt/npos` after Dec 10; the A13 binaries in `silt-a13-bin-*` predate it.

**Fallbacks**, if a name still doesn't resolve on an older binary:
- use `/ip4/<address>/…`; or
- start the node with `--network-backend libp2p`, which always used the system resolver.

On Docker, container names resolve only on a user-defined network, not on the default `bridge` network.
