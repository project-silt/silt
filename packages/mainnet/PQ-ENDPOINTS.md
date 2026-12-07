# Run the authenticated public network

This launch profile gives the wallet an authenticated RPC origin, gives joining nodes an authenticated bootnode, and mutually authenticates the home operator and public relay. TLS 1.3 uses X25519MLKEM768 key exchange and ML-DSA-65 signatures. The relay forwards the inner RPC and peer TLS streams all the way to the home node. Nodes continue to check the expected native peer ID, genesis, blocks and election anchor.

## Establish the endpoint identities

Generate a separate ML-DSA-65 identity **on the machine holding each role**. Use distinct identities for RPC, bootnode, relay, outbound tunnel client and each enrolled validator. The following creates a self-signed endpoint certificate in a new private directory. Choose the DNS name published for that service, or a unique enrollment name for a client. Use `serverAuth` for servers, `clientAuth` for the tunnel client and `serverAuth,clientAuth` for a validator that both accepts and dials.

```sh
(
set -eu
umask 077
mkdir -m 700 "$NEW_IDENTITY_DIR"
cd "$NEW_IDENTITY_DIR"
openssl req -x509 -newkey ML-DSA-65 -noenc -days 90 \
  -subj "/CN=$CERT_NAME" -addext "subjectAltName=DNS:$CERT_NAME" \
  -addext 'basicConstraints=critical,CA:FALSE' -addext 'keyUsage=critical,digitalSignature' \
  -addext "extendedKeyUsage=$CERT_USAGE" -keyout identity.key -out public.pem
cat public.pem identity.key > identity.pem
)
```

Publish the RPC and bootnode **public.pem** files, endpoint names and ports, native peer ID and genesis inside the ML-DSA-signed release inventory. Verify the release using the independently obtained release-key fingerprint. Clients copy the exact peer certificate into their role directory as `remote.pem`. Keep `identity.pem` and `identity.key` private. The relay enrolls only the tunnel client's public certificate, and the tunnel client pins only the relay certificate. A validator listener can enroll multiple individual validator certificates in its remote.pem. Use leaf certificates as pins throughout this profile. Before expiry or key rotation, distribute the replacement public certificate over the same authenticated channel, update the pins and restart the affected gateways. Close the old sessions when retiring a credential. [Release verification](../silt-testnet/RELEASE-MANIFEST.md)

## Start the gateways

Use HAProxy linked with OpenSSL supporting ML-DSA TLS signatures and X25519MLKEM768. Generate each role's config, then check and run it. `-C` selects the directory containing that role's credentials. Use absolute paths for the config and credential directory. Run each long-lived process under the host's service supervisor. A failed bind, certificate check or DNS lookup needs operator attention.

```sh
python3 packages/mainnet/pq_transport.py tunnel --host "$VERIFIED_RELAY_DNS" > "$ROLE_DIR/gateway.cfg"
haproxy -C "$ROLE_DIR" -c -f "$ROLE_DIR/gateway.cfg"
haproxy -C "$ROLE_DIR" -db -f "$ROLE_DIR/gateway.cfg"
```

Use the same render/check/run sequence with these role arguments:

| Role arguments | Placement and connections |
| --- | --- |
| `peer-origin` | Same namespace. Creates `/run/silt-link/peer.sock`, serves the bootnode credential and forwards to the native node on loopback port 30333. |
| `relay` | Public relay's host namespace. Listens on 30443, requires the enrolled client certificate, and forwards to SSH on 127.0.0.1:22. |
| `tunnel --host RELAY_DNS_NAME` | Origin's **outbound** container named `silt-pq-tunnel`. Checks the relay certificate and presents the origin credential. Listens internally on 127.0.0.1:12222. |
| `peer --host boot.siltnetwork.org` | Joining node's namespace. The node dials 127.0.0.1:30335. The gateway checks the bootnode certificate on public port 30333. Public newcomers need only the published certificate. |
| `validator-listen` and `validator-dial --host VALIDATOR_DNS_NAME --local-port PORT` | Use on enrolled validator paths for two-way authentication. Port 30334 accepts enrolled TLS clients. Give each dialer a distinct loopback port and the remote endpoint's certificate. Point the native reserved peer entry at that port and expected peer ID. |

For a containerized role, mount only its own role directory at `/link:ro` and run `haproxy -C /link -db -f /link/gateway.cfg`. For the two origin roles, also mount the existing `silt-mainnet-link` socket volume at `/run/silt-link` and share the observer's isolated network namespace. Do not start the ACME ingress or the ordinary native peer bridge on these sockets. They belong to the strict gateways.

On a **fresh dedicated relay**, run `bash install-public-relay.sh --pq tunnel.pub relay-public.cfg` from the mainnet package. This restricts the forwarding credential to connections sourced from loopback by the authenticated TLS server. Run the `relay` gateway above and permit public TCP 443, 30333 and 30443. The SSH reverse-forward listeners stay on loopback. Administrative SSH has its own credentials. For a relay with fully protected remote administration, verify out-of-band console access first and restrict administrative SSH to a separately authenticated management path. When migrating a running relay, first drain the old forwarding session, replace the managed authorized key entry with the loopback-restricted form, and verify it against the strict installer before serving. Replacing a running listener interrupts clients. [Relay setup](PUBLIC-ENDPOINTS.md)

