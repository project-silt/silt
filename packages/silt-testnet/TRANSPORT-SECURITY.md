# Securing the connections between Silt nodes and wallets

New Silt accounts and validator checkpoint keys use ML-DSA-65. A signed transfer authorizes spending. A signed checkpoint helps nodes agree which block is final. The connections that carry those messages have their own keys and security properties. [Silt accounts](../../docs/browser-wallet.md) · [ML-DSA standard](https://csrc.nist.gov/pubs/fips/204/final)

| Connection | What an operator can verify |
| --- | --- |
| Native node discovery and peering | The SDK uses an Ed25519 peer identity and the libp2p Noise handshake. These are classical. A peer key identifies a node. It gives its holder no right to spend from a wallet or finalize blocks. |
| Private connection between enrolled peers | The tested gateway requires TLS 1.3 with hybrid X25519 + ML-KEM-768 key exchange and ML-DSA-65 authentication at both ends. The nodes still verify peer IDs, blocks and checkpoints. |
| Wallet to HTTPS RPC | An operator can test that the server offers hybrid key exchange, validates its certificate and reports the expected genesis. The certificate can still use a classical signature. The optional strict check also requires ML-DSA-65 authentication. Browser support and the certificate accepted by the user's browser must be tested on the actual deployed endpoint. |

## Before a public launch

The chain publishes balances, transactions and order books. Data intended to stay confidential belongs off-chain. A signature authenticates a transaction or a block. Encryption protects the connection carrying it.

- Authenticate the genesis, node binary, runtime and wallet download independently of the download server. The release kit currently provides checksums. Verify a signed manifest against a release key obtained independently, and rehearse recovery of that signing key. On-chain steward approvals cover runtime upgrades after launch.
- Test the actual wallet-to-RPC endpoint and each deployed browser. Check both the negotiated key exchange and the certificate trust chain. For validator links, the private enrolled-peer gateway has a local rehearsal. Open peer discovery still depends on libp2p's classical identity and handshake.
- Subnet operators own their worker authentication and private job channels. The optional timed-grade mode encrypts unpublished scores to a drand beacon using classical pairing-based cryptography. For grades that must stay private until publication, validators can use Silt's salted manual commit/reveal and keep the salt and scores private until reveal. [Grade delivery](../../substrate/clients/TIMED-GRADES.md)

## Check a wallet endpoint

Use a Node.js build whose OpenSSL supports X25519MLKEM768. Set the expected genesis from an independently authenticated launch announcement. The probe reads the genesis over a single verified TLS connection. An RPC operator can still give a wallet incorrect balances. For independent verification, connect the wallet to a node you operate.

```sh
node packages/silt-testnet/check_rpc_transport.mjs --endpoint "$SILT_RPC_HTTPS" --genesis "$SILT_GENESIS"
```

For a private deployment with an ML-DSA-65 root and server certificate, add `--ca "$SILT_PUBLIC_CA_PEM" --require-pq-authentication`. Supply only the public CA certificate. A local test exercised both authentication modes against a real Silt node and rejected a classical-only key exchange, a classical certificate in strict mode, an untrusted CA and a different genesis. [RPC test results](../../substrate/localnet/verified-sdk-v30-rpc-transport.json) · [Node TLS options](https://nodejs.org/api/tls.html)

## Connect two enrolled peers privately

Bind the native listener to loopback. Configure the node with `--reserved-only` and the expected remote peer ID through the local gateway. Expose only the mutually authenticated gateway port to the other operator. Each direction gets its own remote address, expected DNS name and trusted certificate authority. The test uses a different CA per peer so that trusting one peer does not enroll another. In production, issue individual credentials, keep CA private keys offline, and remove a compromised trust entry and close existing sessions before reconnecting. Public discovery still uses the native connection.

The following commands run an isolated two-peer rehearsal from the repository root using the v30 image already built locally. The test credentials are temporary. The test stops one gateway, observes the follower staying at block 4, restores the connection and checks both nodes agree on block 8.

```sh
docker build -t silt-test:transport -f packages/silt-testnet/docker/TransportLab.Dockerfile packages/silt-testnet/docker
python3 substrate/localnet/sdk_private_peer_tls.py --output /tmp/silt-private-peers.json
```

[Gateway configuration](private-peer-tls.cfg.in) · [Peer sync results](../../substrate/localnet/verified-sdk-v30-private-peer-tls.json) · [libp2p Noise specification](https://github.com/libp2p/specs/blob/master/noise/README.md)

## Measure finalized block times

Three seconds is Silt’s target. A wallet observes a finalized block after the validators exchange their signatures and a node receives the proof. These local v30 samples measured 24 consecutive finalized arrivals per condition. Each condition finished with agreement between all validators and an observer. The added delay applied to outgoing validator interfaces in Docker.

| Elected validators | Average with no added delay | Average with 40 ms added | 95th percentile with delay |
| --- | ---: | ---: | ---: |
| 4 | 3.32 s | 3.84 s | 4.04 s |
| 7 | 3.38 s | 4.14 s | 4.56 s |

The median finalized proof occupied 36,969 bytes with four seats and 63,294 bytes with seven. A four-seat v31 run on the same host averaged 3.33 seconds without added delay and 3.81 seconds with it. [v31 observations](../../substrate/localnet/verified-sdk-v31-four-seat-timing.json) These samples cover one computer, short runs and light traffic. Cross-host performance, loss, route changes and sustained user traffic need field measurements. [Four-seat observations](../../substrate/localnet/verified-sdk-v30-four-seat-timing.json) · [Seven-seat observations](../../substrate/localnet/verified-sdk-v30-seven-seat-timing.json)

The timing runner also tracks when the first observer sees each hash as its best block and as its finalized block. In a four-seat v31 run, all 48 sampled blocks appeared in both views within polling uncertainty. A Silt validator can work on a candidate before the public RPC exposes it. An observer measures when the result reaches that node. Measuring proposal preparation or either voting phase requires timestamps inside the validator. [Best and finalized head observations](../../substrate/localnet/verified-sdk-v31-best-finality.json)

To collect comparable measurements after NPoS begins on authorized separate hosts, use reachable observer RPC endpoints with access to the sampled proofs. The first endpoint supplies arrival times. All endpoints must agree on each sampled hash. Run from additional observation sites to compare when finality arrives there.

```sh
python3 substrate/localnet/sdk_finality_timing.py --samples 100 --output /tmp/silt-finality.json observe --rpc "$SILT_OBSERVER_A" --rpc "$SILT_OBSERVER_B" --genesis "$SILT_GENESIS"
```
