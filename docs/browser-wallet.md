# Silt Wallet

**Add Silt Wallet to Chrome** from the [Chrome Web Store](https://chromewebstore.google.com/detail/fcmfhgmiphdbhaokkjjegclchhpkonib). Firefox soon. Guide: [Stake your SILT](stake-day-1.md).

Silt Wallet is a browser extension for holding SILT and subnet tokens, staking and trading in the Alpha Market. Built from Talisman, it keeps accounts in a password-protected vault shared by the toolbar popup and the full-page dashboard. Creating or restoring an account works offline. Reading a balance or submitting a transaction requires a connection to a Silt node. [Silt Wallet privacy policy](wallet-privacy.md)

Create a Silt account (it uses post-quantum keys, built to resist future quantum computers) to receive SILT or alpha on Silt. A password encrypts the local vault and the recovery phrase restores the key. An old Bittensor recovery phrase belongs in its original wallet.

## Two kinds of Silt address

Accounts made with the Silt Wallet have an address that starts with `silt_`. It also has a form that starts with `5`. Both mean the same account, and you can send to, receive at, stake and trade from either one.

## Only send to Silt addresses

Some other networks also use addresses that start with `5`, such as Bittensor, Polkadot and many exchanges. Silt can't use those. SILT sent to one is lost for good, like sending bitcoin to an address on a different network. When you ask someone for their address, ask for their Silt address. If they use the Silt Wallet, it starts with `silt_`.

## Install the extension and create an account

1. Open the [Chrome Web Store listing](https://chromewebstore.google.com/detail/fcmfhgmiphdbhaokkjjegclchhpkonib) and choose **Add to Chrome**. Pin the Silt Wallet icon to the toolbar.
2. In the welcome tab, select **Get Started**. Choose a password and confirm it.
3. Choose **Create a Silt account**. Reveal the **24 recovery words**, record them privately in order, select **I saved my recovery phrase**, and answer the backup check. The new account uses post-quantum keys. Someone who knows the recovery words can restore and spend from it.
4. Open **Receive** and copy the address under **Receive on Silt**. The same address receives SILT and subnet alpha. In the toolbar popup choose **Fullscreen** to open the dashboard in a tab. These actions work offline. The portfolio can show a dash for the balance until the node is reachable.
5. In the popup choose **More → Lock Wallet**. Reopen it and enter your password to unlock. To rehearse recovery, use a second practice browser profile, load the same extension, make a new vault password and choose **Restore a recovery phrase**. Compare the complete Silt address with the first profile before funding either one.

![Silt Wallet 4.3 Portfolio](images/wallet-portfolio.png)

The store updates the wallet for you. Back up the recovery phrase before replacing a profile or removing the extension.

## Choose the account that holds your funds

| Starting point | Wallet action | How to recover or use it |
| --- | --- | --- |
| New Silt account | **Create a Silt account** | The 24 Silt recovery words recreate its Silt address. |
| Existing Silt browser account | **Restore a recovery phrase** or **Import encrypted Silt backup** | Restore with the phrase, or supply the encrypted Silt JSON and its backup password. The new vault has its own password. |
| Moving from Bittensor | **Create a Silt account** | Share the new Silt address. Your Finney account and balances stay on Finney. |

A watch-only account can inspect the ledger and share a Silt address. To send funds from that address, restore its recovery phrase or encrypted backup as a signing account. For a signing account, its individual account menu offers encrypted backup export. Keep recovery words, backups, keys and passwords out of messages and support screenshots.

## Wallet colours

Open **Settings → Appearance** to choose the wallet's colours: Estuary, Opal or Lagoon.

![Settings, Appearance: Estuary, Opal and Lagoon](images/wallet-appearance.png)

## Connect to a network

The wallet connects to Silt mainnet automatically and checks the node against its pinned genesis hash before showing balances. If balances fail to load, choose **Retry**. Open **Silt Network** to see which network is selected.

For a chain you run locally, open **Silt Network → Advanced**. Choose **Personal localnet** for port 9944, **Private testnet** for port 19945, or **Custom local node** for another loopback endpoint. Enter the genesis hash from your node’s startup output and choose **Connect local node**. Each chain has its own balances. To switch back, open **Silt Network** and choose **Use Silt mainnet**.

The wallet signs transactions only on chains that already have confirmed blocks. [Mainnet account history](https://siltapp.io/#accounts)

## Send SILT or alpha

Open **Send**, choose the asset, choose a saved Silt account or paste a Silt address and enter the amount. The network fee is paid in SILT, including when you send alpha, so keep a little SILT in the account. Review the amount, the SILT fee and the total. If the account's SILT can't cover the fee, the wallet stops before asking for a signature. Enter the vault password and choose **Sign and submit**, then follow the receipt until it is confirmed. [Keep a little SILT for fees](alpha-markets.md#keep-a-little-silt-for-fees)

**What you see when you send.** These checks are being built into Silt Wallet; the wallet today shows an earlier version of the warning.

1. An address that starts with `silt_`: no extra step.
2. An address that starts with `5` that Silt already knows (one that has sent something on Silt): a small green mark next to it, "✓ Silt account".
3. An address that starts with `5` that has never been used on Silt: a stop screen before the review, titled **This address has never been used on Silt**: "If it came from Bittensor, Polkadot or an exchange, SILT sent to it is lost for good and can't be recovered. Silt addresses from the Silt Wallet start with `silt_`." You must tick "I've checked this address comes from a Silt wallet" before you can choose **Continue**. **Go back** is the default. If the wallet can't check the chain (an error or a timeout), it treats the address as never used on Silt.
4. A `tao_` address: blocked. "That's a Bittensor address. Ask for their Silt address instead." An address from another network, such as a Polkadot address starting with `1`, a raw hex ID or an Ethereum-style `0x` address: blocked. "That's an address on another network. Ask for their Silt address instead." The wallet never converts these into a `5` address.
5. A typo in a `silt_` address: "This address has a typo: its check digits don't match. Copy it again."

The same checks apply to SILT and alpha sends, to staking rewards paid to another account, to child hotkeys and to adding a proxy, because giving rewards or control to an address nobody can use loses them. They apply on every path, not just the Send screen: requests from websites and dApps, and transfers wrapped inside batch, proxy or multisig calls, however deeply nested.

If a request's recipient can't be read, the wallet refuses it: "This call's recipient can't be read. Silt Wallet can't check who this pays, so it won't sign it." There is no Continue.

## Read the portfolio

The wallet has three tabs at the top: **Portfolio**, **Activity** and **Settings**. **Portfolio** shows your accounts on the left. **All Accounts** adds them together, or select one account to see just its balance. Under the balance are **Send**, **Receive**, **Swap** and **Trade SILT**, and below them your tokens: SILT first, then each subnet token you hold with its price in SILT. **Activity** lists incoming and outgoing SILT and subnet-token transfers for the selected account. Open a transfer to check the sender, amount, block and chain status.

| Where | What you can do |
| --- | --- |
| **Portfolio** | **Free balance** is available to spend. **Bonded** is a validator’s own stake. **Nominated** is SILT backing a validator. Unbonding appears when the chain reports a queued amount. Hover over or focus the information icon for a definition. |
| **Swap** and **Trade SILT** | **Swap** trades SILT for a subnet token or back. Choose **Now, best price** to buy from the cheapest funded offers, or **At my price** to leave your own offer on the book. Select a token to open its subnet page, with the price chart, buy and sell form and your orders. See [The Alpha Market](alpha-markets.md). |
| **Stake** (on a subnet page and in Portfolio) | Stake SILT behind a validator you trust, or take it back (SILT staking starts on December 19). Select an alpha token to inspect a subnet validator's commission, delegate alpha, or unstake alpha into your spendable balance. |

A subnet stake buys a share of its validator’s alpha balance. Dividend payments can increase the value of that share. The amount available to unstake is rounded down to whole grains. To leave a subnet validator entirely, enter `all` under **Unstake subnet alpha**. The redeemed alpha returns to the same account. With SILT available for the fee, this also works when the trading pair has no funded bids.

From December 19, new SILT goes to the validators who run the chain and the people who stake behind them. Rewards are paid in SILT; Silt v2 has no automatic alpha buying. [Staking rewards](tokenomics.md#staking-rewards)

Each side of the market opens with its first 16 funded orders. **Size on page** adds the orders at that price on the displayed page. A price may continue onto the next page. Choose **Next** under Bids, Asks or your own orders to browse that list at the displayed block. Returning to the first page resumes live updates. One immediate buy looks through up to 1,024 asks and can fill up to 256 orders. Your own asks count toward the search and are skipped for payment. To cancel a known order without paging through your offers, choose **Cancel order → Enter order ID**. The wallet checks current ownership, price and remaining quantity before signing.

The extension build instructions, release inventory and third-party notices accompany the fork. [Source and build guide](../tools/silt-wallet/SILT.md)
