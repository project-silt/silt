# Public Silt endpoints with a private home miner

**From launch day, this v1 relay moves to `v1-rpc.siltnetwork.org`.** Wherever this page says `rpc.siltnetwork.org`, the v1 chain uses `v1-rpc.siltnetwork.org` from launch day until it ends at block 400,000, and `rpc.siltnetwork.org` serves Silt v2. The v1 certificate and CORS origin follow the new hostname.

The following addresses are proposed for launch. The public relay forwards connections. The Mac holds the archival chain database and runs the miner. A relay needs no Silt binary, spending key, upgrade key or validator key.

| Public address | Where it goes |
| --- | --- |
| `https://rpc.siltnetwork.org/` | Browser wallet requests, including signed transactions |
| `wss://rpc.siltnetwork.org/ws` | Live block subscriptions for Polkadot.js Apps |
| `/dns4/boot.siltnetwork.org/tcp/30333/p2p/PEER_ID` | Native node syncing and block announcements. Use the peer ID of the node serving this port. |
| `https://siltapp.io/` | Siltapp’s static web host |

For a launch requiring post-quantum endpoint authentication, follow the [strict RPC, relay and peer setup](PQ-ENDPOINTS.md). It uses the same public forwarding ports with authenticated TLS at the home origin. The ACME and native peer setup below serves the browser-compatible profile.

## Set up the relay

1. Assign the public server a stable address. Point the `rpc` and `boot` DNS A records at that server. The sample listens on IPv4. Publish IPv6 records only after configuring equivalent IPv6 listeners on the relay and testing them. Point Siltapp at its web host. The `.com` name can redirect to the `.org` site. Keep residential addresses out of all DNS records, chain specifications and public peer advertisements.
2. On the public server run HAProxy with [relay-public.cfg](relay-public.cfg). It accepts the TLS and native peer connections and forwards their bytes to two SSH listeners on loopback. Permit inbound TCP 443 and 30333 and authorized SSH access. Keep ports 9944, 13033 and 18443 private. No home router port forwards are needed.
3. Create a dedicated SSH tunnel account. Pin the public server’s SSH host key after verifying its fingerprint in the cloud console. Give the account a dedicated tunnel credential, no interactive sessions (`MaxSessions 0`), remote forwarding only, and `PermitListen 127.0.0.1:13033 127.0.0.1:18443`. Keep `GatewayPorts no`. Verify the effective SSH policy for that account before reloading the service.

On a dedicated Ubuntu Droplet, the [relay installer](install-public-relay.sh) performs the service and SSH setup in steps 2 and 3. Copy it, `relay-public.cfg`, and the dedicated tunnel **public** key to a root-owned staging directory. From there run the following as root. Use the tunnel account named `silt-tunnel` for the Mac’s forwarding session. The administrator keeps a separate login.

```sh
bash install-public-relay.sh tunnel.pub relay-public.cfg
systemctl status silt-relay.service --no-pager
```

The installer accepts a repeat run with the same key and configuration. It checks the administrator's effective SSH settings before reloading SSH. Configure DNS and any cloud firewall in the hosting control panel. The two public listeners begin forwarding useful traffic once the Mac connects and the corresponding services are available.

## Set up the Mac

1. Run the archival node with Docker `--network none`, its existing persistent data mounts, **no published ports**, and `--listen-addr /ip4/127.0.0.1/tcp/30333 --public-addr /dns4/boot.siltnetwork.org/tcp/30333 --no-mdns --no-telemetry --rpc-methods safe`. A node admitting new miners must accept incoming peers. Keep its native TCP listener available through the relay. Drop `--reserved-only` on this public-facing peer. The namespace has only loopback. It has no IPv4 or IPv6 route to public peers. The node can also mine using its public payout address. Run the operator CLI in the node’s network namespace to use its loopback RPC.
2. Start the TLS ingress and certificate manager using the procedure below. The ingress owns `/run/silt-link/rpc.sock`. Once the observer is running, attach the HTTPS gateway to its network namespace and give the native peer bridge its own `/run/silt-link/peer.sock`. Each process owns one socket. The SSH client connects to both through its read-only volume mount.
3. In a separate container with outbound connectivity run a supervised OpenSSH client. It needs the socket volume, the tunnel credential, and verified known-hosts file. The Silt processes keep their loopback-only namespace when the SSH connection drops. Replace `silt-relay` with the verified SSH host alias. These forwards make outbound SSH the sole transport for public *incoming* peer and wallet connections.

   ```sh
   ssh -nNT -o BatchMode=yes -o StrictHostKeyChecking=yes \
     -o ExitOnForwardFailure=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=3 \
     -R 127.0.0.1:13033:/run/silt-link/peer.sock \
     -R 127.0.0.1:18443:/run/silt-link/rpc.sock silt-relay
   ```

