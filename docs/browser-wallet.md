# Silt Wallet

Silt Wallet is a browser extension for holding SILT and subnet tokens, staking and trading in the Alpha Market. Built from Talisman, it keeps accounts in a password-protected vault shared by the toolbar popup and the full-page dashboard. Creating or restoring an account works offline. Reading a balance or submitting a transaction requires a connection to a Silt node.

Create an ML-DSA-65 Silt account to receive SILT or alpha on Silt. A password encrypts the local vault and the recovery phrase restores the key. An old Bittensor recovery phrase belongs in its original wallet.

## Install the extension and create an account

1. In Brave, open `brave://extensions`. In Chrome, open `chrome://extensions`. Enable **Developer mode**, choose **Load unpacked**, and select the folder containing the built `manifest.json`. Use the wallet identified in the signed chain release for mainnet. The wallet’s default local build writes `apps/extension/dist/chrome-mv3` inside the wallet repository, or `tools/silt-wallet/apps/extension/dist/chrome-mv3` in a recursive chain checkout. If you built this workspace’s local wallet with `--output ../../dist/silt-wallet` from the wallet directory, select `dist/silt-wallet` in the chain workspace. For a source checkout, build it for the intended network first. [Verify a release](../packages/silt-testnet/RELEASE-MANIFEST.md) · [Wallet build guide](../tools/silt-wallet/SILT.md)
2. In the welcome tab, select **Get Started**. Choose a password and confirm it. This password unlocks the vault on this browser profile.
3. To follow an existing mining wallet, choose **Watch a Silt address**, paste the public receiving address from `siltcli wallet show`, and give it a name. To create a signing account, choose **Create a new account** and back up its 24 recovery words. Anyone with those words can restore the account and spend from it.
4. Open **Receive** and copy the address under **Receive on Silt**. The same address receives SILT and subnet alpha. In the toolbar popup choose **Fullscreen** to open the dashboard in a tab. These actions work offline. The portfolio can show a dash for the balance until the node is reachable.
5. In the popup choose **More → Lock Wallet**. Reopen it and enter your password to unlock. To rehearse recovery, use a second practice browser profile, load the same extension, make a new vault password and choose **Restore Silt recovery phrase**. Compare the complete receiving address with the first profile before funding either one.

For an unpacked installation, verify the release and replace or rebuild the files in the same directory, click **Reload** on the existing Silt Wallet extension card and reopen the dashboard. This installation uses manual updates. Back up the recovery phrase before replacing a profile or removing the extension.

## Choose the account that holds your funds

| Starting point | Wallet action | How to recover or use it |
| --- | --- | --- |
| New Silt account | **Create a new account** | The 24 Silt recovery words recreate its ML-DSA-65 receiving address. |
| Existing Silt browser account | **Restore Silt recovery phrase** or **Import encrypted Silt backup** | For a backup, select **Choose backup file**, pick the exported JSON and check its filename. Enter the password you used when you exported that file, then select **Restore account**. |
| Moving from Bittensor | **Create a new account** | Share the new Silt receiving address. Your Finney account and balances stay on Finney. |
| Wallet created with siltcli | Choose **Watch a Silt address** during setup or under **Add Account** | Paste the public Silt address from `wallet show`. The CLI holds the signing key. CLI key files and browser backups use different formats. |

A watch-only account can inspect the ledger and share a receiving address. Its **Send** control is disabled. For a signing account, its individual account menu offers encrypted backup export. Keep recovery words, backups, keys and passwords out of messages and support screenshots. [CLI accounts](siltcli.md)

## Connect to a network

In the mainnet wallet, open the gear in the Silt portfolio. **Silt mainnet** shows the HTTPS endpoint and the genesis hash pinned when the wallet was built. Compare that hash with the verified chain release and select **Connect network**. The wallet checks the node before displaying balances. An unavailable endpoint or a different genesis stops the connection.

To use your own node on this computer, choose **Personal localnet** for port 9944 or **Custom local node** for another loopback port. Compare its genesis hash with the startup output. The wallet saves the accepted hash separately for each endpoint. An address has a separate balance on each chain.

