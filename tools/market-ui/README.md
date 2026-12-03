# Silt order books

From the project root, run `npm run market` and open [the market](http://127.0.0.1:8787/). Each subnet issues its own token, called alpha. Select a ticker such as VEC to see its funded bids and asks. The VEC book shows prices in SILT per whole VEC. Select an ask to prepare a buy or a bid to prepare a sale, then choose the quantity and submit your limit order.

## Trade with demo funds

Six funded demo accounts supply eight bid prices and eight ask prices in each of the VEC, SCI and EDIT markets. The amounts and starting prices are illustrative. Each browser session receives its own balances and trades against the same local book. Orders use Silt’s reference matching engine, which locks the offered funds, matches against the best available price, and gives earlier orders priority at the same price. Cancellation releases the remaining collateral. The demo charges a flat 0.001 SILT fee on successful orders and cancellations. [Matching engine](../../src/exchange.mjs) · [Demo tests](market.test.mjs)

The server runs on your computer and resets when restarted. It uses disposable accounts and needs no seed phrase, node, or wallet extension. Demo trades execute in memory. For chain settlement measurements, use the SDK rehearsal.

## Read finalized books

The [recorded localnet view](http://127.0.0.1:8787/?rehearsal=1) opens a snapshot of the SDK book. It lets you inspect real localnet orders after the nodes have stopped. The live viewer below reads prices, remaining quantities and the network fee at one finalized block. The totals use integer grains throughout. Neither viewer needs a private key.

In the recorded five-node run, two funded accounts posted three bids and three asks apiece across the VEC and SCI books, for twelve resting orders. At block 120 the cheapest VEC ask offered 0.001 VEC at 1.02 SILT per VEC. The next offered 0.003 VEC at 1.04. A buyer placed an order for 0.002 VEC with a limit of 1.04. The buyer received the full quantity in block 121, with 0.002 VEC left at 1.04. Reading the finalized book on a separate observer returned the same block hashes and remaining quantities. The wallet took 3.555 seconds from local preflight through observed finalization. [Recorded books, public maker addresses and transaction hashes](verified-depth.json)

A fresh five-node run repeated the trade in 2.869 seconds. The cold observer independently verified both finalized books and the buyer’s 2,000,000-grain VEC credit. The twelve signed orders that opened the books took 3.208–3.579 seconds each to reach observed finality, with a median of 3.229 seconds. During the mining phase on that chain, eight consecutive header intervals between blocks 24 and 32 ranged from 0.332 to 7.273 seconds. All nodes ran on one Docker host. [Repeat receipts and block timings](verified-depth-repeat.json)

To repeat the signed trade on a fresh, disposable Docker localnet, build the SDK image using the [operator instructions](../../packages/silt-testnet/SDK-OPERATORS.md). Run this command from the project root with two unused output paths.

```sh
python3 substrate/localnet/sdk_docker.py --image silt-sdk:rc --workload-from-checkout \
  --output /tmp/silt-rehearsal.json --market-depth-output /tmp/silt-depth.json
```

With a running SDK node, a locally built `silt-wallet` on your path and the expected genesis hash from your chain specification, run the following from the project root.

```sh
python3 tools/market-ui/sdk_market.py --rpc http://127.0.0.1:9944 --genesis "$SILT_GENESIS"
```

Open [the finalized SDK viewer](http://127.0.0.1:8788/). It discovers registered markets automatically. Repeat `--ticker` to limit the view to selected markets. The live viewer polls finalized state and supports read-only inspection. To submit a signed order to an SDK node, use the existing wallet client. [SDK wallet guide](../../substrate/clients/README.md) · [Native market implementation](../../substrate/runtime/src/market.rs)

The [network fee comparison](FEE-COMPARISON.md) explains the existing fee and a candidate for a lower-fee trial.