4. New miners dial the public bootnode. Their streams are bidirectional, so the Mac can exchange blocks with them. If the Mac needs to **initiate** a native connection, configure an explicit tunnel for the destination. For example a separate restricted SSH client can use `-L /run/silt-link/peer1.sock:PEER_HOST:30333` through a relay account authorized only for the agreed `PermitOpen` destination. Add a TCP listener bound to `127.0.0.1:31301` in the home HAProxy with `server peer /run/silt-link/peer1.sock` as its backend. Give the node the reserved multiaddress `/ip4/127.0.0.1/tcp/31301/p2p/EXPECTED_PEER_ID`. Repeat for each elected peer requiring an outgoing connection before NPoS. Observers can distribute blocks, but Silt needs end-to-end sessions between elected validators to exchange their own votes. This TCP tunnel carries those sessions intact.
5. Use an explicit node `--rpc-cors` list containing `https://rpc.siltnetwork.org`, `https://polkadot.js.org`, and the production wallet's `chrome-extension://EXTENSION_ID` origin. Include `https://siltapp.io` if that deployment reads the chain directly. Build the wallet with `SILT_MAINNET_RPC=https://rpc.siltnetwork.org` and `SILT_MAINNET_GENESIS` set to the independently verified block-zero hash. Its HTTPS requests go to `/`. The explorer upgrades `GET /ws` on the same host.

### Founding miner and primary public observer

The production miner on the Mac owns its own Docker `--network none` namespace. It maintains two reserved native peer sessions. The DigitalOcean archive is the primary public observer and supplies the wallet RPC, WebSocket and explorer history through the public relay. The founding Mac archive is a secondary peer. Both receive new blocks as they are produced.

| Miner loopback listener | Peer | Connection |
| --- | --- | --- |
| `127.0.0.1:31334` | DigitalOcean archive `12D3KooWR7FAFLwvURQ1HSP27qRWgYCBUaSgxPUuJoJE9xntCZKn` | A dedicated Unix socket and outbound SSH connection reach the archive's native peer port on its loopback at 30334. |
| `127.0.0.1:31333` | Mac archive `12D3KooWFCv8UPmcF4LDjoBmJsGJV4589BYq19yYq3GJguwNSQKS` | The existing native-peer Unix socket reaches the founding observer on its loopback at 30333. |

`silt-mainnet-miner-peers` runs [the two local listeners](miner-observer-peers.cfg) in the miner's namespace. `silt-mainnet-miner-cloud-link` makes the separate outbound connection to the pinned DigitalOcean SSH host. Its dedicated public key is enrolled for the unprivileged `silt-miner-link` account with `restrict` and a forced command of `/usr/bin/nc -N 127.0.0.1 30334`. The miner pins the cloud node's native peer ID as well. The SSH transport uses only the dedicated credential and socket volume. The miner keeps its existing data and payout address on the Mac.

The founding observer still serves the original released bootnode identity. Its native peer bridge uses the staged config at `~/silt-mainnet/services/native-peer.cfg`. The miner's two-peer config is staged at `~/silt-mainnet/services/miner-peers/peers.cfg`. Validate staged config changes with the deployed HAProxy image before replacing a bridge.

### Recover shared loopback after a restart

Install the Mac recovery jobs with `python3 packages/mainnet/install-observer-recovery.py` while logged in as the operator. Every 30 seconds they check local Docker container generations. After a namespace changes they reattach its running dependents. In the two-peer deployment the observer job manages the founding peer bridge, local wallet gateway and local history service. The separate miner job manages the miner's two local listeners. An observer restart leaves the miner and its cloud connection running.

Inspect the jobs with `launchctl print "gui/$(id -u)/org.project-silt.observer-network"` and `launchctl print "gui/$(id -u)/org.project-silt.miner-network"`. Each writes repairs to `recovery.log` in its directory under `~/Library/Application Support/Silt/`. To verify public delivery during a controlled Mac observer outage, record the miner tip after the observer stops, then match later miner block hashes against both public RPC and explorer history. Restore the Mac observer and verify that the miner returns to two peers.

For a persistent Mac SSH client, use the reviewed local Docker image with the [tunnel launcher](start-relay-client.sh). Supply the host exactly as verified at first login, the absolute path to the **dedicated forwarding key**, and the known-hosts file. The launcher extracts just that server’s verified Ed25519 record and supports hashed host entries. It starts `silt-mainnet-tunnel` with automatic reconnection while Docker is running. It mounts the `silt-mainnet-link` named volume read-only to reach the TLS ingress and native peer sockets. Before the origin creates the two sockets, the SSH listeners can be healthy while public requests have no backend.

