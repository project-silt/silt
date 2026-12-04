# Explore Silt blocks with Polkadot.js Apps

Use Siltapp to find a mined block, a transaction or a receiving address on mainnet. Use Polkadot.js Apps to inspect a known block’s header, parent, extrinsics and events. Both work without a wallet. [Siltapp block explorer](https://siltapp.io/#explorer) · [Mainnet account history](https://siltapp.io/#accounts) · [Open Polkadot.js Apps on Silt](https://polkadot.js.org/apps/?rpc=wss%3A%2F%2Frpc.siltnetwork.org%2Fws#/explorer)

In Polkadot.js Apps, check that the selected network is Silt and open **Network → Explorer → Block details**. To compare two tools on a known mainnet block, copy its hash from Siltapp into Block details. The public WebSocket is `wss://rpc.siltnetwork.org/ws`. Block 1 contains the mining call `siltTransactions.begin` and one success event. During early proof of work, a node can receive many mined blocks before the first checkpoint is finalized. [Block 1 in Siltapp](https://siltapp.io/#explorer/1) · [The same block in Polkadot.js Apps](https://polkadot.js.org/apps/?rpc=wss%3A%2F%2Frpc.siltnetwork.org%2Fws#/explorer/query/0x3593f0fbc768389f97d0050d25255c71eb71ead5a99d544501977bd862e9a383)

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

The browser connects directly to your local node over WebSocket. To connect to a different network, use its operator’s secure WebSocket address and independently verified genesis hash. [Upstream Docker instructions](https://github.com/polkadot-js/apps) · [Polkadot.js WebSocket provider](https://polkadot.js.org/docs/api/start/create/)

## What Silt exposes

| What you want to see | Where it works today |
| --- | --- |
| Best height, a known block, its calls and events | Polkadot.js Apps → **Block details**. Silt economic actions use `siltTransactions.submit`. The Silt receipt’s `error` field shows whether the action succeeded. |
| A stream of newly finalized heads | Subscribe with `api.rpc.chain.subscribeFinalizedHeads`. During PoW use the best head as well if you need provisional blocks. |
| Recent mined blocks and reward unlocks | Siltapp shows the mining history. The Apps **recent blocks** list can stay empty because it expects a standard Timestamp pallet. [Local browser check](../localnet/verified-sdk-v18-explorer.json) |
| Silt balances, subnet positions and funded order books | Use Silt Wallet or `siltcli`. Siltapp offers public account, subnet and market views as the network enters each phase. |

The node reports the SILT symbol, nine decimals and SS58 prefix 42. Its metadata exposes System, Silt and SiltTransactions. Standard Polkadot.js balance and staking screens expect different pallets. Use a Silt signer for transactions. [Silt CLI commands](SILTCLI.md) · [Developer guide](../../docs/developers.md)
