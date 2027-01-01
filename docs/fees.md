# Fees

Every fee on Silt is paid in SILT. Fees are fixed: they don't rise when the network is busy. This page shows what common actions cost, what a deposit is, and which actions are free.

Keep a little SILT in any account that transacts. An account that holds only subnet tokens can't pay a fee.

## What common actions cost

These are real quotes from the live network on January 1, 2027 (upgrade 511), for a normal Silt Wallet account. The wallet and siltcli always show the exact fee before you sign.

| Action | Fee in SILT |
| --- | ---: |
| Send SILT | 0.00033 |
| Send a subnet token | 0.00039 |
| Stake SILT and choose a validator (one signature) | 0.00073 |
| Stake more SILT | 0.00055 |
| Start unstaking SILT | 0.0020 |
| Take out unstaked SILT | 0.00070 |
| Change your validator | 0.00054 |
| Stake a subnet token | 0.00063 |
| Unstake a subnet token | 0.0011 |
| Place an order on the Alpha Market | 0.019 |
| Change an order | 0.018 |
| Cancel an order | 0.00056 |
| Add a proxy | 0.00033 |
| Register a subnet (the fee only) | 0.0020 |
| Register a hotkey on a subnet (the fee only) | 0.0013 |
| Announce a coldkey swap (the fee only) | 0.022 |
| Finish a coldkey swap | 0.0070 |
| Swap a hotkey on every subnet (the fee only) | 0.17 |

Choosing more than one validator, or a longer transaction, costs slightly more.

**Why does placing an order cost more?** One order can match many other orders in a single step. The fee covers the most work the chain may have to do.

## Costs on top of the fee

Some actions also use up SILT. You don't get this back.

| Action | Cost in SILT |
| --- | --- |
| Register a subnet | At least 1. The price doubles after each registration, then falls over time. [How it works](subnet-guide.md) |
| Register a hotkey on a subnet | That subnet's current registration price |
| Announce a coldkey swap | 0.1 for each announcement |
| Swap a hotkey | 0.1 on every subnet at once, or 0.001 on one subnet |

There is no trading fee. You pay only the network fee above.

## Deposits you get back

A deposit is SILT set aside while something of yours takes up space on the chain. It stays yours, and it returns when you remove the thing.

| What it is for | Deposit in SILT | When it returns |
| --- | --- | --- |
| An open order | 0.01 | When it fills or you cancel it |
| Proxies | 0.093 for the first, 0.033 for each one after | When you remove them |
| A multisig proposal | 0.132, plus 0.032 for each signature it needs. A 2-of-3 is 0.196. | When it is carried out or cancelled |

## Actions with no fee

Subnet work has no fee: setting weights, committing and revealing them, and publishing a miner's or validator's network address. To stop abuse, one account can make at most 8 free transactions every 20 blocks (about a minute).

## Who gets the fees

All fees go to the staking reward pot and are paid to chain validators and the people who nominate them. No fee is burned.

## Smallest balance

An account needs at least 0.0000005 SILT (500 grains). If its balance falls below that, the rest is lost.

## How a fee is worked out

For developers. A fee has two parts, and there is no multiplier:

- **Work.** 0.00025 grains for each picosecond of computing time the call declares, including the signature check. 1 SILT is 1,000,000,000 grains.
- **Size.** Half a grain for each byte up to 16,384 bytes, then 25 grains for each byte above that. A normal transaction is about 5,500 bytes, mostly its post-quantum signature.

A tip is accepted but gives no priority, so leave it at 0. To quote an exact fee, send the signed transaction to `payment_queryInfo`. Don't write fees into your code, because an upgrade can change them. [Exchange integration](exchange-integration.md#fees-silt-only)

**Why are fees fixed?** A fixed fee is simple, and you know the price before you sign. Silt isn't busy enough yet to need prices that rise with demand. Operators can add that later if it is needed. [How Silt changes after sudo ends](after-sudo.md)