On the Mac, the tunnel gateway can run as follows. Set `TRANSPORT_IMAGE` to the verified immutable ID of the HAProxy image. Use a dedicated directory for its relay pin, its outbound identity, and its rendered config. After starting it, run the persistent SSH launcher in strict mode. It shares the tunnel gateway's namespace and keeps the original independent SSH host pin.

```sh
docker run -d --pull never --name silt-pq-tunnel --restart unless-stopped \
  --user "$(id -u):$(id -g)" --read-only --cap-drop ALL --security-opt no-new-privileges \
  -v "$TUNNEL_ROLE_DIR:/link:ro" "$TRANSPORT_IMAGE" haproxy -C /link -db -f /link/gateway.cfg
bash packages/mainnet/start-relay-client.sh --pq "$VERIFIED_RELAY_HOST" "$SILT_TUNNEL_KEY" "$VERIFIED_KNOWN_HOSTS"
```

## Connect wallets and nodes

The public wallet embeds its TLS client. Use the release-pinned `SILT_MAINNET_RPC`, `SILT_MAINNET_RPC_CERT` and `SILT_MAINNET_GENESIS` to build the extension. Certificate rotation requires a new signed wallet distribution. The CLI reads the released public leaf from `SILT_RPC_CERT`. The browser’s ordinary HTTPS certificate carries the records for the independently authenticated wallet TLS session.

Run the `https` carrier and `ingress` as in the relay guide. Use a verified operator image containing `silt-pq-origin` and `silt-pq-bridge`. Place the public RPC certificate and its private key, in PEM order, in `identity.pem` in the origin’s private `silt-mainnet-rpc-identity` volume. Go 1.27 requires the private key in seed-only PKCS#8 encoding. On the origin machine, use `openssl pkey -in identity.key -provparam ml-dsa.output_formats=seed-only` to append the encoded key directly to the protected identity file. Keep the `silt-mainnet-tls` volume for the separate browser-facing HTTPS credential.

```sh
python3 packages/mainnet/start-tls-gateway.py rpc-origin --observer "$OBSERVER" --rpc-image "$VERIFIED_OPERATOR_IMAGE_ID"
python3 packages/mainnet/start-tls-gateway.py wallet-bridge --extension-id "$PUBLISHED_EXTENSION_ID" --rpc-image "$VERIFIED_OPERATOR_IMAGE_ID"
```

The bridge accepts the distributed extension ID and native clients without a browser Origin header. The carrier serves WebSocket upgrades at `/pq-rpc`. The previous direct-HTTP explorer, history and subscription routes require separate migration before replacing a shared ingress.

For a fresh joining node, use the verified raw chain spec and these network options:

```sh
--no-mdns --reserved-only --listen-addr /ip4/127.0.0.1/tcp/30333 \
  --reserved-nodes /ip4/127.0.0.1/tcp/30335/p2p/VERIFIED_BOOTNODE_PEER_ID
```

Keep the home bootnode's native listener on loopback in its isolated namespace. For each enrolled validator use the verified ID in its reserved list, and route its outbound connection through the matching validator dialer. Only the TLS listener is publicly reachable. Additional peers need an authenticated gateway and a verified peer ID. Native automatic discovery does not acquire PQ authentication from the first bootstrap connection. During staking also supply the verified election anchor. Third-party websites or explorers connecting directly to the strict RPC listener need a TLS client that supports its certificate and trusts the published pin.

## Rehearse before opening

Use `python3 substrate/localnet/sdk_embedded_rpc.py --image "$VERIFIED_OPERATOR_IMAGE_ID"` to exercise the packaged browser wallet, CLI transport and disposable endpoint identities against that node build. Go 1.27.4, Chromium rehearsal images, OpenSSL with ML-DSA support and the wallet build dependencies are required. Alternatively `SILT_PQ_TOOLS` can point to matching Linux binaries built with `transport/build-native.sh`.

A separate v36 rehearsal checked the packaged browser and native client, unrelated endpoint pins, refusal of classical-only key exchange and authentication, zero application bytes delivered to the rejected origins, and recovery after an origin restart. [Embedded RPC verification](../../substrate/localnet/verified-embedded-pq-rpc.json)

The earlier connector-based rehearsal tested block 4 sync, enrolled validators, downgrade rejection and relay restart. [Earlier network rehearsal](../../substrate/localnet/verified-pq-public-network.json)

## Enrolled peers with isolated node processes

The `enrolled-peer-origin` role listens on the origin's private peer socket. It requires an enrolled ML-DSA client certificate before forwarding a stream to the native node. The remote `enrolled-peer-dial` role checks the origin's certificate and DNS name and presents its own enrolled identity. It exposes a private Unix socket to the `node-peer-dial` role, which runs in the joining node's loopback-only namespace. These roles let the actual node remain isolated even when the SDK learns other addresses. Give each remote its own socket volume, expected native peer ID and local port. The operator controls enrollment for this route.

The local two-node test routes native sync through the reverse SSH relay inside mutually authenticated PQ TLS and verifies a block on the other node. Both the relay and peer TLS listeners reject unenrolled clients, classical-only negotiation and wrong server identities. The rehearsal also disconnects the relay and requires the native peer to reconnect. Supply the raw spec from the lifecycle rehearsal to test the same genesis. [Verifier](../../substrate/localnet/sdk_pq_enrolled_sync.py)
