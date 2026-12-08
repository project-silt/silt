# Notices for the Silt fork of Subtensor

## Subtensor

This repository is a fork of [opentensor/subtensor](https://github.com/opentensor/subtensor),
licensed under the Apache License, Version 2.0 (see `LICENSE`).

## Stellar Decentralized Exchange (design credit)

The order book in `pallets/orderbook` (`pallet-silt-orderbook`) follows the design of the
**Stellar Decentralized Exchange (SDEX)**, built into the Stellar ledger by the
**Stellar Development Foundation**. stellar-core is licensed under the Apache License,
Version 2.0. Silt borrows design ideas only: offers as ledger entries, rational prices,
execution at the resting offer's price, price-time priority, rounding in favour of the resting
offer, removal of offers too small to trade, a per-call work limit and a refundable per-offer
reserve. **No Stellar code is copied.** The pallet is an independent Rust/FRAME implementation.

- SDEX overview: <https://developers.stellar.org/docs/learn/encyclopedia/sdex>
- stellar-core: <https://github.com/stellar/stellar-core>
