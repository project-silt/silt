# The Alpha Market

The Alpha Market is Silt's on-chain exchange. Each subnet token has one trading pair against SILT, for example GAMMA/SILT and VECTOR/SILT (GAMMA and VECTOR are example names). Each pair has its own order book within the same market. A bid on GAMMA/SILT offers SILT to buy GAMMA. An ask offers GAMMA for sale. The chain reserves the offered funds when an order is placed, and a match transfers them between the buyer and seller. In Silt, every network fee is paid in SILT.

Participants supply the bids and asks. There are no liquidity pools or protocol deposits. New SILT pays for chain security. When a pair has no funded orders on the opposite side, a trader can post an offer and wait for a counterparty.

Each subnet has a permanent number (its **netuid**) and an alpha ticker. If someone gives you a subnet number, look up its ticker, then select that ticker in Markets. Each registration creates an empty alpha/SILT order book. The first trade can take place when a buyer and seller agree on a price and quantity. To try a quote, open the trading simulation and choose a pair. It uses recorded practice orders. [Open the trading simulation](https://localnet.siltapp.io/#trade) · [Why order books](network.md#why-order-books-instead-of-pools)

**Order book details.** One book per alpha against SILT, funded offers and no pools. Prices are exact ratios. Each open offer holds a small refundable deposit (as on Stellar). There is no trading fee. An order that crosses more offers than one block can handle is partly filled instead of rejected. Network fees are SILT only: you can't pay a fee by selling alpha, and there are no fee sponsors. Each open offer holds a refundable deposit of 0.01 SILT, the smallest offer is 0.001, an account can have at most 64 open offers, and one order crosses at most 32 offers before the rest is partly filled.

**Staking what you buy.** Alpha you buy is free unless you tell the chain to stake it. Name a validator on the order, or choose an auto-stake validator for the subnet once, and everything you buy there is staked to that validator automatically, so it starts earning dividends right away. Unstaking is instant.

## Make your first trade

1. In the Silt Wallet, open **Portfolio** and choose **Swap**. Choose the account that pays, SILT as the token you spend, and the subnet token you want. Both sides quote prices in SILT per whole token.
2. Pick how to trade. **Now, best price** buys from the cheapest funded offers from other accounts, and shows the average price and the network fee. This needs enough offers for the whole amount. **At my price** lets you name your own price and leave an offer on the book.
3. Select **Review**. The next screen shows what you spend, about what you get, the network fee and any refundable deposit. Select **Confirm Swap** and sign.
4. Check the finalized receipt in **Activity**. An open offer reserves the unfilled amount or its SILT. Cancel it to release the remaining funds. A signed cancellation can race another person's fill.

![The Swap screen: spend 0.5 SILT, get about 0.232 ORCA, with price impact and fee](images/wallet-swap.png)

![The review screen before you confirm: the order, the account and network, the fee and the total with deposit](images/wallet-swap-review.png)

To see a market before you trade, select a token in **Portfolio**. Its subnet page shows the price, 24-hour volume, a chart, a **Buy** and **Sell** form, and your transactions.

![A subnet page: the price chart, buy and sell form, your positions and the validators list](images/wallet-subnet.png)

A quote describes the book at a particular block. Others can trade before the chain includes the transaction. If the full quantity is no longer available within the signed price limit, the purchase fails. An included transaction can still incur its network fee. [Browser wallet guide](browser-wallet.md)


## Read prices, quantities and depth

One SILT and one whole alpha each contain 1,000,000,000 grains of their respective asset. A transfer can use a single grain. Prices are quoted in SILT per whole alpha.

Suppose these asks are open when you buy 1 GAMMA.

| Ask price in SILT per GAMMA | GAMMA available | GAMMA bought | SILT spent |
| --- | ---: | ---: | ---: |
| 0.10 | 0.75 | 0.75 | 0.0750 |
| 0.11 | 1.00 | 0.25 | 0.0275 |
| **Total** | | **1.00** | **0.1025** |

The highest price you accept is 0.11, so the buy requires up to 0.11 SILT plus its fee. Matching at the makers' prices returns the unused 0.0075 SILT. If you cap the price at 0.10, only 0.75 GAMMA is within reach. A full-fill order at that price fails. A normal limit bid can take the available 0.75 and leave a bid for 0.25.

**Depth** is the quantity available at each price. The last trade can be old. To estimate what you can sell now, add the funded bids from the highest price down to the lowest price you accept. A last trade at 0.10 offers no exit at 0.10 once those bids are gone. Silt skips or removes crossing orders from the same account to prevent trading with yourself. Trades between different addresses can still share an owner, so volume alone cannot establish independent demand.


## Keep a little SILT for fees

Every transaction, including placing or cancelling an order, pays its network fee in SILT. Keep a little SILT in any account that trades. A bid already needs SILT to fund it. An account that holds only alpha can't place an ask until it has SILT for the fee, so send it a small amount of SILT first. The wallet shows the fee before you sign and stops if the account's SILT can't cover it.

**Why?** A market price is easy to push when little is traded, so a fee rule that reads it can be gamed. In Silt fees are SILT only and the alpha price drives no chain rule. [Fees are paid in SILT](network.md#fees-are-paid-in-silt)


## Orders available to applications

| Operation | What you authorize |
| --- | --- |
| Limit offer | Trades now at the best available prices within your limit and rests the remainder. Orders at the same price fill oldest first. |
| Passive offer | Trades only against a strictly better price. A matching price on the other side can remain open. |
| Immediate order | Trades now within the price limit and returns the remainder. Set the minimum fill to zero to allow no fill, or to the full quantity to require all of it. |
| Cancel or replace | The offer owner can cancel the remainder or replace the offer in one transaction. A successful replacement that rests gets new time priority. A failed replacement keeps the original order. |

A buy on GAMMA/SILT uses one book. Stellar's order books informed this design. [Stellar order books](https://developers.stellar.org/docs/learn/fundamentals/liquidity-on-stellar-sdex-liquidity-pools)

## How many orders fit in a pair?

**A better bid can enter even when many bids are already open.** The new buyer gets the place its price deserves. Every earlier trader keeps their funded order and its original time priority. The same rule applies to asks. At an equal price the oldest order fills first. Orders are stored in small pages as each pair grows. The wallet shows the first page, offers navigation to deeper prices and lists the account's own orders separately. All pages in one view refer to the same finalized block. Each new offer occupies chain storage; its owner funds the order and pays a transaction fee.

## Pay for a subnet service

A provider can price a service in the subnet's own alpha, and the buyer pays it in alpha. The network fee for that payment is separate and is paid in SILT, so the buyer needs a little SILT as well.
