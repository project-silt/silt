# Join Silt mainnet

Silt mainnet opened for proof-of-work mining on December 4, 2026. Anyone can follow its blocks and look up a public receiving address in Siltapp. To sync or mine, the signed v2 release includes a Linux ARM64 Docker node and command-line wallet. It runs on Linux ARM64 and on Apple Silicon through Docker Desktop. [Explore mainnet blocks](https://siltapp.io/#explorer) · [Look up an account](https://siltapp.io/#accounts) · [Download the signed node](https://github.com/project-silt/silt/releases/tag/silt-mainnet-v2-pq-linux-arm64)

## Network details

| Setting | Mainnet |
| --- | --- |
| Genesis block hash | `0x3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b` |
| Scheduled public release | December 4, 2026 at 19:50 UTC (1:50 p.m. Chicago time) |
| Earliest mining time | December 4, 2026 at 19:30 UTC |
| Wallet HTTPS RPC | `https://rpc.siltnetwork.org/` |
| Explorer WebSocket | `wss://rpc.siltnetwork.org/ws` |
| Founding bootnode | `/dns4/boot.siltnetwork.org/tcp/30333/p2p/QmWao7WASL63Z55Bq6L5mW9tMKPRsH2eqH6g2s6kMLQH6J` |
| Archive observer bootnode | `/ip4/137.184.226.45/tcp/30334/p2p/QmXbeofBrb87FKdTiBygpMG8iFkh8epYLcrFfVmcFTYLVT` |

Polkadot.js Apps can also inspect a block, its extrinsics and events through the public WebSocket. [Open the Polkadot.js explorer](https://polkadot.js.org/apps/?rpc=wss%3A%2F%2Frpc.siltnetwork.org%2Fws#/explorer)

Mining starts with a subsidy of **0.25 SILT** per accepted block. A miner can spend a block reward after **100 additional blocks**. The founder initially holds all three upgrade steward accounts. Two steward approvals are required for a runtime upgrade. The genesis allocates zero SILT. [Issuance and handoff](tokenomics.md)

Block zero includes a founding inscription. Its text is preserved in `genesis-report.json` and can be read from an archival node with the storage key recorded there. The passage was sourced from [a post by @erick_miller](https://x.com/erick_miller/status/2128402722705813755).

## Download and verify

On an Apple Silicon Mac, the standalone CLI can create an account offline or check your balance through the public mainnet endpoint. Follow the CLI guide to verify and install the signed wheel. [Install siltcli on Apple Silicon](siltcli.md#install-and-create-an-account)

To sync a node or mine, use Docker, Node.js 26 with ML-DSA-65 support, Python 3.12 or later, `curl` and `jq`. From a trusted channel, confirm the full release-key fingerprint and the genesis hash with an operator you know. Keep the fingerprint for future releases.

```text
f0dc3f1501c613848a95a58f9f47e10e823f700362b638d9bd172ce37bac690f
```

Start in an empty directory that you own. Run the commands in order in one terminal. The verifier below is pinned to the reviewed source commit. If you already have an authenticated copy, use it.

```sh
RELEASE=silt-mainnet-v2-pq-linux-arm64
GENESIS=0x3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b
PIN=f0dc3f1501c613848a95a58f9f47e10e823f700362b638d9bd172ce37bac690f
curl -fLO "https://github.com/project-silt/silt/releases/download/$RELEASE/$RELEASE.tar.gz"
python3 -m tarfile --filter data -e "$RELEASE.tar.gz" .
curl -fLo release-verifier.mjs https://raw.githubusercontent.com/project-silt/silt/ea35fd27dfb1fecf54b4baabf96f60da111b71f2/packages/silt-testnet/release_manifest.mjs
node release-verifier.mjs verify --mainnet-genesis \
  --bundle downloads/artifacts --manifest downloads/release.json \
  --signature downloads/release.sig --public-key downloads/release-public.pem \
  --pin "$PIN" --release "$RELEASE" --expected-genesis "$GENESIS"
```

Look for `Verified silt-mainnet-v2-pq-linux-arm64` and the block-zero hash above before loading the node. For the browser wallet alone, download the latest signed Silt Wallet ZIP. Follow its signature and checksum instructions, extract it, then select the folder containing `manifest.json` under **Load unpacked** in Chrome. [Silt Wallet releases](https://github.com/project-silt/wallet/releases/latest) · [Wallet setup and backups](browser-wallet.md)

## Sync an observer

During mining, start an observer to check that your machine can join the public network. The signed release supports syncing and mining now. Joining the planned SCP phase will require compatible node software and the initial validator trust configuration. [Planned handoff](tokenomics.md#what-triggers-the-switch)

The signed chain specification supplies two bootnodes. On first start your node creates an ML-DSA-65 peer identity. Node connections require TLS 1.3 with X25519MLKEM768. Peer discovery runs over those connections automatically. Either one can supply the chain history. If the founding node is offline, you can still sync from the archive observer. During proof of work, new blocks require an active miner.

```sh
docker image load --input downloads/artifacts/operator.tar
SILT_IMAGE=$(jq -er .operatorImageId downloads/artifacts/genesis-report.json)
docker image inspect "$SILT_IMAGE" --format '{{.Id}}'
ARTIFACTS="$PWD/downloads/artifacts"
SILT_DATA="$HOME/silt-mainnet-participant"
umask 077
mkdir -p "$SILT_DATA/node" "$SILT_DATA/wallet"
start_silt_peer() {
  docker run -d --name silt-peer --restart unless-stopped --stop-timeout 45 \
    --user "$(id -u):$(id -g)" -e HOME=/state \
    --mount "type=bind,src=$SILT_DATA/node,dst=/state" \
    --mount "type=bind,src=$ARTIFACTS,dst=/release,readonly" \
    "$SILT_IMAGE" silt-sdk-node \
    --chain /release/silt-mainnet.raw.json --base-path /state \
    --database paritydb --sync full --state-pruning archive --blocks-pruning archive \
    --no-mdns --no-telemetry --rpc-methods safe "$@"
}
start_silt_peer
```

Check your local node. Its block-zero hash must match the network hash, and it should have at least one peer. Wait for `isSyncing` to turn false and compare its height with the public explorer. If the peer count stays at zero, check outbound TCP access to the founding peer on port 30333 or the archive observer on port 30334.

```sh
rpc() {
  docker exec silt-peer python3 -c '
import json, sys, urllib.request
body = json.dumps(dict(jsonrpc="2.0", id=1, method=sys.argv[1], params=json.loads(sys.argv[2])))
request = urllib.request.Request("http://127.0.0.1:9944", data=body.encode(), headers={"Content-Type": "application/json"})
print(json.dumps(json.load(urllib.request.urlopen(request, timeout=10))["result"]))' "$1" "$2" | jq -er .
}
rpc chain_getBlockHash '[0]'
rpc system_health '[]'
rpc chain_getHeader '[]'
```

## Mine to your own wallet

You can supply an existing Silt receiving address. To create a new encrypted wallet in a private directory on your machine, run the following command. Back up the complete `wallet/accounts/miner` directory and check that its encrypted backup opens with your saved password. [Wallet recovery](siltcli.md)

```sh
docker run --rm -it --network none --user "$(id -u):$(id -g)" \
  --mount "type=bind,src=$SILT_DATA/wallet,dst=/wallet" "$SILT_IMAGE" \
  siltcli --home /wallet --account miner wallet create
```

If you created the wallet above, read its public address into `PAYOUT`. For an existing wallet, set `PAYOUT` to its full Silt receiving address instead.

```sh
PAYOUT=$(docker run --rm --network none --user "$(id -u):$(id -g)" \
  --mount "type=bind,src=$SILT_DATA/wallet,dst=/wallet,readonly" "$SILT_IMAGE" \
  siltcli --home /wallet --account miner --json wallet show | jq -er .address)
echo "$PAYOUT"
```

Compare that address with the one you backed up. Stop the observer and reopen the same database with mining enabled. The encrypted wallet stays outside the miner. The commands require a matching genesis and a connected, synchronized observer.

```sh
test -n "$PAYOUT" && test "$(rpc chain_getBlockHash '[0]')" = "$GENESIS" && \
  rpc system_health '[]' | jq -e '.peers > 0 and .isSyncing == false' >/dev/null && \
  docker stop -t 45 silt-peer && docker rm silt-peer && start_silt_peer --mine-to "$PAYOUT"
```

Use `docker logs --tail 20 silt-peer` to see recent activity. If you used the CLI wallet above, check your balance in a second terminal with the same variables set.

```sh
docker run --rm --network container:silt-peer --user "$(id -u):$(id -g)" \
  --mount "type=bind,src=$SILT_DATA/wallet,dst=/wallet,readonly" "$SILT_IMAGE" \
  siltcli --home /wallet --account miner --genesis "$GENESIS" status
```

To check a payout in a browser, paste the miner’s public receiving address into **Accounts** in Siltapp. Its history shows the mined block, the credited amount and the unlock height. The first block earned 0.25 SILT, which became spendable at block 101. Before a checkpoint is finalized, the mining history can change. [Account history](https://siltapp.io/#accounts) · [The first mined block](https://siltapp.io/#explorer/1)

**After mining.** Under the planned upgrade, block 400,000 is the final mined block and 400,001 is the first SCP block, regardless of validator count. A single configured validator can finalize alone. If the network loses quorum, the chain waits. Anyone would be able to bond 10 SILT permanently and run a node for an equal share of each block’s subsidy when their participation is verified. The founding node and CLI still implement the earlier NPoS election. [SCP rewards and participation](tokenomics.md#how-votes-and-block-rewards-work)