For the five-node private launcher, run `./silt-testnet up` and use the local-network extension build. In the portfolio settings, select **Private testnet**, choose the `browser-wallet.json` file printed by your launcher and click **Connect network**. Obtain this public profile through a trusted channel. It identifies the chain and pins the observer's ML-DSA-65 certificate. The extension negotiates TLS 1.3 with X25519MLKEM768 before sending RPC data. The wallet includes this client.

After the operator rotates the observer certificate, the saved connection fails authentication. Choose the new launcher profile, check the endpoint and genesis, select **Replace the saved RPC certificate with the one in this profile** and reconnect. The wallet retains the new pin across restarts. A different genesis at the same private endpoint is rejected. [Private launcher](../packages/silt-testnet/PRIVATE-NETWORK.md#connect-a-wallet-or-worker) · [Finalized transfer after rotation](../substrate/localnet/verified-v37-private-browser-rotation.json)

During PoW, the wallet can display provisional mining balances. Use siltcli to run a miner or bond as a validator candidate. The browser’s transaction forms open after the first finalized NPoS block. [Mine and nominate with siltcli](siltcli.md) · [Chain launch](launch.md)

## Send and pay a fee with alpha

Open **Send**, choose the asset, paste a Silt receiving address and enter the amount. To try an alpha-funded fee, use an account holding the alpha, choose **Subnet token** under **Fee source** in the fee options, then enter the **Fee token**. For example, a GAMMA holder can send GAMMA with zero SILT when there is sufficient spendable GAMMA for the transfer and fee, and buyers have placed funded GAMMA bids.

Review the amount to send, maximum alpha that can be sold for the fee, minimum sale price, quoted SILT change and expiry. If a fee quote is unavailable, the wallet stops before asking for a signature. With a usable quote, enter the vault password and choose **Sign and submit**. Follow the receipt until finalization. If the quote expires or the book changes, review the new terms. [Alpha Market fees](alpha-markets.md#pay-network-fees-with-alpha)

## Read the portfolio

| Page | What you can do |
| --- | --- |
| **Assets** | See your free balance, validator self-bond, nominations, total pending mining rewards and the amount and block of the next unlock. Hover or focus the information icon beside a balance for its definition. An unbonding row appears only when funds are queued. |
| **Markets** | Select an alpha/SILT trading pair to see its funded bids and asks. **Buy now** quotes the available asks for your quantity and shows the highest price you will sign for. **Place bid** and **Place ask** let you post at a chosen price. **Cancel order** releases the unfilled funds after finalization. |
| **Staking** | Select SILT to nominate a chain validator or unstake. Unstaking a nomination makes its SILT spendable in the included transaction. A validator’s own exit must leave the required funded candidates available. Select an alpha token to inspect a subnet validator's commission, delegate alpha, or unstake alpha into your spendable balance. |
| **Rewards** | Review miner emissions and task bounties in the selected subnet's token for the finalized block range shown. **Lower bound** means the wallet could confirm only part of the range. The figures apply to that range. |
| **Plans** | Choose an alpha token and **Set purchase plan**. Review the percentage of future SILT staking earnings, maximum SILT price per whole alpha and per-purchase SILT spending cap. Confirm once to authorize the chain to run the plan while the wallet is closed. Unspent SILT returns at settlement. **Cancel purchase plan** ends future buys. |

A subnet stake buys a share of its validator’s alpha balance. Dividend payments can increase the value of that share. The amount available to unstake is rounded down to whole grains. To leave a subnet validator entirely, enter `all` under **Unstake subnet alpha**. The redeemed alpha returns to the same account. With SILT available for the fee, this also works when the trading pair has no funded bids.

Mining and chain validation run in a separate node process. A miner can direct its block rewards to the wallet address shown under **Receive**. [Mine and nominate with siltcli](siltcli.md)

Each side of the market opens with its first 16 funded orders. **Size on page** adds the orders at that price on the displayed page. A price may continue onto the next page. Choose **Next** under Bids, Asks or your own orders to browse that list at the displayed block. Returning to the first page resumes live updates. One immediate buy looks through up to 1,024 asks and can fill up to 256 orders. Your own asks count toward the search and are skipped for payment. To cancel a known order without paging through your offers, choose **Cancel order → Enter order ID**. The wallet checks current ownership, price and remaining quantity before signing.

The extension build instructions, release inventory and third-party notices accompany the fork. [Source and build guide](../tools/silt-wallet/SILT.md)
