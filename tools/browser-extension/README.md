# Silt Wallet for Chromium

Silt Wallet runs as a popup or a full browser tab in Brave and Chrome. Select **Expand** at the top of the popup to open the current view with the same accounts and network. You can stake, trade on funded alpha/SILT order books, configure automatic purchases and check rewards in either view. Use the terminal to run a miner or operate a chain validator. [Personal localnet guide](../../packages/silt-testnet/PERSONAL-LOCALNET.md) · [siltcli guide](../../substrate/clients/SILTCLI.md)


This wallet supports Silt SDK v25 and reads miner rewards by the coldkey that owns the alpha. This includes work signed by a rotated hotkey and alpha directed into another validator’s stake. When reviewing an older v16 block it uses that block’s participant directory and marks the verified amount as a lower bound if the directory cannot identify a paid operator.

## Load the extension and connect

1. Start your personal localnet. Open your browser’s extensions manager, enable **Developer mode**, then choose **Load unpacked** and select the folder containing this README.
2. Open **Silt Wallet → Settings**. Choose **Connect network** with the default endpoint `http://127.0.0.1:9944`. The first local connection can discover the genesis hash. Each subsequent refresh checks it against the saved value.
3. For an operator-run testnet, enter its HTTPS RPC URL and published genesis hash. Approve the browser permission for that hostname. The endpoint supplies the account and market data shown in the wallet. Use a node you trust. If you recreate a localnet with a different genesis, check its identity, then explicitly replace the saved hash.

The popup refreshes every six seconds while open. During PoW, **Mined · provisional** identifies values from the current best mining branch. A reorganization can change them. During the handoff, the wallet waits for finality before showing NPoS state. Balances and funded bids and asks on one screen come from the same block.

