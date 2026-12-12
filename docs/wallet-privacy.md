# Silt Wallet privacy

Effective December 14, 2026 (Silt Wallet 4.3). Project Silt publishes Silt Wallet for Chrome and Firefox. You can create or restore an account offline, watch a public address, or connect to a Silt node to read balances and submit transactions.

## On your device

The extension stores account names, public addresses, network settings and pending transaction references in your browser profile. When you create or import an account with a private key, the wallet protects its signing material in a local encrypted vault. Passwords unlock the vault or a backup on your device. Recovery words and signing keys stay on your device. A watch-only account stores the public address you enter and its label.

You can remove accounts in the wallet or clear the extension's local data by uninstalling it. Keep a recovery phrase or encrypted backup and its password before removing an account with a private key. An exported backup remains wherever you saved it until you delete it.

If you press Copy the words while creating an account, the browser asks whether the wallet may read and change what you copy. If you allow it, the wallet checks your clipboard once, 60 seconds later, and clears it if the recovery phrase is still there. It then gives the permission back. It doesn't store or send what it finds. If you refuse, or close the browser before the 60 seconds are up, the words stay on the clipboard until you clear it. Other apps can read what you copy, and clipboard history or sync may keep a copy that the wallet can't clear.

## When you connect

Connecting lets the wallet send queries to the selected node. Those queries can identify the public addresses you view, including watched addresses and, while you import a recovery phrase, the two addresses it holds, and the balances, staking positions or market activity you request. Opening Activity or Stake sends the selected public address to siltapp's history service (`siltapp.io`, or `testnet.siltapp.io` on the testnet), which lists that address's public transactions and rewards. Opening the portfolio, a subnet or a trade asks the same service for market prices and history. For an account from Silt v1, Activity also asks the Silt history API at `rpc.siltnetwork.org` for its activity before block 400,001. Transactions sent from this wallet are remembered in your browser too. A lookup can associate an address with your connection. Your account label and vault password stay in the browser.

The wallet connects to the Silt node you choose in Settings, over an encrypted `wss://` connection unless the node runs on your computer. To recognise the real Silt mainnet, the wallet downloads a small signed file from `siltnetwork.org` and from GitHub (`raw.githubusercontent.com`). These requests carry no address or account. The history services use encrypted connections. Project Silt runs the endpoint through a public relay hosted by DigitalOcean. The relay and its network provider can see connection details such as an IP address and connection times. The published relay and wallet gateway configurations omit per-request access logs. Infrastructure providers may keep their own operational or security records. If you choose a node on your computer, the extension sends its requests to that local endpoint. [DigitalOcean privacy policy](https://www.digitalocean.com/legal/privacy-policy)

## Sites you connect

Silt Wallet runs a small script only on siltapp.io and its testnet and localnet sites, so those pages can ask the wallet for something. A site gets nothing until you connect it. Then it sees the public addresses of the accounts you choose and the network you're on, and it can ask you to approve a transaction, which you review in the wallet. A site never sees your keys, recovery words or password. Connected sites are listed in Settings → Connected sites, where you can disconnect them. The wallet sends no data to a site you haven't connected.

## Transactions on a public ledger

When you approve a transfer, stake or order, the wallet signs it locally and sends the signed transaction to the node. The network can relay it to other nodes. An included transaction records its public accounts, amounts, action and signature on the chain. Anyone can read and retain those records. Deleting your browser data leaves the public history intact.

## Data use and contact

The extension uses wallet data to provide the wallet features you choose. It contains no advertising, sends no usage analytics or crash reports to a tracking service, and does not read the websites you browse. Project Silt does not sell wallet data or use it for advertising, creditworthiness or lending. Its use of data complies with the Chrome Web Store User Data Policy, including the Limited Use requirements, and Mozilla's add-on policies. [Chrome Web Store User Data Policy](https://developer.chrome.com/docs/webstore/program-policies/limited-use/)

For questions about this policy, contact the maintainers through the wallet support page. That page is public. Keep personal details, recovery words, private keys, backup files and passwords out of support reports. [Wallet support](https://github.com/project-silt/wallet/issues)
