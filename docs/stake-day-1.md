# Stake your SILT

> **Opens December 19.** Staking on mainnet starts with Silt v2 on December 19. Until then, you can try every step on the [testnet](https://testnet.siltapp.io).

**Staking** means locking up your SILT behind a validator you trust. You earn a share of the new SILT that validator receives. All new SILT goes to the validators who run the chain and the people who back them by staking. This page takes you from nothing to staking: install the wallet, get SILT, stake.

## 1. Install the Silt Wallet

The Silt Wallet is a browser extension that holds your SILT. Add it to Chrome from the [Chrome Web Store](https://chromewebstore.google.com/detail/fcmfhgmiphdbhaokkjjegclchhpkonib). It works on the testnet now and connects to Silt by itself on December 19. Firefox soon.

1. Choose **Add to Chrome** on the [Chrome Web Store listing](https://chromewebstore.google.com/detail/fcmfhgmiphdbhaokkjjegclchhpkonib).
2. Choose **Create a Silt account**. Write down the **24 recovery words** in order and keep them private. They are the only way to restore the account.
3. Open **Receive** and copy your address. It starts with `silt_`.

## 2. Get SILT

- **On the testnet:** connect the wallet to [testnet.siltapp.io](https://testnet.siltapp.io) and use its faucet to get free test SILT. Test SILT has no value.
- **On mainnet:** receive SILT from someone who already holds some.

## 3. Stake

1. Open the **Stake** tab.
2. Enter an amount. The minimum is 1 SILT. Keep a little SILT unstaked to pay network fees.
3. Tick the validator you want to back.
4. Select **Review: stake, then nominate**, and confirm both steps. Step 1 stakes your SILT. Step 2 backs the validator you ticked (the wallet calls this "nominating").

![The Stake tab with 50 SILT entered and the validator ticked](images/day1-stake-form.png)

![Step 1 of 2: review the stake, then confirm and sign](images/day1-stake-review.png)

When both steps are done, the Stake tab shows your stake and the validator you back.

![The Stake tab after staking: 50 SILT staked, nominating 1 validator](images/day1-staking-summary.png)

## When you start earning

Rewards are paid in daily rounds (24 hours each). Your stake counts from the next round.

People who stake can't lose their SILT to a validator's mistakes (a penalty called slashing), and can take their SILT back at any time. If you unstake partway through a round, you give up that round's reward. [How staking works](silt-consensus.md)

## Only send to Silt addresses

Silt addresses made with the Silt Wallet start with `silt_`. Some other networks also use addresses that start with `5`, such as Bittensor, Polkadot and many exchanges. Silt can't use those. SILT sent to one is lost for good, like sending bitcoin to an address on a different network. When you ask someone for their address, ask for their Silt address.

## Keep your phrase safe

- Never reuse a recovery phrase from another chain.
- Never share your recovery phrase with anyone. Nobody from Silt will ask for it.
