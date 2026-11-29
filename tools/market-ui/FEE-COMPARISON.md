# How low could Silt's transaction fee go?

**10,000 grains (0.00001 SILT) is a candidate for a localnet trial.** The native runtime currently charges 1,000,000 grains (0.001 SILT) for an economic transaction. The candidate is 100 times cheaper and close to the Polkadot Hub transfer sample below as a share of eventual supply. A supply comparison gives us a starting price. The cost of verifying a signature, matching orders and storing an open order determines how much traffic Silt can sustain at that price. [Silt fee definition](../../substrate/runtime/src/economy.rs) · [Silt issuance cap](../../substrate/election/src/lib.rs)

## Comparison on November 29, 2026

The last column is the fee divided by the maximum supply, multiplied by one trillion. It measures what fraction of all the tokens one transaction costs. Early circulating supply, purchasing power and validator operating costs can differ substantially between chains.

| Network | Basis | Fee in native tokens | Maximum supply | Parts per trillion |
| --- | --- | ---: | ---: | ---: |
| Polkadot Hub | Median of 7 finalized transfers | 0.0008808355 DOT | 2,100,000,000 DOT | 0.419445 |
| Kusama Hub | Median of 3 finalized transfers | 0.000060163624 KSM | Uncapped | — |
| Aleph Zero native L1 | Runtime quote for one transfer | 0.000029521214 AZERO | 520,000,000 AZERO | 0.056772 |
| Silt | Current runtime fee | 0.001 SILT | 21,000,000 SILT | 47.619048 |
| Silt | Proposed localnet trial | 0.00001 SILT | 21,000,000 SILT | 0.476190 |

The two Hubs share security with their respective NPoS networks. The fee observations come from transfers on the Hubs themselves. Kusama's continuing inflation gives it no fixed maximum for the denominator. Aleph Zero uses validator nomination and its own finality protocol. [Polkadot supply and denominations](https://developers.polkadot.com/wiki/learn/learn-DOT/) · [Kusama inflation and NPoS](https://developers.polkadot.com/wiki/kusama/kusama-inflation/) · [Aleph Zero staking](https://docs.alephzero.org/aleph-zero/use/stake/staking-basics) · [AZERO cap](https://alephzero.org/utility-and-economics)

### Finalized fee receipts

Both samples start at 21:34:00 UTC. The Polkadot range ends at 21:35:12 and the Kusama range ends at 21:35:36. For every block in each inclusive range, select signed, successful top-level `balances.transferKeepAlive` and `balances.transferAllowDeath` calls with zero tip and a `transactionPayment.TransactionFeePaid` event. Read the event's second field, the actual native fee, and confirm the third field, the tip, is zero. These short windows describe the observed transfers only. [Parity REST API](https://docs.parity.io/tools/polkadot-rest-api/)

| Hub | Inclusive finalized blocks | Matching fees, sorted, in smallest units | Example receipt |
| --- | --- | --- | --- |
| Polkadot | [23,775,245–23,775,289 (45 blocks)](https://polkadot-hub-rest-api.parity.io/v1/blocks?range=23775245-23775289) | 8,808,355 (four transfers), 8,958,355, 9,008,355, 9,255,301 | [Block 23,775,263, extrinsic 2](https://polkadot-hub-rest-api.parity.io/v1/blocks/23775263/extrinsics/2) |
| Kusama | [24,434,890–24,434,935 (46 blocks)](https://kusama-hub-rest-api.parity.io/v1/blocks?range=24434890-24434935) | 59,946,022, 60,163,624 (two transfers) | [Block 24,434,893, extrinsic 2](https://kusama-hub-rest-api.parity.io/v1/blocks/24434893/extrinsics/2) |

One DOT contains 10 billion plancks. One KSM contains one trillion plancks. Dividing each median by its chain's unit count gives the fee in the comparison table. [Polkadot and Kusama unit conversions](https://developers.polkadot.com/wiki/learn/learn-DOT/)

### Reproduce the Aleph Zero quote

At finalized block **158,440,305**, the Foundation's native L1 node quoted **29,521,214** of its smallest units (12 decimals) for `balances.transfer_keep_alive` of 1 AZERO. This is an estimate for a 146-byte sr25519 transaction with a 64-block mortal era, nonce 0 and tip 0. The command uses a placeholder signature for sizing and only queries the runtime. Historical replay requires a node retaining state at the supplied hash. [Foundation mainnet endpoint](https://docs.alephzero.org/aleph-zero/build/front-end-app-smart-contract-interaction)

```sh
curl -fsS https://ws.azero.dev \
  -H 'Content-Type: application/json' --data-binary @- <<'JSON'
{
  "jsonrpc": "2.0",
  "id": 1,
  "method": "payment_queryInfo",
  "params": [
    "0x41028400d43593c715fdd31c61141abd04a99fd6822c8558854ccde39a5684e7a56da27d0100000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000150300000503008eaf04151687736326c9fea17e25fc5287613693c912909cb226aa4794f26a48070010a5d4e8",
    "0xf68100b8a349dfdcfb25cd72da20b009c8341892ed49292268cbfb53fc4ff339"
  ]
}
JSON
```

The response reported `class: normal`, `ref_time: 170798000`, `proof_size: 3593` and `partialFee: "29521214"`. A second query at the same block using `TransactionPaymentApi_query_info` returned the same fee.

## What would justify changing Silt's fee?

In the localnet order-book rehearsal, buying 0.001 VEC at 1.02 SILT per VEC and another 0.001 VEC at 1.04 cost 0.00206 SILT before fees. One signed order filled both levels. The current 0.001 SILT fee added about 48.5% to the purchase cost. A 0.00001 SILT fee would add about 0.49% to the same trade. These are local test prices. [Recorded localnet book](verified-depth.json)

Run the current and trial prices against the same localnet workload. Measure transaction inclusion and finality at ordinary and peak traffic, signature-verification cost and block bytes with Silt's supported signing formats, and how quickly storage grows when users repeatedly place and cancel orders. Include trades that cross many price levels and users who pay their fee by selling subnet tokens into bids. Verify the exact grain charge and refunded change, including the empty-book case. A public testnet trial is justified if those measurements leave capacity for ordinary users at the lower price.
