# Paged Alpha Market in SDK v22

A pair with 1,024 resting bids can accept a 1,025th. A higher bid takes its place above lower bids. At an equal price the oldest order fills first. Each order continues to reserve its maker's funds until it fills or the maker cancels or replaces it. The chain applies the same rules in the opposite direction to asks. A maker's own crossing limit order can cancel their earlier offer under the self-trade rule. [Market guide](../../docs/alpha-markets.md) · [Matching rules](../runtime/src/market.rs)

## Why use pages

| Admission rule | What a trader would experience |
| --- | --- |
| Reject once a side is full | The next buyer can offer the best price in the market and still have to wait for someone else to free a slot. The earlier v21 localnet finalized a full-side rejection and charged its transaction fee. |
| Admit a better bid by cancelling and refunding the worst one | Buyers can improve the price, but an existing maker can lose an order without trading or asking to cancel. Two traders posting the same improved price also need a rule for displacing older quotes. |
| **Keep the orders in pages** | **Both traders can leave their funds on the book.** Best price and then arrival order determine who trades. Nodes store an additional entry for every resting offer. |

The runtime stores up to 32 orders per price and ID page. It can seek by price or locate an order through its owner and ID. Existing v21 orders keep their IDs and queue positions across the storage change. Each execution leg examines up to 1,024 makers and changes up to 256. A wallet can request up to 64 entries per page at the same finalized block. [Storage layout](../runtime/src/market/pages.rs) · [Fixed-cap localnet receipt](verified-sdk-v21-market-saturation.json)

## Five-node order book

Four validators and a fresh observer ran with separate disk-backed databases. Each offer on DEPTH/SILT went through the ordinary signed transaction path. The first 1,024 bids each reserved three SILT grains for one lot of 1,000 DEPTH grains.

| Finalized block | What happened |
| ---: | --- |
| 179 | All 1,024 original bids were open. |
| 182 | A second buyer bid four SILT grains per lot. Order 1,025 moved to the front. |
| 183 | The first buyer posted the same improved price. Order 1,026 stood immediately behind 1,025. All 1,024 older bids remained in their original order. |
| 186 | A miner sold one lot. The earlier buyer at the four-grain price received exactly 1,000 DEPTH grains. Order 1,026 remained at the front. |
| 187 | The original maker cancelled order 1,024 by ID. The remaining orders held exactly 3,073 SILT grains. All five nodes agreed on the finalized block. |

Both browser wallet readers showed 1,026 bids, paged through the book and the maker's own orders, and reviewed cancellation of order 1,024. The observer independently reconciled the balances, open orders and indexes against raw chain storage. While the first 1,024 offers were being placed, the observed interval between consecutive finalized heights averaged 3.333 seconds across 127 intervals, with a 95th percentile of 3.641 seconds. [Signed transactions, custody and wallet evidence](verified-sdk-v22-paged-market.json)

At peak, the five market maps occupied **238,514 bytes** of encoded keys and values. Most of the bids shared one price. This figure excludes trie overhead, the node database's history and filesystem costs. New resting orders pay the usual transaction fee. A later Docker rehearsal measured the underlying databases while 64 makers posted 2,048 funded orders at 32 prices on each side. [Per-map byte counts](verified-sdk-v22-paged-market.json) · [Archive and pruning measurements](MARKET_DISK.md)

## Reading a deeper market

The native storage test inserted bids at 32,768 distinct prices. It compared the chain storage proof needed to read the best quote and to find a particular owner's order at the very bottom. Each owner had one bid.

| Open bids | Best bid and one lookahead | Owner's bottom bid, including lookup by ID |
| ---: | ---: | ---: |
| 2,048 | 1,890 bytes | 3,757 bytes |
| 32,768 | 2,385 bytes | 4,680 bytes |

These are encoded trie proof sizes for individual reads. They measure how much evidence is needed to read a quote as the book grows. The test inserts synthetic entries through the storage layer and measures neither disk footprint nor network latency. Run it with `cargo test --locked --manifest-path substrate/runtime/Cargo.toml --features sdk --lib first_quote_and_owned_order_lookup_with_a_longer_book -- --nocapture`. [Storage and balance tests](../runtime/src/market/pages/differential.rs)

## Importing signed blocks

The Linux release runtime imported signed blocks from a funded parent with 16 signing validators, 1,024 SILT staking reward recipients and three alpha/SILT pairs. Each pair held 1,024 bids and 1,024 asks. On each trading leg the first 768 quotes belonged to the taker. The next 256 belonged to eligible counterparties. Six types of block were each imported 24 times with offers packed at the same price and 24 times with a distinct price per order. All 288 measured imports reached the expected state root and stayed within their declared time and storage-proof allowances.

| Block contents | Slowest with same-price offers | Slowest with distinct prices | Reserved execution time |
| --- | ---: | ---: | ---: |
| Buy from 256 asks | 167 ms | 288 ms | 1,044 ms |
| Two-pair payment with the fee sold on a third pair | 266 ms | 385 ms | 1,460 ms |
| Six trades filling 1,536 funded offers | 571 ms | 907 ms | 2,109 ms |

The last block's encoded proof was 1,529,001 bytes with same-price offers and 2,021,481 with distinct prices. Its proof allowance was 5,674,394 bytes. These are single-host measurements using an in-memory trie. During a separate calibration a baseline block exceeded a reservation while a release image was compiling. That older check did not record the dimension or size of the overrun. The verifier now retains both measurements even on failure. Operators should measure the full node on their intended hardware, including disk writes, other services and peer traffic. [Complete measurements and calibration record](verified-sdk-v22-market-capacity.json) · [Populated v21 upgrade comparison](verified-sdk-v21-v22-upgrade.json)

## Reproduce the signed-node test

Build a node image and start the local rehearsal from the repository root. Each run creates a fresh Docker network, independent node databases and temporary practice accounts. The full local report can contain operator-specific identifiers. The script stops its containers on exit.

```sh
docker build -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:paged-v22 .
market_run=$(mktemp -d)
python3 substrate/localnet/sdk_docker.py --image silt-sdk:paged-v22 \
  --live-reconnect-mining --paged-market-only \
  --output "$market_run/report.json" --logs "$market_run/peers"
```

The test submits signed offers through the node pool, uses two makers at the best bid, sells one lot and cancels an old bid by ID. A fifth node checks the finalized order sequence and reconciles the SILT and alpha held in custody. The wallet readers decode that node's pinned responses. [Node rehearsal](sdk_paged_market.py) · [Wallet check](sdk_wallet_paged_book.mjs) · [Independent custody reader](../clients/sdk_market_custody.py)
