# Silt Wallet

> **Founding practice software.** This guide uses the founding practice software; it will be rewritten for Silt Wallet v2 and siltcli v2 before launch. Features marked *founding software only* are not in Silt v2 at launch. In Silt v2, every network fee is paid in SILT.

**The new Silt Wallet is out** on the [Chrome Web Store](https://chromewebstore.google.com/detail/fcmfhgmiphdbhaokkjjegclchhpkonib). Firefox is coming soon. It can't send or stake until the next version of Silt starts on December 19, so keep Silt Wallet 3 for sending SILT until then.

**Using Silt Wallet 3?** It won't update itself. Keep your recovery phrase or backup file, then import it into the new wallet: same address, same balance. Silt Wallet 3 can only connect to `rpc.siltnetwork.org`, so it stops showing balances when that address switches to the next version on December 19. Your keys and recovery phrases are not affected. **Silt Wallet 4.1 is coming before December 19; install it when it's released** (being built). Guide: [Stake on day one](stake-day-1.md).

Silt Wallet is a browser extension for holding SILT and subnet tokens, staking and trading in the Alpha Market. Built from Talisman, it keeps accounts in a password-protected vault shared by the toolbar popup and the full-page dashboard. Creating or restoring an account works offline. Reading a balance or submitting a transaction requires a connection to a Silt node. [Silt Wallet privacy policy](wallet-privacy.md)

Create a Silt account (it uses post-quantum keys, built to resist future quantum computers) to receive SILT or alpha on Silt. A password encrypts the local vault and the recovery phrase restores the key. An old Bittensor recovery phrase belongs in its original wallet.

## Two kinds of Silt address

Accounts made with Silt Wallet 4 have an address that starts with `silt_`. Accounts from before Silt v2 (Silt Wallet 3 or the v1 command-line tool) keep their address that starts with `5`. Both work the same way: you can send to, receive at, stake and trade from either one.

## Only send to Silt addresses

Some other networks also use addresses that start with `5`, such as Bittensor, Polkadot and many exchanges. Silt can't use those. SILT sent to one is lost for good, like sending bitcoin to an address on a different network. When you ask someone for their address, ask for their Silt address. If they use Silt Wallet 4, it starts with `silt_`.

## Install the extension and create an account

1. Download the wallet ZIP, checksum, checksum signature and public key from the wallet release. Compare the public-key fingerprint with a copy obtained through an independent channel. Follow the release’s verification commands, then extract the verified ZIP. In desktop Chrome 131 or newer, open `chrome://extensions`, enable **Developer mode**, choose **Load unpacked**, and select the extracted folder containing `manifest.json`. [Latest signed wallet and verification commands](https://github.com/project-silt/wallet/releases/latest)
2. In the welcome tab, select **Get Started**. Choose a password and confirm it. To follow an existing mining account, choose **Watch a Silt address** when you reach account setup, paste its Silt address and open its portfolio. To create an account that can sign, continue below.
3. Choose **Create a Silt account**. Reveal the **24 recovery words**, record them privately in order, select **I saved my recovery phrase**, and answer the backup check. The new account uses post-quantum keys. Someone who knows the recovery words can restore and spend from it.
4. Open **Receive** and copy the address under **Receive on Silt**. The same address receives SILT and subnet alpha. In the toolbar popup choose **Fullscreen** to open the dashboard in a tab. These actions work offline. The portfolio can show a dash for the balance until the node is reachable.
5. In the popup choose **More → Lock Wallet**. Reopen it and enter your password to unlock. To rehearse recovery, use a second practice browser profile, load the same extension, make a new vault password and choose **Restore a recovery phrase**. Compare the complete Silt address with the first profile before funding either one.

For an unpacked installation, verify the release and replace or rebuild the files in the same directory, click **Reload** on the existing Silt Wallet extension card and reopen the dashboard. This installation uses manual updates. Back up the recovery phrase before replacing a profile or removing the extension.

## Choose the account that holds your funds

| Starting point | Wallet action | How to recover or use it |
| --- | --- | --- |
| New Silt account | **Create a Silt account** | The 24 Silt recovery words recreate its Silt address. |
| Existing Silt browser account | **Restore a recovery phrase** or **Import encrypted Silt backup** | Restore with the phrase, or supply the encrypted Silt JSON and its backup password. The new vault has its own password. |
| Moving from Bittensor | **Create a Silt account** | Share the new Silt address. Your Finney account and balances stay on Finney. |
| Wallet created with siltcli | Choose **Watch a Silt address** during setup or under **Add Account** | Paste the Silt address from `wallet show`. The account’s private key stays with the CLI. The encrypted backup import screen also links to the watch-only form. |

A watch-only account can inspect the ledger and share a Silt address. To send funds from that address, restore its recovery phrase or encrypted backup as a signing account. For a signing account, its individual account menu offers encrypted backup export. Keep recovery words, backups, keys and passwords out of messages and support screenshots. [CLI accounts](siltcli.md)

## Connect to a network

The released wallet connects to Silt mainnet automatically and checks the node against its pinned genesis hash before showing balances. If balances fail to load, choose **Retry**. Open **Silt Network** to see which network is selected.

For a chain you run locally, open **Silt Network → Advanced**. Choose **Personal localnet** for port 9944, **Private testnet** for port 19945, or **Custom local node** for another loopback endpoint. Enter the genesis hash from your node’s startup output and choose **Connect local node**. Each chain has its own balances. To switch back, open **Silt Network** and choose **Use Silt mainnet**.

During mining, watch-only and signing accounts can show free SILT and pending mining rewards. The released wallet signs transactions only on chains that already have confirmed blocks, so on mainnet it signs from the next version of Silt (December 19) onward. Until then, use siltcli to send SILT. [Mine SILT](join.md) · [siltcli](siltcli.md) · [Mainnet account history](https://siltapp.io/#accounts)

## Send SILT or alpha

Open **Send**, choose the asset, choose a saved Silt account or paste a Silt address and enter the amount. The network fee is paid in SILT, including when you send alpha, so keep a little SILT in the account. Review the amount, the SILT fee and the total. If the account's SILT can't cover the fee, the wallet stops before asking for a signature. Enter the vault password and choose **Sign and submit**, then follow the receipt until it is confirmed. [Keep a little SILT for fees](alpha-markets.md#keep-a-little-silt-for-fees)

*Founding software only:* this practice build also offers a **Fee source** option that sells alpha to pay the fee. Silt v2 removed it: fees are SILT only, because alpha-funded fees relied on a market price that is easy to push. [Why](network.md#fees-are-paid-in-silt)

**What you see when you send.** These checks are being built into Silt Wallet and siltcli; Silt Wallet 4.0.2 shows an earlier version of the warning.

1. An address that starts with `silt_`: no extra step.
2. An address that starts with `5` that Silt already knows (a v1 account, or one that has sent something on Silt v2): a small green mark next to it, "✓ Silt account".
3. An address that starts with `5` that has never been used on Silt: a stop screen before the review, titled **This address has never been used on Silt**: "If it came from Bittensor, Polkadot or an exchange, SILT sent to it is lost for good and can't be recovered. Silt addresses from Silt Wallet 4 start with `silt_`." You must tick "I've checked this address comes from a Silt wallet" before you can choose **Continue**. **Go back** is the default. If the wallet can't check the chain (an error or a timeout), it treats the address as never used on Silt.
4. A `tao_` address: blocked. "That's a Bittensor address. Ask for their Silt address instead." An address from another network, such as a Polkadot address starting with `1`, a raw hex ID or an Ethereum-style `0x` address: blocked. "That's an address on another network. Ask for their Silt address instead." The wallet never converts these into a `5` address.
5. A typo in a `silt_` address: "This address has a typo: its check digits don't match. Copy it again."

The same checks apply to SILT and alpha sends, to staking rewards paid to another account, to child hotkeys and to adding a proxy, because giving rewards or control to an address nobody can use loses them. They apply on every path, not just the Send screen: requests from websites and dApps, and transfers wrapped inside batch, proxy or multisig calls, however deeply nested.

If a request's recipient can't be read, the wallet refuses it: "This call's recipient can't be read. Silt Wallet can't check who this pays, so it won't sign it." There is no Continue.

siltcli shows the same text and requires `--yes-not-silt-checked` to send to an address that has never been used on Silt.

## Read the portfolio

Open **Recent transactions** for the selected account to see incoming and outgoing SILT and subnet-token transfers. Open a transfer to check the sender, amount, block and chain status. **All Accounts** lists your signing and watched accounts. Select one to inspect its balances and history.

| Page | What you can do |
| --- | --- |
| **Assets** | **Free balance** is available to spend. **Bonded** is a validator’s own stake. **Nominated** is SILT backing a validator. **Pending mining rewards** shows the total awaiting maturity and the next unlock amount and height. Unbonding appears when the chain reports a queued amount. Hover over or focus the information icon for a definition. |
| **Markets** | Select an alpha/SILT trading pair to see its funded bids and asks. **Buy now** quotes the available asks for your quantity and shows the highest price you will sign for. **Place bid** and **Place ask** let you post at a chosen price. **Cancel order** releases the unfilled funds after finalization. |
| **Staking** | On a local practice network running the founding software, select SILT to nominate a chain validator or unstake (*founding software only*; Silt v2 staking, with nominations and elections, is being built). Select an alpha token to inspect a subnet validator's commission, delegate alpha, or unstake alpha into your spendable balance. |
| **Rewards** | Review miner emissions and task bounties in the selected subnet's token for the confirmed block range shown. **Lower bound** means the wallet could confirm only part of the range. The figures apply to that range. |
| **Plans** (*founding software only*) | Not in Silt v2 at launch. Choose an alpha token and **Set purchase plan**. Review the percentage of future SILT staking earnings, maximum SILT price per whole alpha and per-purchase SILT spending cap. Confirm once to authorize the chain to run the plan while the wallet is closed. Unspent SILT returns at settlement. **Cancel purchase plan** ends future buys. |

A subnet stake buys a share of its validator’s alpha balance. Dividend payments can increase the value of that share. The amount available to unstake is rounded down to whole grains. To leave a subnet validator entirely, enter `all` under **Unstake subnet alpha**. The redeemed alpha returns to the same account. With SILT available for the fee, this also works when the trading pair has no funded bids.

On a practice network running the founding software, SILT staking rewards go to your free balance by default. A purchase plan (founding software only) can direct part of your future SILT rewards toward buying a selected subnet token. On mainnet, from December 19, SILT rewards go to validators and the people who back them by staking. Rewards are paid in SILT; Silt v2 has no automatic alpha buying. [Staking rewards](tokenomics.md#staking-rewards-from-block-400001)

Mining and chain validation run in a separate node process. A miner can direct its block rewards to the wallet address shown under **Receive**. [Mine with siltcli](siltcli.md)

Each side of the market opens with its first 16 funded orders. **Size on page** adds the orders at that price on the displayed page. A price may continue onto the next page. Choose **Next** under Bids, Asks or your own orders to browse that list at the displayed block. Returning to the first page resumes live updates. One immediate buy looks through up to 1,024 asks and can fill up to 256 orders. Your own asks count toward the search and are skipped for payment. To cancel a known order without paging through your offers, choose **Cancel order → Enter order ID**. The wallet checks current ownership, price and remaining quantity before signing.

The extension build instructions, release inventory and third-party notices accompany the fork. [Source and build guide](../tools/silt-wallet/SILT.md)
