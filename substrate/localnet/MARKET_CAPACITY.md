# Alpha Market capacity in SDK v21

Each pair stores up to 1,024 resting offers per side. Each execution leg can settle up to 256 standing orders in price and time order. One large funded offer can serve a trader in a single match. Fee conversion, exact payments and signed minimum fills keep their usual price and amount protection. A full side keeps accepting trades against its resting offers. New resting orders wait until space is available. Small long-lived offers can occupy places on a busy pair. [Public market guide](../../docs/alpha-markets.md#how-many-orders-fit-in-a-pair) · [Runtime](../runtime/src/market.rs)

## Complete block measurements

The fixture registered three pairs with funded SILT burns, settled objective tasks to issue the alpha, and placed 6,144 orders through the runtime. Each pair held 1,024 bids and 1,024 asks. On each measured trade leg the taker owned the first 768 orders. The remaining 256 orders had distinct, funded counterparties. The benchmark constructed this funded parent snapshot directly using runtime calls. Its setup operations did not pass through earlier signed blocks. The parent state contained 16 elected chain validators and 1,024 reward recipients. Each measured block included the 16 signatures for its parent and the signed user calls.

The release Wasm from the Linux operator image imported six alternative blocks from that same parent. The replay checked the native-authored state root on every repetition. It also checked successful user receipts, aggregate SILT bid collateral, alpha liabilities and the recipient's exact net delivery. In the two-pair payment with an alpha-funded fee, **768 orders filled** across three books. In the six-trade block each side of all three books fell from 1,024 orders to 768, for **1,536 fills**.

| Block contents | Median import | Slowest of 24 | Encoded storage proof | Reserved execution time |
| --- | ---: | ---: | ---: | ---: |
| Transfer only | 108.4 ms | 403.0 ms | 811,406 bytes | 835.8 ms |
| Cancel | 91.4 ms | 101.2 ms | 926,738 bytes | 995.8 ms |
| Replace | 92.1 ms | 103.5 ms | 926,738 bytes | 1,155.8 ms |
| Buy from 256 asks | 122.8 ms | 138.4 ms | 948,214 bytes | 995.8 ms |
| Two-pair payment and book fee | 287.6 ms | 388.4 ms | 1,252,601 bytes | 1,315.8 ms |
| Six immediate trades across three pairs | 345.4 ms | 547.9 ms | 1,324,253 bytes | 1,821.4 ms |

The runtime reserves up to 2,500 ms of execution time and 16 MiB of proof space per block. Every measured block stayed inside its own declared time and proof reservations. This rehearsal uses an in-memory trie on one Apple Silicon host. It measures execution and proof size. Observing a three-second block cadence across different machines also requires disk persistence, peer propagation and certificate collection. The sample gives a measured launch configuration. The point at which a public market runs out of order places depends on the demand for that particular pair. [Machine-readable measurements](verified-sdk-v21-market-capacity.json) · [Weight policy](../runtime/src/sdk/weights.rs)

## Reproduce the measurement

From the checkout, build the operator image from these sources or use the exact v21 image being evaluated. Extract its release Wasm and run the native fixture and the independent Wasm replay. The fixture requires a fresh output path.

```sh
docker build -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:market-v21 .
market_dir=$(mktemp -d)
image_copy=$(docker create silt-sdk:market-v21)
docker cp "$image_copy:/usr/local/share/silt/runtime.wasm" "$market_dir/runtime.wasm"
docker rm "$image_copy"
SILT_CAPACITY_WASM="$market_dir/runtime.wasm" SILT_MARKET_FIXTURE="$market_dir/parent.scale" \
  cargo test --locked --manifest-path substrate/runtime/Cargo.toml --features sdk \
    --lib export_full_market_blocks -- --nocapture
SILT_MARKET_SAMPLES=24 cargo run --locked --manifest-path substrate/replay/Cargo.toml \
  --features sdk --example sdk_runtime -- \
  "$market_dir/runtime.wasm" --market-capacity "$market_dir/parent.scale"
```

The test uses temporary signing keys and local storage. The measured user calls pass through the normal block builder. Each alternative starts at the same parent and has a native-authored post-state root. [Fixture](../runtime/src/sdk/tests/market_capacity.rs) · [Verifier](../replay/examples/support/market_capacity.rs)