```sh
bash packages/mainnet/start-relay-client.sh "$VERIFIED_RELAY_HOST" "$SILT_TUNNEL_KEY" "$HOME/.ssh/known_hosts"
```

The default image ID identifies the reviewed Apple Silicon launch host build. For another Mac with a separately reviewed local client image, pass its full immutable Docker image ID as a fourth argument. The container publishes no ports. To pause it explicitly run `docker stop silt-mainnet-tunnel`. The same launcher resumes it with the saved settings.

## Issue and renew the RPC certificate

Both wallet HTTPS and explorer WSS use the certificate for `rpc.siltnetwork.org`. The native node connection on `boot.siltnetwork.org:30333` uses its published peer ID. First verify both DNS A records, start the tunnel, and check the relay's loopback listeners. Leave the tunnel running while Let's Encrypt validates the RPC hostname over public port 443. Certificate validation uses a separate TLS protocol on that port. [Let's Encrypt challenge types](https://letsencrypt.org/docs/challenge-types/#tls-alpn-01)

From the chain checkout on the Mac, start the ingress. After the operator accepts the [Let's Encrypt Subscriber Agreement](https://letsencrypt.org/repository/), run the staging check. Staging uses separate account storage. Then request the production certificate and enable renewal.

```sh
python3 packages/mainnet/start-tls-gateway.py ingress
export SILT_LE_ACCEPTED=yes
bash packages/mainnet/start-rpc-acme.sh staging
bash packages/mainnet/start-rpc-acme.sh once
python3 packages/mainnet/start-tls-gateway.py https
bash packages/mainnet/start-rpc-acme.sh renewer
```

The public Droplet forwards encrypted traffic to the Mac. The ACME account and TLS key live in the Mac's private Docker volumes. Include `silt-mainnet-acme-state` and `silt-mainnet-tls` in protected backups. While Docker and the tunnel are available, the renewal service checks twice daily and the gateway picks up a renewed certificate automatically. Check recent renewal results with `docker logs --tail 20 silt-mainnet-acme-manager`. Public validation after renewal uses the same host and port as initial issuance.

Once the observer is running, provision its RPC and bootnode credentials and start the origin, record bridge and peer gateway. The browser-facing HTTPS service reaches the record bridge over a shared Unix socket. [Pinned identity and wallet gateway setup](PQ-ENDPOINTS.md#connect-wallets-and-nodes)

```sh
python3 packages/mainnet/start-tls-gateway.py rpc-origin --observer "$OBSERVER" --rpc-image "$VERIFIED_OPERATOR_IMAGE_ID"
python3 packages/mainnet/start-tls-gateway.py wallet-bridge --extension-id "$PUBLISHED_EXTENSION_ID" --rpc-image "$VERIFIED_OPERATOR_IMAGE_ID"
python3 packages/mainnet/start-tls-gateway.py peer --observer "$OBSERVER"
```

## Verify from outside before opening

From a separate machine use the signed wallet distribution to connect to the released RPC identity, compare genesis, and read a recent block. Verify a fresh observer joins via its pinned peer gateway and rejects an unrelated endpoint identity. The browser carrier serves only the authenticated wallet RPC route. Review any separately offered explorer and history endpoints before switching shared DNS.


## Repeat the local relay rehearsal

The two HAProxy configurations and real SSH forwarding can be exercised with temporary keys and isolated Docker services. A separate client sends distinct bytes to each port before, during and after a tunnel outage. The test checks that the origin has no fallback route on IPv4 or IPv6. Use the local `silt-test:transport` HAProxy image from the [transport guide](../silt-testnet/TRANSPORT-SECURITY.md).

In the isolated rehearsal both ports carried their expected bytes, both went offline when SSH stopped, and both recovered after reconnecting. A separate Chromium check read the disposable chain’s genesis over HTTPS and subscribed to the same chain’s head over WSS. Repeat both checks against the actual public configuration before opening mining. [Relay results](../../substrate/localnet/verified-private-origin-relay.json) · [Browser results](../../substrate/localnet/verified-public-endpoint-routes.json)

```sh
docker build -t silt-test:relay-ssh-local -f packages/silt-testnet/docker/RelayRehearsal.Dockerfile packages/silt-testnet/docker
python3 substrate/localnet/sdk_relay_tunnel.py --output /tmp/silt-relay-rehearsal.json
```
