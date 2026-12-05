# Use the five-node practice testnet

The five-node practice network runs four validators and one observer on a single host. The observer serves wallet requests at `http://127.0.0.1:19945`. This network has its own block history, balances and Alpha Market, separate from the personal localnet on port 9944. If the host goes offline, all five nodes stop together.

A fresh practice network uses quantum-only accounts. The launcher preserves the original runtime and genesis when restarting an existing network. Generate a fresh Silt wallet address for deposits.

## Shorter TCP retries after a split

On a fresh Docker practice network, `./silt-testnet up --tcp-retry-cap-ms 1000` sets a one-second ceiling on the TCP retransmission timeout inside all five node containers. Actual delivery also depends on link availability and scheduling. The profile also raises the retry count to 255. Ordinary `./silt-testnet up` resumes with the saved settings. A fresh network started without the option uses the Docker kernel’s defaults.

The setting affects every TCP connection in the node container. In a long outage it sends more retries. With a 200 ms minimum retransmission timeout, Linux’s model gives roughly four minutes before an established connection with unacknowledged data times out under this profile. Application timeouts can close it sooner. The four-second option, `--tcp-retry-cap-ms 4000`, gives roughly 17 minutes under the same assumptions. Both options require a kernel supporting `net.ipv4.tcp_rto_max_ms`. [Partition measurements](../../substrate/localnet/cadence_rehearsal/PARTITION-TRADES.md) · [Linux TCP settings](https://docs.kernel.org/networking/ip-sysctl.html#tcp-variables)

## Open your wallet

1. Run `./silt-testnet status --json` from the project directory. Copy the private network’s genesis hash.
2. Open Silt Wallet, choose the network settings in the portfolio, then **Private testnet**. Paste that hash and choose **Connect network**. If the preset is missing, use **Reload** on the unpacked Silt Wallet card at `brave://extensions` or `chrome://extensions`.
3. Choose **Receive** and copy your Silt receiving address. From the project directory, run the command below with that address. It transfers one practice SILT from the private network’s first validator. The sender pays the fee.

```sh
./silt-testnet-demo fund YOUR_SILT_RECEIVING_ADDRESS 1
```

Open **Markets** and select **GAMMA** to view the book or review a trade. **Staking** handles nominations to chain validators with SILT and backing subnet validators with alpha. The network selector takes you back to your personal localnet.

The actual Brave wallet showed two funded bids and two asks after a 0.01 GAMMA purchase at 0.11 SILT per GAMMA. It also refused the private genesis when pointed at the personal node, then used the private network’s saved pin when switching back. [Wallet receipt](../../substrate/localnet/verified-private-v20-wallet-networks.json) · [GAMMA market screenshot](../../substrate/localnet/full-wallet/private-gamma-market.png)

While the same machine compiled the operator release, its observer advanced from finalized block 209 to 241 in 104.2 seconds, averaging 3.26 seconds per block over that sample. Public network latency still needs measurement across hosts. [Observed block times](../../substrate/localnet/verified-private-v20-observer-cadence.json)

## Run and resume

The checkout’s main CLI also supports this network. `./siltcli testnet status` lists all five nodes, their peer counts and finalized heights. `./siltcli testnet cli --node v1 -- validators` lists the elected validators using the first operator’s CLI.

For a historical raw wallet, `./siltcli testnet cli -- wallet encrypt-backup --output saved.key` saves a verified encrypted copy at `/silt/cli/saved.key` on the observer’s persistent volume. Check it from a new client with `./siltcli testnet cli -- wallet verify-backup saved.key`. To keep an offline copy, choose a new host filename and run `docker cp silt-private-observer:/silt/cli/saved.key ./observer-backup.key`. For a custom testnet home or another peer, use its container name from `network.json`. You can verify a copied backup by passing its absolute host filename.

To run an additional practice network on the same host, set `SILT_TESTNET_HOME` to a fresh directory and `SILT_TESTNET_PORT` to an unused loopback port before running `./siltcli testnet up`. Use the same home for subsequent commands. The launcher gives that directory its own five containers, volumes and network.

```sh
./silt-testnet status
./silt-testnet-demo status
./silt-testnet stop
./silt-testnet up
```

`up` initializes a new practice network on first use and resumes an existing one. Persistent Docker volumes contain the chain databases, validator keys and signing journals. The ignored `.runs/private-testnet` directory contains the matching network configuration. Preserve both when moving or backing up the practice chain. Removing Docker volumes or replacing just a signer’s journal can prevent safe recovery.

On a fresh installation the first four operators mine, bond 0.15 SILT apiece, compare the first funded election across all five peers and pin the agreed block hash. The short profile targets a final mining block at 32, with the first staking reward at 33. With equal backing, three validators can continue finalizing when the fourth stops. To populate a fresh practice chain with the GAMMA exercise, run `./silt-testnet-demo run`.

The separate split/reconnect rehearsal starts and removes its own disposable nodes. In the v20 run, the isolated groups mined different terminal histories, then converged and verified 8 mined SILT at block 32 and a single 0.25 SILT staking reward at block 33. All five verified the same state at block 106. The persistent network separately survived a simultaneous five-node shutdown. With v4 offline at payout heights 60–64, the three signers divided all 0.25 SILT per block, with the extra grain going to one signer. V4 kept its bond and resumed earning at block 67. [Split and reconnection](../../substrate/localnet/verified-sdk-v20-testnet-reconnect.json) · [Full restart](../../substrate/localnet/verified-private-v20-full-restart.json) · [Outage rewards](../../substrate/localnet/verified-private-v20-validator-outage.json) · [GAMMA exercise](PRIVATE-GAMMA.md)

## Moving to separate hosts

The offline operator kit contains the Linux ARM64 image, its source snapshot, checksums and a short practice genesis. A clean compiler cache on the same Mac reproduced the four key build outputs and the raw genesis byte for byte. For an invitation pilot, a separate draft configuration gives participants about a day to mine at the target rate. Before directing participants to it, choose hosts and a start time, review dependencies, rehearse the handoff and recovery across machines, and verify the public discovery nodes, HTTPS wallet endpoint and genesis hash. [Operator kit](V20-OPERATOR-CANDIDATE.md) · [Build comparison](../../dist/sdk-v20-local/rebuild.json) · [Invitation profile](INVITATION-PILOT.md) · [Dependency review](V20-DEPENDENCIES.md)

A separate node image with the `snow` peer-library patch passed a five-node split, a validator outage, and block synchronization between original and patched peers. Its runtime Wasm and raw genesis matched the original. The running private network and offline kit use the original node build. [Patched-node qualification](../../substrate/localnet/verified-sdk-v20-snow-patch.json)
