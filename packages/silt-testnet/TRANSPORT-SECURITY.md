# Securing the connections between Silt nodes and wallets

New Silt accounts and validator checkpoint keys use ML-DSA-65. A signed transfer authorizes spending. A signed checkpoint helps nodes agree which block is final. The connections that carry those messages have their own keys and security properties. [Silt accounts](../../docs/browser-wallet.md) · [ML-DSA standard](https://csrc.nist.gov/pubs/fips/204/final)

| Connection | What an operator can verify |
| --- | --- |
| Native node discovery and peering | The SDK uses an Ed25519 peer identity and the libp2p Noise handshake. These are classical. A peer key identifies a node. It gives its holder no right to spend from a wallet or finalize blocks. |
| Public bootstrap through a designated gateway | A new node can dial a published bootnode with a hybrid key exchange and an ML-DSA-65 server identity. The launcher pins the bootnode trust material. Native peer discovery remains classical. [Public bootstrap setup and limits](PUBLIC-BOOTSTRAP.md) |
| Private connection between enrolled peers | The tested gateway requires TLS 1.3 with hybrid X25519 + ML-KEM-768 key exchange and ML-DSA-65 authentication at both ends. The nodes still verify peer IDs, blocks and checkpoints. |
| Wallet to HTTPS RPC | The gateway can require hybrid X25519 + ML-KEM-768. The browser still verifies the server's certificate. The Silt Wallet public profile pins an HTTPS endpoint and genesis at build time. A disposable Linux Chromium installation verified the full connection using a private test CA. |

## Before a public launch

The chain publishes balances, transactions and order books. Data intended to stay confidential belongs off-chain. A signature authenticates a transaction or a block. Encryption protects the connection carrying it.

- Authenticate the genesis, node binary, runtime and wallet download independently of the download server. Check the release manifest against a signing-key fingerprint obtained independently, then verify the files before running them. Rehearse recovery of the signing key. On-chain steward approvals cover runtime upgrades after launch. [Signed release manifest](RELEASE-MANIFEST.md)
- Test the actual wallet-to-RPC endpoint and each deployed browser. Check both the negotiated key exchange and the certificate trust chain. For validator links, the private enrolled-peer gateway has a local rehearsal. Open peer discovery still depends on libp2p's classical identity and handshake.
- Subnet operators own their worker authentication and private job channels. The optional timed-grade mode encrypts unpublished scores to a drand beacon using classical pairing-based cryptography. For grades that must stay private until publication, validators can use Silt's salted manual commit/reveal and keep the salt and scores private until reveal. [Grade delivery](../../substrate/clients/TIMED-GRADES.md)

## Check a wallet endpoint

Use a Node.js build whose OpenSSL supports X25519MLKEM768. Set the expected genesis from an independently authenticated launch announcement. The probe reads the genesis over a single verified TLS connection. An RPC operator can still give a wallet incorrect balances. For independent verification, connect the wallet to a node you operate.

```sh
node packages/silt-testnet/check_rpc_transport.mjs --endpoint "$SILT_RPC_HTTPS" --genesis "$SILT_GENESIS"
```

For a private deployment with an ML-DSA-65 root and server certificate, add `--ca "$SILT_PUBLIC_CA_PEM" --require-pq-authentication`. Supply only the public CA certificate. A local test exercised both authentication modes against a real Silt node and rejected a classical-only key exchange, a classical certificate in strict mode, an untrusted CA and a different genesis. [RPC test results](../../substrate/localnet/verified-sdk-v30-rpc-transport.json) · [Node TLS options](https://nodejs.org/api/tls.html)

### Serve and check the actual browser wallet

Run the gateway in the observer's network namespace and bind its RPC listener to loopback with `--rpc-methods safe`. Give the wallet its operator-approved origin in the node’s CORS configuration. In the HAProxy template set `@LISTEN@` to the listener IP and `@RPC_HOST@` to the public DNS name. Supply the hostname's certificate chain and private key to HAProxy as `/link/identity.pem`. The template accepts the configured HTTP host and forwards it to the loopback RPC. TLS 1.3 and the single allowed X25519MLKEM768 group ensure a classical-only client fails the handshake. Use an HAProxy/OpenSSL build supporting this group and validate the filled config with `haproxy -c -f CONFIG` before serving traffic. [Gateway template](wallet-rpc-tls.cfg.in)

Set `SILT_TESTNET_RPC` and `SILT_TESTNET_GENESIS` to the endpoint and authenticated genesis when building the public wallet profile. The ordinary localnet extension has loopback permissions only. From the chain checkout, run the following with the wallet dependencies installed. Set `SILT_CHROMIUM` to the Chrome or Brave executable and `SILT_EXTENSION` to the compiled public profile directory. Use a browser build that supports unpacked extensions. [Wallet build](../../tools/silt-wallet/SILT.md)

```sh
node packages/silt-testnet/check_browser_rpc.mjs --browser "$SILT_CHROMIUM" \
  --endpoint "$SILT_TESTNET_RPC" --genesis "$SILT_TESTNET_GENESIS" --extension "$SILT_EXTENSION"
```

This opens a new temporary browser profile, creates an unfunded wallet, selects the compiled **Public testnet** preset, and checks the endpoint and genesis saved by the dashboard. It verifies the manifest's host permissions and `connect-src` policy. It reads the negotiated TLS group from Chromium’s network diagnostics. The browser uses its normal certificate verification throughout. Omit `--extension` to test only the current wallet network module, or use `--wallet-root DIR` when the wallet checkout lives elsewhere. [Browser probe](check_browser_rpc.mjs)

On the local v32 rehearsal, the installed extension selected the pinned genesis. All observed wallet responses negotiated TLS 1.3 with X25519MLKEM768. The temporary server certificate was ECDSA. Its authentication therefore remains classical, while the session has hybrid key exchange. The tests also rejected an untrusted CA, a wrong hostname, a mismatched genesis, a classical-only endpoint under the operator's acceptance check, and a classical-only client at the hybrid listener. Repeat the installed-wallet check against the actual public certificate, DNS and deployed build. [Chromium and gateway receipt](../../substrate/localnet/verified-sdk-v32-browser-rpc-transport.json)

### Repeat the isolated browser rehearsal

The following commands assume the local v32 operator image and wallet checkout with its dependencies installed. The first run obtains the disposable genesis from the real node. To repeat the installed-wallet test, build the wallet in a separate checkout with `SILT_TESTNET_RPC=https://rpc.silt.test` and `SILT_TESTNET_GENESIS` equal to the first result's `accepted.genesis`, then rerun the Python command with `--extension PATH_TO_THAT_BUILD`. The private CA is trusted only inside the disposable browser container. DNS and the observer stay inside the internal Docker network.

```sh
docker build -t silt-test:browser-rpc-v32 -f packages/silt-testnet/docker/BrowserTransportLab.Dockerfile packages/silt-testnet/docker
docker build -t silt-test:transport -f packages/silt-testnet/docker/TransportLab.Dockerfile packages/silt-testnet/docker
python3 substrate/localnet/sdk_browser_rpc_transport.py --output /tmp/silt-browser-rpc.json
```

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