**Updating a local install.** Once the new files are in the folder you originally loaded, open `brave://extensions` or `chrome://extensions`, choose **Reload** on the Silt Wallet card, then reopen the wallet. Settings shows the installed version. From v0.3 onward, **Settings → Open browser extensions** takes you to that screen. A Chrome Web Store installation can instead receive published versions automatically. Reloading preserves the accounts stored in the extension. [Chrome’s unpacked extension guide](https://developer.chrome.com/docs/extensions/get-started/tutorial/hello-world)

**Simple and Advanced.** Simple keeps spendable assets and nonzero staking balances visible. Advanced shows zero balances, lot size and token custody. The choice follows you between the popup and the expanded wallet. The popup keeps its navigation in view while longer screens scroll. A muted Rewards tab means the wallet found no current miner enrollment in the fully checked epoch subnets. You can still open earlier payouts.

## How the wallet covers a fee

The chain charges the network fee in SILT. Leave **Fee payment** on **Automatic** to use spendable SILT when it covers the fee plus any required SILT for the action. Otherwise the wallet quotes a sale of the selected subnet token into other accounts’ funded bids. The quote rounds up to a whole market lot, caps the amount sold and returns excess SILT to your balance. You can also select a fee token explicitly. When you withdraw alpha, the fee can come from the position you are redeeming. The signed review shows the maximum alpha sale, minimum price, expected change and expiry. The receipt shows the actual sale.

An empty book, your own bids alone, or insufficient eligible depth prevents a fee-funded submission. If the bids disappear after review, the original price and quantity limits still apply. Ordinary paid calls can consume their fee if the fee sale succeeds and the action then fails. Starting a native SILT nomination uses a different runtime call and requires a native fee. Buying alpha or posting a bid also requires SILT for the purchase itself. [Zero-SILT deposits, orders, withdrawals and plan setup](../../substrate/localnet/verified-browser-alpha-fees.json)

## Use an account

- **Create account** generates a new Silt key locally. Set a password of at least 12 characters. Use **Manage accounts → Save encrypted backup** and keep a copy of the backup and your password. Removing the extension or its browser profile deletes its local wallet data.
- **Watch address** accepts a prefix-42 public address or its 32-byte account ID. Paste the public address from your terminal to follow mining rewards without copying the key. Mature rewards appear in **Spendable balance**. The wallet labels the covered block range if the maturity window exceeds eight blocks.
- **Import wallet file** accepts either the encrypted JSON backup and its original password or a 32-byte `wallet.key` created by siltcli and a new encryption password.
- To use an extension-created account from the terminal, unlock it in **Manage accounts**, open **Export key for siltcli** and confirm the password to download the raw key. The exported file grants spending access. Keep it private. If you intend to bond with the personal launcher, create the operator account in the terminal first, then watch or import it in the browser.

**Use Bittensor account** imports an English sr25519 recovery phrase. Enter the same derivation path and phrase passphrase you used in your original wallet. Confirm that the **Linked Bittensor address** in Accounts matches your original. Spending with this key requires Silt SDK v16 through v27. **Create account** continues to create a quantum-resistant ML-DSA-65 key. Wallet files, phrases and passwords stay in the extension. Public account queries go to the selected RPC.

In **Manage accounts**, a linked key has two public addresses.

| When you want to… | Address to use |
| --- | --- |
| Receive SILT, alpha or mining rewards | Copy **Silt receiving address** from Wallet. Any Silt client can send here. |
| Identify a subnet worker in Bittensor tools | If you linked the worker’s hotkey, use **Linked Bittensor address**. This is the same hotkey address the miner or validator uses in its Bittensor wallet. A linked coldkey displays its own coldkey address. |
| Watch or fund that Bittensor identity from a compatible Silt client | Enter `bittensor:` followed by the full linked address. The client resolves it to the same Silt receiving account. |

The two addresses both start with 5. When sharing a plain address for a Silt payment, always copy the Silt receiving address. Both signing schemes support encrypted Silt Wallet backups. The sr25519 **Export key for siltcli** option writes a password-protected `wallet.key`, which **Import wallet file** can also open. [Finalized browser nomination using a Bittensor key](../../substrate/localnet/verified-browser-sr25519.json)

For mining alone, copy the public address from **Wallet** and run `./silt-localnet mine --to YOUR_PUBLIC_ADDRESS --until 8` from the repository. The miner needs only the public receiving address.

## Stake and check earnings

Open **Staking** once NPoS is finalized. Watch accounts can inspect positions. To submit a staking action, use a signing account and review the fee source.

- **SILT** shows elected chain validators and your active backing. Select a validator and choose **Stake** to share in its SILT rewards. To leave, choose **Unstake** and choose the nomination or validator self-bond you want to reduce. A partial validator exit must leave the network minimum bonded. A full exit ends candidacy. Keep signing while elected, especially on a one-validator chain that still needs a replacement. Return to **Unstake** after 32 blocks. When the election releases the backing, **Review collection** lets you sign to move the available amount to your wallet. Each of the two transactions has a fee. You can close the wallet during the wait or request more of your nomination while an earlier request is pending.
- **Subnet alpha** shows each validator’s commission and the alpha you earned with them. Choose **Unstake** to return part or all of that position to your spendable balance in one signed transaction. The redemption works with an empty order book when you can pay the fee in SILT.
- **Rewards** shows alpha the selected account earned for *doing work* in the selected subnet. The initial total covers up to 32 finalized blocks. Choose **Load earlier blocks** to extend that range or **Refresh** to move it forward. Task bounties appear separately. Owner payouts, staking dividends and trades are outside the miner total. If the chain retained only some payout details, the wallet labels the amount as a lower bound. A pruned node may require an archive RPC to read older blocks.

[Markets preview](../../substrate/localnet/browser-wallet-markets.png) · [Full-page staking preview](../../substrate/localnet/browser-wallet-staking.png) · [Miner rewards preview](../../substrate/localnet/browser-wallet-miner-rewards.png) · [Finalized browser staking receipts](../../substrate/localnet/verified-browser-workspace.json)

## Read an alpha order book

Open **Markets** and select a pair. Circulating supply excludes permanent alpha burns on SDK v15. Advanced shows gross issuance and cumulative burns for a subnet that has used its burn target. **All markets** shows funded bid and ask prices for the current page. The depth chart plots cumulative alpha quantity against bid and ask prices. Advanced shows how much alpha is spendable, staked or reserved, and how much SILT funds bids. Best bid and best ask show SILT per *whole* alpha. Size is the remaining funded quantity in alpha, combined at each price. For example, a bid for 0.1 VEC at 0.8 SILT per VEC represents 0.08 SILT. Market data also shows the smallest permitted lot. In v22 the table and chart summarize the first page of 16 orders on each side. A price level can continue onto the next page. Choose **Next** to read older or deeper orders at the same finalized block. An empty side has no funded bids or asks. The selected alpha’s spendable balance appears in **Wallet**. During early PoW the market list can be empty.

## Buy alpha or place a limit order

In **Markets**, select a ticker. A watch-only account can review a quote. To submit it, select a spending account in **Manage accounts** or import its local Silt wallet file.

- **Buy now** takes a quantity in alpha. The review shows the expected cost at current funded asks, the highest price you authorize, the maximum cost at that price and the network fee. It can use multiple price levels. The chain fills the entire quantity within the signed limit or rejects the order. On v22 a buy inspects up to 1,024 asks and fills up to 256 orders. It skips your own asks for payment while counting them toward the inspection limit.
- **Place bid** reserves SILT to buy alpha at your price. **Place ask** reserves alpha to sell at your price. Enter the size in alpha and the price in SILT per whole alpha. The wallet checks that the order can rest on the current book. If the book moves before inclusion, the order can fill at a better price. An unfilled remainder stays open.
- **Your open orders** shows your remaining quantities. **Cancel** reviews the remaining collateral. In v22, **Cancel by order ID** reviews a known order from anywhere in the book. Once cancellation finalizes, the chain returns what was still open. A fill that already finalized is settled.

Check the review, enter your wallet password and select **Sign and submit**. The popup can be closed after submission and reopened to track finality. The wallet can sell available alpha for the fee on SDK v11 through v27. Buy orders require spendable SILT for the order itself. An included transaction can incur the fee even if changed market conditions cause the order to fail. [Purchase review in Brave](../../substrate/localnet/browser-extension-trade-review.png) · [Finalized browser trades and refunds](../../substrate/localnet/verified-browser-markets.json)

## Configure purchases from staking earnings

Once NPoS has finalized and a subnet exists, open **Plans** and preview the terms. Watch-only accounts can review a plan. A signing account can set it up with SILT or an eligible alpha fee sale. Enter the ticker, percentage of future elected staking earnings, maximum SILT price per whole alpha and maximum SILT per purchase. Prices must map to an exact whole number of SILT grains per market lot. **Review plan** shows the actual lot price, fee, account, nonce and network. Enter the wallet password and choose **Sign and submit**. Each replacement or cancellation has a separate review and chain fee.

The chain reserves the selected share as eligible rewards arrive. On SDK v12 through v27, earnings accrue to stake backing validators whose checkpoint signatures are included. It buys from funded asks up to the limits and returns unused SILT. Reserved SILT from the previous plan returns to the account when a replacement or cancellation executes. After setup the chain runs the plan while your browser is closed.

Reopening the extension resumes tracking of a submitted transaction. A finalized receipt gives the block, fee and any dispatch error. **Stop tracking** only removes the local tracking record. An RPC node with retained historical state may be required to recover an old receipt. These controls support Silt SDK v11 through v27 purchase plans. The book and balance views also support SDK v10.

[View the funded VEC order book in Brave](../../substrate/localnet/browser-extension-orderbook.png) · [Recorded localnet checks](../../substrate/localnet/verified-browser-extension.json)
