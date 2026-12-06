# Explore Silt blocks with Polkadot.js Apps

Polkadot.js Apps can read a Silt SDK v18 node. Its header follows the best block, and **Network → Explorer → Block details** shows a block’s hash, parent, extrinsics and events. The **Chain info → recent blocks** list currently stays empty on Silt. Use Block details for individual lookups. [Browser rehearsal](../localnet/verified-sdk-v18-explorer.json)

## Open the explorer on your computer

1. Start your personal node. From the Silt checkout, run `./siltcli localnet up`. Note the RPC port it prints. An observer can serve existing blocks. Mining or a signing quorum must be running for the height to advance.
2. In a second terminal, start the upstream explorer. The command serves the page on your computer at port 8080. Set the RPC port to **9944** for the default personal chain or **19944** for the [mining tutorial](MINE-AND-STAKE.md).

   ```sh
   SILT_RPC_PORT=9944
   docker run --rm --platform linux/amd64 \
     -p 127.0.0.1:8080:80 \
     -e "WS_URL=ws://127.0.0.1:${SILT_RPC_PORT}" \
     jacogr/polkadot-js-apps@sha256:5e2e6511512d312f1dd23072ff5d161164f3623bc7162457aecae383758e82c0
   ```

3. Open [the local explorer](http://127.0.0.1:8080/#/explorer). Check the network name and runtime at the top. Run `./siltcli localnet status` and copy its **finalized hash**. In **Block details**, paste that hash into the block lookup. This picks a block your node has finalized. During early PoW, the finalized hash may still point to genesis.
4. Press Ctrl-C in the explorer terminal when finished. The Silt node runs separately.

The Apps image is pinned to the version used in the browser rehearsal. The browser connects directly to your node over WebSocket. Reading blocks requires no wallet, seed or signing key. For a shared testnet, the operator would publish a secure WebSocket endpoint and a genesis hash so users can confirm which chain they are viewing. [Upstream Docker instructions](https://github.com/polkadot-js/apps) · [Polkadot.js WebSocket provider](https://polkadot.js.org/docs/api/start/create/)

## What Silt exposes

| What you want to see | Where it works today |
| --- | --- |
| Best height, a known block, its calls and events | Polkadot.js Apps. A real bond block showed two extrinsics and three events, including `siltTransactions.TransactionSettled`. |
| A stream of newly finalized heads | The stock `@polkadot/api` subscription `api.rpc.chain.subscribeFinalizedHeads`. The test observed two consecutive finalized heights. |
| Recent blocks on the Apps home screen | In two runs the best height advanced while the list stayed empty. Apps reported an error reading `now`. Silt v18 metadata has no standard Timestamp pallet. |
| Balances, validator backing, alpha rewards, order books, or the outcome of a signed action | Silt Wallet or `siltcli`. The runtime exposes Silt-specific storage and calls. The outer FRAME success event confirms inclusion. The Silt receipt’s `error` field tells you whether the requested action succeeded. |

The node reports the SILT symbol, nine decimals and SS58 prefix 42. Its metadata exposes System and SiltTransactions. Standard Polkadot.js balance and staking screens expect other pallets. Use Silt’s signer for transactions. A future Silt site can use the same public RPC to show subnet and market activity, while linking to individual blocks for verification. [Silt CLI commands](SILTCLI.md) · [Runtime receipt](../runtime/src/economy.rs#L114)
