# Stake your SILT

> **Opens December 19.** Staking on mainnet starts with Silt on December 19. Until then, you can try every step on the [testnet](https://testnet.siltapp.io).

**Staking** means locking up your SILT behind a validator you trust. You earn a share of the new SILT that validator receives. All new SILT goes to the validators who run the chain and the people who back them by staking. This page takes you from nothing to staking: install the wallet, get SILT, stake.

## 1. Install the Silt Wallet

The Silt Wallet is a browser extension that holds your SILT. Add it to Chrome from the [Chrome Web Store](https://chromewebstore.google.com/detail/fcmfhgmiphdbhaokkjjegclchhpkonib). It works on the testnet now and connects to Silt by itself on December 19. Firefox soon.

1. Choose **Add to Chrome** on the [Chrome Web Store listing](https://chromewebstore.google.com/detail/fcmfhgmiphdbhaokkjjegclchhpkonib).
2. Choose **Create a new wallet** and set a password of at least 8 characters. Write down the **24 recovery words** in order, keep them private, then choose **Verify recovery words**. They are the only way to restore the account. Don't choose **Back up later** before you receive SILT.
3. Open **Receive** and copy your address. It starts with `silt_`.

![Silt Wallet 4.3 Portfolio: your accounts on the left, your SILT balance with Send, Receive, Swap and Trade SILT, and your tokens below](images/wallet-portfolio.png)

## 2. Get SILT

- **On the testnet:** connect the wallet to [testnet.siltapp.io](https://testnet.siltapp.io) and use its faucet to get free test SILT. Test SILT has no value.
- **If you already have SILT from before launch:** don't look for it in a new account. Import your recovery words or backup file first: [moving an older account](archive-wallet-3.md).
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

Rewards are counted in daily rounds (24 hours each) and reach you when someone sends that round's payout. Anyone can do it with **Pay out rewards** in the wallet, which looks at the last 14 rounds. A round not paid out within 84 rounds is lost. Your stake counts from the next round. If you stake in the last 4 hours of a round, it counts from the round after that.

People who stake can't lose their SILT to a validator's mistakes (a penalty called slashing), and can take their SILT back at any time. If you unstake partway through a round, the part you unstaked earns nothing for that round. [How staking works](silt-consensus.md)

## Only send to Silt addresses

Silt addresses made with the Silt Wallet start with `silt_`. Some other networks also use addresses that start with `5`, such as Bittensor, Polkadot and many exchanges. Silt can't use those. SILT sent to one is lost for good, like sending bitcoin to an address on a different network. When you ask someone for their address, ask for their Silt address.

## Keep your phrase safe

- Never reuse a recovery phrase from another chain.
- Never share your recovery phrase with anyone. Nobody from Silt will ask for it.
