# Run the Silt SDK testnet

The SDK node exposes Substrate JSON-RPC and exchanges blocks over the Polkadot SDK peer network. Its runtime starts with zero SILT. A Silt wallet generates a prefix-42 address and signs with ML-DSA-65. Keep the key file and validator voting journal private.

## Build one release and agree on genesis

From the release source root, with Docker running:

```sh
docker build -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:rc .
docker run --rm --network none --mount "type=bind,src=$PWD/packages/silt-testnet,dst=/params,readonly" \
  silt-sdk:rc silt-sdk-node build-spec --parameters /params/sdk-testnet-spec.json \
  --runtime-wasm /usr/local/share/silt/runtime.wasm > silt-raw.json
shasum -a 256 silt-raw.json
```

Distribute the **same raw spec** and compare its checksum over an authenticated channel. It contains the actual runtime Wasm. The supplied rehearsal parameters target three-second blocks, have four seats and mature mining rewards after one block. Each elected candidate needs at least 0.15 SILT of its own. A certificate needs three signers, at least 0.45 SILT and strictly more than two-thirds of elected backing. The earliest funded election is height 20 and the earliest terminal mining block is 32. If funding arrives late the handoff moves with the funded election. Public mining distribution, maturity, seat count and stake requirements need independent measurements before mainnet.

## Start an operator

The examples below use the executables from the image. Mount a private data directory writable only by the operator at `/data` and the agreed spec read-only at `/chain/silt-raw.json`. Keep the whole data directory on durable storage. Set up the peer connection with the other operators' reachable multiaddresses. The default RPC port is 9944 and the peer port is 30333. Use the local RPC endpoint for wallet commands.

```sh
silt-wallet keygen /data/operator.key
silt-wallet address /data/operator.key
```

Use the printed **address** for `SILT_ADDRESS` and the boot node's multiaddress for `BOOTNODE`. A founding peer can omit `--bootnodes` while starting. Start an observer by omitting the mining address and signing key.

```sh
silt-sdk-node --chain /chain/silt-raw.json --base-path /data/node --database paritydb \
  --mine-to "$SILT_ADDRESS" --validator-key /data/operator.key --bootnodes "$BOOTNODE"
```

Get the public genesis hash from the local node. Compare it with the other operators, then set `SILT_GENESIS` to that exact `0x`-prefixed hash. These read-only JSON-RPC examples use Python, which is included in the release image.

```sh
cd /opt/silt/substrate/clients
python3 -c 'from sdk_wallet import rpc; print(rpc("http://127.0.0.1:9944","chain_getBlockHash",[0]))'
```

After the miner has earned and matured enough SILT for the bond and fee, submit its signed bond:

```sh
echo '{"Bond":{"amount":150000000}}' > /data/bond.json
python3 sdk_wallet.py --genesis "$SILT_GENESIS" send /data/operator.key /data/bond.json --mined
```

Before the first checkpoint a mined receipt is provisional. Compare each operator's independently computed manifest once sufficient stake is bonded:

```sh
python3 -c 'from sdk_wallet import rpc; print(rpc("http://127.0.0.1:9944","silt_electionManifest",[]))'
```

Compare the genesis hash, eligible election height, full block hash and elected backing. If they differ, leave finality pending while operators sync and examine the discrepancy. After agreement, restart each node with its same data directory and add `--election-anchor HEIGHT:0xHASH`. A new observer needs this same verified election. Each node independently executes the blocks that elected the committee. The manifest selects the common mining history and is an explicit testnet trust assumption.

## Verify payouts and recover

After the switch, `sdk_wallet.py preview` and `send` use finalized state by default. A zero-SILT fee payment requires an executable funded bid and signed price, spending and change limits. Check the canonical receipts and inspect all balances and escrows at one retained finalized height:

```sh
python3 sdk_custody.py --rpc http://127.0.0.1:9944 --height 33
```

Use the actual first staking height if the election was delayed. Compare the output's genesis, block and state root across operators. The report reconstructs custody from individual positions, funded orders, grants, services and tasks and checks it against phase issuance and burns. This full scan is intended for a local synced node.

For a planned restart or relocation, stop the previous signer first and retain the complete node database, key and voting journal together. Start in observer mode if the latest signing history is unavailable. Recover the journal or use the chain's validator-key rotation procedure before resuming signing. Running two instances with copies of a single validator key can violate the committee's honest-stake assumption.
