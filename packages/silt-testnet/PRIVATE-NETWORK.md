# Use the five-node practice testnet

The launcher starts four validators and one observer on one Docker host. A fresh network uses the v37 runtime, ML-DSA-65 accounts and authenticated connections. Only the observer publishes a host socket, at `https://127.0.0.1:19945/` by default. Its chain history, balances and Alpha Market belong to this private network.

Each node runs with only its loopback interface up. Its four enrolled peer routes use mutual TLS 1.3 with a separate pinned ML-DSA-65 peer identity on each side and X25519MLKEM768 key exchange. The native libp2p/Noise connection runs inside that authenticated tunnel. A wallet verifies the selected RPC node using its pinned ML-DSA-65 certificate. Read-only RPC is open to clients who can reach the private listener. Account transactions require an authorized signature. [Connection checks on the packaged gateway](../../substrate/localnet/verified-private-launcher-v37-pq-release-gateway.json) · [Complete restart](../../substrate/localnet/verified-private-launcher-v37-pq-restart.json)

## Rehearse the lower fee on a fresh private network

The opt-in v38 candidate charges 0.0001 SILT per ordinary transaction. To test existing reservations across the change, build the candidate with `substrate/localnet/build_private_fee_v38.sh /path/to/candidate.wasm`, set `SILT_TESTNET_HOME` to a new private directory, and run `./silt-testnet up --stage-private-fee-v38 /path/to/candidate.wasm --yes` from the repository root. The chain starts on v37 and authorizes the exact candidate hash in its private genesis. The fee-upgrade driver creates the old grants and prepaid orders, applies the upgrade, and checks what each payer and provider receives. Pass the same network directory and Wasm to the driver. [Test driver and arguments](../../substrate/localnet/private_fee_upgrade.py) · [Upgrade transactions](../../substrate/localnet/verified-private-v38-fee-upgrade.json) · [Custody reconciliation](../../substrate/localnet/verified-private-v38-custody.json)

## Shorter TCP retries after a split

On a fresh Docker practice network, `./silt-testnet up --tcp-retry-cap-ms 1000` sets a one-second ceiling on the TCP retransmission timeout inside all five node containers. Actual delivery also depends on link availability and scheduling. The profile also raises the retry count to 255. Ordinary `./silt-testnet up` resumes with the saved settings. A fresh network started without the option uses the Docker kernel’s defaults.

