# Day 1: stake when Silt v2 goes live

Silt v2 starts at block 400,001, planned for December 19, 2026. From then on, all new SILT goes to chain validators and the people who nominate them. Here's how to be staking from the first day.

## Before December 19: hold SILT in a Silt v1 account

Mine or hold your SILT in a Silt v1 account made with today's tools: [siltcli 1.0.0rc5](join.md#install-siltcli-optional) or [Silt Wallet 3.x](browser-wallet.md). Keep its recovery phrase or backup file safe. You'll need it on launch day.

**Silt Wallet 4.1 is coming before December 19; install it when it's released** (being built). Silt Wallet 3 can only connect to `rpc.siltnetwork.org`, so it stops showing balances when that address switches to Silt v2 on December 19. Your keys and recovery phrases are not affected. Import them into Silt Wallet 4.

Silt Wallet 4 is out now on the [Chrome Web Store](https://chromewebstore.google.com/detail/fcmfhgmiphdbhaokkjjegclchhpkonib) (Firefox coming soon). You can install it early and import your account to check the address. It can't send or stake until Silt v2 starts on December 19, so keep using Silt Wallet 3 or siltcli to send SILT until then.

## Launch day: open your account in Silt Wallet 4

1. Install Silt Wallet 4 from the [Chrome Web Store](https://chromewebstore.google.com/detail/fcmfhgmiphdbhaokkjjegclchhpkonib). Firefox is coming soon. If you already imported your account early, skip to [Stake](#stake).
2. Choose **Import an account**, then **Silt v1 phrase**. If you have a Silt Wallet 3.x backup file instead, choose **3.x backup file**.
3. Enter the same 24 words, or choose the same backup file and type its password.

You get the same address with the same balance. Silt v2 carries over every account that held SILT, a pending mining reward or a bond at block 400,000.

## Stake

1. Open the **Stake** tab.
2. Enter an amount. The minimum is 1 SILT. Keep a little SILT unstaked to pay network fees.
3. Tick the validator.
4. Select **Review: stake, then nominate**, and confirm both steps. Step 1 stakes your SILT. Step 2 nominates the validator.

![The Stake tab with 50 SILT entered and the validator ticked](images/day1-stake-form.png)

![Step 1 of 2: review the stake, then confirm and sign](images/day1-stake-review.png)

When both steps are done, the Stake tab shows your stake and the validator you nominate.

![The Stake tab after staking: 50 SILT staked, nominating 1 validator](images/day1-staking-summary.png)

## When you start earning

Nominations count from the next 24-hour era. Stake on day 1 to earn from era 1.

Nominators are never slashed and can unstake anytime. If you unstake partway through an era, you give up that era's reward. [How Silt v2 staking works](silt-consensus.md)

## Two kinds of Silt address

Accounts made with Silt Wallet 4 have an address that starts with `silt_`. Accounts from before Silt v2 (Silt Wallet 3 or the v1 command-line tool) keep their address that starts with `5`. Both work the same way: you can send to, receive at, stake and trade from either one.

## Only send to Silt addresses

Some other networks also use addresses that start with `5`, such as Bittensor, Polkadot and many exchanges. Silt can't use those. SILT sent to one is lost for good, like sending bitcoin to an address on a different network. When you ask someone for their address, ask for their Silt address. If they use Silt Wallet 4, it starts with `silt_`.

## Keep your phrase safe

- Never reuse a recovery phrase from another chain.
- Never share your recovery phrase with anyone. Nobody from Silt will ask for it.
