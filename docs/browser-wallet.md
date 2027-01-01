# Silt Wallet

**Add Silt Wallet to Chrome** from the [Chrome Web Store](https://chromewebstore.google.com/detail/fcmfhgmiphdbhaokkjjegclchhpkonib). Guide: [Staking](stake-day-1.md).

Silt Wallet is a browser extension for holding SILT and subnet tokens, staking and trading in the Alpha Market. Built from Talisman, it keeps accounts in a password-protected vault shared by the toolbar popup and the full-page dashboard. Creating or restoring an account works offline. Reading a balance or submitting a transaction requires a connection to a Silt node. [Silt Wallet privacy policy](wallet-privacy.md)

Create a Silt account (it uses post-quantum keys, built to resist future quantum computers) to receive SILT or alpha on Silt. A password encrypts the local vault and the recovery phrase restores the key. An old Bittensor recovery phrase belongs in its original wallet.

## Your Silt address

Your Silt address starts with `5`. Share it to receive SILT.

Only send to Silt addresses. Bittensor, Polkadot and many exchanges also use addresses that start with `5`. SILT sent to one of those is lost for good. If an address has never been used on Silt, the wallet asks you to confirm it came from a Silt wallet.

## Install the extension and create an account

1. Open the [Chrome Web Store listing](https://chromewebstore.google.com/detail/fcmfhgmiphdbhaokkjjegclchhpkonib) and choose **Add to Chrome**. Pin the Silt Wallet icon to the toolbar.
2. In the welcome tab, select **Create a new wallet**. Choose a password of at least 8 characters, confirm it and select **Continue**.
3. The wallet makes your first account and shows its **24 recovery words**. Write them down privately, in order. Select **Verify recovery words** and choose them in order. Don't select **Back up later** before you receive SILT: the words are the only way to restore this account, and anyone who knows them can spend from it. The account uses post-quantum keys.
4. Open **Receive**, choose the account and select **Copy address**. The same address receives SILT and subnet alpha. In the toolbar popup choose **Fullscreen** to open the dashboard in a tab. These actions work offline. The portfolio can show a dash for the balance until the node is reachable.
5. In the popup choose **More → Lock wallet**. To rehearse recovery, use a second browser profile, choose **Import an existing wallet**, then **Recovery words**. Compare the complete Silt address with the first profile before you send SILT to it.

![Silt Wallet 4.3 Portfolio](images/wallet-portfolio.png)

The store updates the wallet for you. Keep the recovery words before replacing a profile or removing the extension.

Mined SILT before Dec 19? You can import your v1 account in Silt Wallet.

## Choose the account that holds your funds

| Starting point | Wallet action | How to recover or use it |
| --- | --- | --- |
| New Silt account | **Add account → New → New Silt account** | Its own 24 recovery words. Each new account has different words: back up every one. |
| Existing Silt account | **Add account → Import → Recovery words**, or **Backup file** for a file saved in an older version of the wallet | The recovery words, or the backup file and its password. |
| Moving from Bittensor | **Create a new wallet** | Share the new Silt address. Your Bittensor account and balances stay on Bittensor. |

A watch-only account can show an account's SILT but can't send it. To send, import that account's recovery words. **There is no backup file for accounts made in Silt Wallet: the 24 recovery words are the only backup.** Only accounts carried over from the earlier chain offer **Export as JSON**. Keep recovery words, backups and passwords out of messages and screenshots.

## Wallet colours

Open **Settings → Appearance** to choose the wallet's colours: Estuary, Opal or Lagoon.

![Settings, Appearance: Estuary, Opal and Lagoon](images/wallet-appearance.png)

## Connect to a network

The wallet uses the Silt testnet until mainnet is live, then switches to mainnet by itself. It accepts mainnet only if the chain matches a small file signed with Silt's release key. To see or change the network, open **Settings → Network**.

For a chain you run yourself, open **Settings → Network** and choose **Local node** (port 9944), or fill in **Your own node**: the node address and the expected genesis hash from your node's startup output, then **Save network**. Each chain has its own balances. To switch back, choose **Silt mainnet**.

The wallet accepts Silt mainnet only once it has confirmed blocks. [Mainnet account history](https://siltapp.io/#accounts)

## Send SILT or alpha

Open **Send**, choose the asset, choose a saved Silt account or paste a Silt address and enter the amount. The network fee is paid in SILT, including when you send alpha, so keep a little SILT in the account. Review the amount, the SILT fee and the total. If the account's SILT can't cover the fee, the wallet stops before asking for a signature. Select **Review**, check the address, the amount and the fee, then select **Send**. The wallet doesn't ask for your password again, so lock it when you leave your computer. Then follow the receipt until it is confirmed. [Keep a little SILT for fees](alpha-markets.md#keep-a-little-silt-for-fees)

**What you see when you send.** Silt Wallet checks the address before it asks for a signature:

1. A `5…` address that Silt already knows (it has sent something on Silt, or held SILT on the first Silt chain): a small green mark next to it, "✓ Silt account".
2. A `5…` address that Silt has never seen (it has never signed a transaction on Silt and didn't come from the first Silt chain; a balance doesn't count, because anyone can send SILT to any address): a stop screen before the review: "Silt hasn't seen this address before. If it came from Bittensor, Polkadot or an exchange, SILT sent to it is lost for good." You must tick "I've checked this address comes from a Silt wallet" before you can choose **Continue**. No setting skips the tick, and it clears if you change the address. **Go back** is the default. If the wallet can't check the chain (an error or a timeout), it treats the address as one Silt hasn't seen.
3. A Bittensor address (`tao_…`): blocked. "That's a Bittensor address. Ask for their Silt address instead." An address from another network, such as a Polkadot address starting with `1` or any other `5…`-style address that isn't Silt's (SS58 prefix 42), a raw hex ID or an Ethereum-style `0x` address: blocked. "That's an address on another network. Ask for their Silt address instead." The wallet never converts these into a `5` address.
4. An address with a typo: "This address has a typo: its check digits don't match. Copy it again."

The review screen always shows the full `5…` address.

The same checks apply to SILT and alpha sends, to staking rewards paid to another account, to a new coldkey and to proxy delegates, because giving rewards or control to an address nobody can use loses them. Subnet and serving hotkey fields, such as the hotkey you register or serve with or stake to, and search boxes don't show the "Silt hasn't seen this address before" stop, because those hotkeys are often new. They still refuse addresses from other networks and tell you about a typo. Child hotkeys are switched off on Silt. The checks apply on every path, not just the Send screen: requests from websites and dApps, and transfers wrapped inside batch, proxy or multisig calls, however deeply nested.

If a request's recipient can't be read, the wallet refuses it: "This call's recipient can't be read. Silt Wallet can't check who this pays, so it won't sign it." There is no Continue.

## Read the portfolio

The wallet has three tabs at the top: **Portfolio**, **Activity** and **Settings**. **Portfolio** shows your accounts on the left. **All Accounts** adds them together, or select one account to see just its balance. Under the balance are **Send**, **Receive**, **Swap** and **Trade SILT**, and below them your tokens: SILT first, then each subnet token you hold with its price in SILT. **Activity** lists what you sent from this wallet in this browser. It doesn't show SILT you received: check the balance, or look up your address on [Siltapp](https://siltapp.io).

| Where | What you can do |
| --- | --- |
| **Portfolio** | Each token shows what is available and what is locked. Staked SILT counts as locked. |
| **Swap** and **Trade SILT** | **Swap** trades SILT for a subnet token or back. Choose **Now, best price** to buy from the cheapest funded offers, or **At my price** to leave your own offer on the book. Select a token to open its subnet page, with the price chart, buy and sell form and your orders. See [The Alpha Market](alpha-markets.md). |
| **Stake** | On **Portfolio**, stake SILT behind a validator, or take it back. To stake or unstake a subnet's tokens, open its subnet page and use **Stake** or **Unstake** under **My positions**. |

A subnet stake buys a share of its validator’s alpha balance. Dividend payments can increase the value of that share. The amount available to unstake is rounded down to whole grains. To leave a subnet validator, choose **Unstake** on that position and unstake all of it. The redeemed alpha returns to the same account. With SILT available for the fee, this also works when the trading pair has no funded bids.

Since mining ended at block 400,000, new SILT goes to the validators who run the chain and the people who stake behind them. Rewards are paid in SILT. [Staking rewards](tokenomics.md#staking-rewards)

An order can trade with at most 32 offers at once. **Now, best price** signs only the amount the book can fill and tells you what stays in your account. If your own offers are in the way, the chain cancels them, and the wallet warns you first. To cancel an open order, choose **Cancel order** next to it.

The extension build instructions, release inventory and third-party notices accompany the fork. [Source and build guide](../tools/silt-wallet/SILT.md)
