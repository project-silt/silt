# Stake your SILT

**Staking** means locking up your SILT behind a validator you trust. You earn a share of the new SILT that validator receives. All new SILT goes to the validators who run the chain and the people who back them by staking. This page takes you from nothing to staking: install the wallet, get SILT, stake.

You can try every step on the [testnet](https://testnet.siltapp.io) first.

## 1. Install the Silt Wallet

The Silt Wallet is a browser extension that holds your SILT. Add it to Chrome from the [Chrome Web Store](https://chromewebstore.google.com/detail/fcmfhgmiphdbhaokkjjegclchhpkonib). It works on the testnet and on Silt.

1. Choose **Add to Chrome** on the [Chrome Web Store listing](https://chromewebstore.google.com/detail/fcmfhgmiphdbhaokkjjegclchhpkonib).
2. Choose **Create a new wallet** and set a password of at least 8 characters. Write down the **24 recovery words** in order, keep them private, then choose **Verify recovery words**. They are the only way to restore the account. Don't choose **Back up later** before you receive SILT.
3. Open **Receive** and copy your address. It starts with `5`.

![Silt Wallet 4.3 Portfolio: your accounts on the left, your SILT balance with Send, Receive, Swap and Trade SILT, and your tokens below](images/wallet-portfolio.png)

## 2. Get SILT

- **On the testnet:** connect the wallet to [testnet.siltapp.io](https://testnet.siltapp.io) and use the [testnet faucet](https://testnet.siltapp.io/#/faucet) to get free test SILT. Test SILT has no value.
- **If you have SILT from mining:** it is in your mining account, so don't look for it in a new account. Import your recovery words or backup file first: [moving an older account](archive-wallet-3.md).
- **Otherwise, on mainnet:** receive SILT from someone who already holds some.

## 3. Stake

1. On **Portfolio**, under **Tokens**, select **SILT**, then the round lightning button beside its name ("Stake"). You can also hover over the SILT row and press **Stake**.
2. In the **Staking** window, enter an amount or press **Max**. The minimum is 1 SILT. Keep a little SILT unstaked to pay network fees.
3. On the **Validator** line, press the button (it says **Select validator** until you choose one). Search by name, then pick a validator. Each row shows the total staked, the number of stakers, what the validator keeps ("Keeps 0%") and whether it is **Active**. You pick one validator with your first stake, and later stakes go to the same one.
4. Select **Review**, check the amount, the validator and the SILT fee, then select **Stake** under **Confirm staking**. One signature stakes your SILT and backs your validator.

![The Staking window: asset, account, amount, validator, unstaking period and network fee](images/wallet-stake.png)

![The Select validator list, with total staked, number of stakers, what each validator keeps and whether it is Active](images/wallet-validators.png)

When you're done, **Portfolio** shows your staked SILT. Early on, the window shows "Not meaningful yet" for the yearly return, because little SILT is staked.

## Unstake

On **Portfolio**, hover over the SILT row and press **Unstake**, then **Unstake** under **Confirm unstaking**. The wallet always unstakes all of your SILT stake, so there is no amount to enter. It takes effect at once ("Unstaking period: Instant"), unless the account has been a chain validator in the last 28 daily reward rounds. To back a different validator, unstake, then stake again.

## When you start earning

Rewards are counted in daily rounds (24 hours each) and paid out every day by a payout service. You don't need to claim them. Your stake counts from the next round. If you stake in the last 4 hours of a round, it counts from the round after that.

People who stake can't lose their SILT to a validator's mistakes (a penalty called slashing), and can take their SILT back at any time. Unstaking during a round reduces that round's reward by the share of your stake you remove; the rest of your stake earns normally. Rewards cut by unstaking, or not paid out within about 84 days, aren't lost: they're added to the rewards of a round about 84 days later, for everyone staking then. [How staking works](silt-consensus.md)

## Your Silt address

Your Silt address starts with `5`. Share it to receive SILT.

Only send to Silt addresses. Bittensor, Polkadot and many exchanges also use addresses that start with `5`. SILT sent to one of those is lost for good. If an address has never been used on Silt, the wallet asks you to confirm it came from a Silt wallet.

## Keep your phrase safe

- Never reuse a recovery phrase from another chain.
- Never share your recovery phrase with anyone. Nobody from Silt will ask for it.
