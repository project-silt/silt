# Join through a quantum-authenticated bootnode

A bootnode is a first node a newcomer can contact to download blocks. This gateway lets anyone connect without first obtaining a client certificate or asking to join a list. The operator proves its identity with an ML-DSA-65 certificate. TLS 1.3 with X25519MLKEM768 protects the connection. Inside it, Silt still uses the Polkadot SDK peer protocol, checks the expected native peer ID, and verifies blocks as it syncs.

## What the operator publishes

Distribute the node and raw chain spec together with the genesis hash, bootnode endpoint, expected DNS name, **public** trust-anchor certificate and native peer ID. An operator joining after the handoff also needs the network's authenticated first-election anchor. Include these public bootstrap settings in the signed release bundle or authenticate them separately. Verify the release signing key through an independent channel. [Release verification](RELEASE-MANIFEST.md) · [Joining after the handoff](SEPARATE-HOSTS.md)

On the seed host, bind the Silt node's native listener to `/ip4/127.0.0.1/tcp/30333`. Keep the node's RPC listener private. Start a separate HAProxy instance in the same network namespace with the listener configuration below. Replace `@LISTEN_IP@` with the seed's interface address. Make the public TLS **30334** port reachable. Use a dedicated trusted ML-DSA CA and an ML-DSA-65 leaf with the advertised DNS name and server authentication usage. The gateway reads the leaf certificate and private key from a protected `/link/identity.pem`. Keep the CA private key offline. A new client needs only the public CA certificate.

The seed accepts new native peers. Its public listener has a finite connection limit. Capacity, traffic filtering at the public edge and redundancy across independent bootnodes still need deployment testing. A single seed going offline stops discovery through that seed. [Seed listener configuration](public-bootnode-listen.cfg.in)

## How a newcomer connects

1. Verify the release and bootstrap settings. Copy the verified public CA certificate to `/link/bootnode-ca.pem`.
2. Run the dialer configuration below alongside the local Silt node. Replace `@REMOTE_IP@` with the verified seed address and `@BOOTNODE_NAME@` with the certificate's DNS name. The dialer requires a valid certificate for that name and the specified hybrid key exchange. It exposes only a local listener at `127.0.0.1:30335`. [Dialer configuration](public-bootnode-dial.cfg.in)
3. Start the node with the verified chain spec. For a connection restricted to this route, add `--reserved-only --no-mdns --listen-addr /ip4/127.0.0.1/tcp/30333 --reserved-nodes /ip4/127.0.0.1/tcp/30335/p2p/EXPECTED_PEER_ID`, substituting the verified peer ID. Keep both processes in the same network namespace.
4. Check the genesis hash, peer ID and sync progress. During NPoS, compare a finalized block hash with a separately operated observer. To add redundancy in restricted mode, configure another verified gateway, give its dialer a separate local port, and add that peer to the node's reserved addresses.

This secures the link to the selected seed. Any ordinary libp2p connections made outside a gateway still use classical authentication and encryption. The enrolled-peer configuration is available for operators who need mutual authentication. [Transport options](TRANSPORT-SECURITY.md)

## Local verification

Two fresh v32 nodes ran on isolated Docker bridges. The seed had no enrolled client list. A follower with only the public CA and peer ID downloaded four blocks. While the follower's gateway was stopped, the seed mined through block 8 and the follower stayed at block 4. It synced to the same block 8 after reconnecting. The TLS checks rejected an untrusted CA, a certificate with the wrong hostname and a classical-only key exchange. The native port was unreachable from the other container. [Recorded results](../../substrate/localnet/verified-sdk-v32-public-bootstrap.json)

The rehearsal uses Docker, a local v32 operator image, the HAProxy transport image and a host OpenSSL build with ML-DSA support. Run it from the chain checkout. It generates temporary keys and removes its nodes, volumes and bridges when it finishes.

```sh
PYTHONPATH=substrate/clients python3 substrate/localnet/sdk_public_bootstrap.py --output /tmp/silt-public-bootstrap.json
```