The setting affects every TCP connection in the node container. In a long outage it sends more retries. With a 200 ms minimum retransmission timeout, Linux’s model gives roughly four minutes before an established connection with unacknowledged data times out under this profile. Application timeouts can close it sooner. The four-second option, `--tcp-retry-cap-ms 4000`, gives roughly 17 minutes under the same assumptions. Both options require a kernel supporting `net.ipv4.tcp_rto_max_ms`. [Partition measurements](../../substrate/localnet/cadence_rehearsal/PARTITION-TRADES.md) · [Linux TCP settings](https://docs.kernel.org/networking/ip-sysctl.html#tcp-variables)

## Connect a wallet or worker

Run `./silt-testnet up` and then `./silt-testnet cli --node v1 -- --json status`. The launcher uses the wallet transport bundled in the operator image and supplies the selected node's public certificate and genesis. You can fund a practice address with `./silt-testnet cli --node v1 -- transfer 1 --to YOUR_SILT_RECEIVING_ADDRESS`.

For a host program using the native SDK, use the HTTPS `endpoint` from `network.json`, the packaged `silt-pq-rpc` binary, and `SILT_RPC_CERT` set to the full path of `observer-rpc.pem` in the testnet home. The SDK accepts `SILT_PQ_RPC_BIN` for an alternate binary path. For a worker on the same Docker network, use the saved `docker_network` and `docker_endpoint`, and mount the public certificate read-only. Keep the private `transport` directory on the operator host.

For the browser wallet on the same host, use the local-network extension build. In portfolio settings, select **Private testnet**, choose the public `browser-wallet.json` file printed by `up`, and click **Connect network**. The built-in wallet client sends its authenticated TLS session over a loopback WebSocket on the same observer port as native wallets. Existing authenticated v37 homes acquire this browser listener on the next `up`.

For an existing private SCP network that has reached its terminal PoW block, the operator can run `silt-testnet up --wallet-scp-anchor /path/to/agreed-anchor.json` to include its founding quorum and terminal hash. The launcher checks the supplied profile against the chain. It preserves the same quorum profile when the RPC certificate rotates. Give wallet users that public file through an independently trusted channel. The private v41 extension verifies the linked headers and quorum certificates using its bundled verifier.

To replace the observer RPC key and certificate, run `./silt-testnet up --rotate-rpc-certificate`. Redistribute the refreshed public profile and `observer-rpc.pem` through a trusted channel. In the browser, import the new profile and explicitly confirm certificate replacement. The genesis stays pinned. If interrupted, rerun ordinary `up` to finish the pending rotation. [Browser setup](../../docs/browser-wallet.md#connect-to-a-network) · [Chromium transfer after rotation](../../substrate/localnet/verified-v37-private-browser-rotation.json)

## Run and resume

The checkout’s main CLI also supports this network. `./siltcli testnet status` lists all five nodes, their peer counts and finalized heights. `./siltcli testnet cli --node v1 -- validators` lists the elected validators using the first operator’s CLI.

For a historical raw wallet, `./siltcli testnet cli -- wallet encrypt-backup --output saved.key` saves a verified encrypted copy at `/silt/cli/saved.key` on the observer’s persistent volume. Check it from a new client with `./siltcli testnet cli -- wallet verify-backup saved.key`. To keep an offline copy, choose a new host filename and run `docker cp silt-private-observer:/silt/cli/saved.key ./observer-backup.key`. For a custom testnet home or another peer, use its container name from `network.json`. You can verify a copied backup by passing its absolute host filename.

To run an additional practice network on the same host, set `SILT_TESTNET_HOME` to a fresh directory and `SILT_TESTNET_PORT` to an unused loopback port before running `./siltcli testnet up`. Use the same home for subsequent commands. The launcher assigns that directory its own node containers, TLS gateways, volumes and bridge.

```sh
./silt-testnet status
./silt-testnet stop
./silt-testnet up
```

`up` initializes a new practice network on first use and resumes an existing one. Persistent Docker volumes contain the chain databases, validator keys and signing journals. The ignored `.runs/private-testnet` directory contains the matching network configuration, pinned certificates and private gateway keys. Its certificates are valid for one year. Restore the same identities on restart. Key rotation requires coordinated redistribution of the new pins. Preserve both when moving or backing up the practice chain. Removing Docker volumes or replacing just a signer’s journal can prevent safe recovery.

For a pre-v37 network, preserve its original data and use a fresh `SILT_TESTNET_HOME` to start with the authenticated defaults. To resume a historical unauthenticated profile deliberately, set `SILT_TESTNET_HISTORICAL=1`.

On a fresh installation the first four operators mine, bond 0.15 SILT apiece, compare the first funded election across all five peers and pin the agreed block hash. The short profile targets a final mining block at 32, with the first staking reward at 33. With equal backing, three validators can continue finalizing when the fourth stops. The separate GAMMA market demo targets its historical runtime profiles.

The separate split/reconnect rehearsal starts and removes its own disposable nodes. In the v20 run, the isolated groups mined different terminal histories, then converged and verified 8 mined SILT at block 32 and a single 0.25 SILT staking reward at block 33. All five verified the same state at block 106. The persistent network separately survived a simultaneous five-node shutdown. With v4 offline at payout heights 60–64, the three signers divided all 0.25 SILT per block, with the extra grain going to one signer. V4 kept its bond and resumed earning at block 67. [Split and reconnection](../../substrate/localnet/verified-sdk-v20-testnet-reconnect.json) · [Full restart](../../substrate/localnet/verified-private-v20-full-restart.json) · [Outage rewards](../../substrate/localnet/verified-private-v20-validator-outage.json) · [GAMMA exercise](PRIVATE-GAMMA.md)

## Moving to separate hosts

The offline operator kit contains the Linux ARM64 image, its source snapshot, checksums and a short practice genesis. A clean compiler cache on the same Mac reproduced the four key build outputs and the raw genesis byte for byte. For an invitation pilot, a separate draft configuration gives participants about a day to mine at the target rate. Before directing participants to it, choose hosts and a start time, review dependencies, rehearse the handoff and recovery across machines, and verify the public discovery nodes, HTTPS wallet endpoint and genesis hash. [Operator kit](V20-OPERATOR-CANDIDATE.md) · [Build comparison](../../dist/sdk-v20-local/rebuild.json) · [Invitation profile](INVITATION-PILOT.md) · [Dependency review](V20-DEPENDENCIES.md)

A separate node image with the `snow` peer-library patch passed a five-node split, a validator outage, and block synchronization between original and patched peers. Its runtime Wasm and raw genesis matched the original. The running private network and offline kit use the original node build. [Patched-node qualification](../../substrate/localnet/verified-sdk-v20-snow-patch.json)
