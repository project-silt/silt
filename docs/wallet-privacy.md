# Silt Wallet privacy

Effective with Silt Wallet 4.5.2 (January 2027). Project Silt publishes Silt Wallet for Chrome. You can create or restore an account offline, watch a public address, or connect to a Silt node to read balances and submit transactions.

## On your device

The extension stores account names, public addresses, network settings and pending transaction references in your browser profile. When you create or import an account with a private key, the wallet protects its signing material in a local encrypted vault. Passwords unlock the vault or a backup on your device. Recovery words and signing keys stay on your device. A watch-only account stores the public address you enter and its label.

While the wallet's window is open, it reads the address of the tab you are on, to show which site it is and whether that site is connected. It reads it again if the page changes, and when you connect the site or change its accounts. When you allow Silt Console, it reads that tab's address once more, to reload the page, even if the window has closed by then. Otherwise it doesn't read it while the window is closed. The address stays in your browser.

You can remove accounts in the wallet or clear the extension's local data by uninstalling it. Keep a recovery phrase or encrypted backup and its password before removing an account with a private key. An exported backup remains wherever you saved it until you delete it.

If you press Copy the words, the wallet puts your recovery phrase on the clipboard, as any copy does. It can't read your clipboard and doesn't clear it, so clear it yourself after pasting. Other apps can read what you copy, and clipboard history or sync may keep a copy.

## When you connect

Connecting lets the wallet send queries to the selected node. Those queries can identify the public addresses you view, including watched addresses and, while you import a recovery phrase, the address it holds, and the balances, staking positions or market activity you request. Opening the portfolio, a subnet or a trade asks siltapp's market service (`siltapp.io`, or `testnet.siltapp.io` on the testnet) for market prices and history. Those requests carry no address or account. To show Activity (transfers in and out, trades, staking and staking rewards), the wallet sends the public addresses of your accounts, watched ones included (from 4.5.0), to the same service, which reads their history from the public chain. It asks for all of your accounts together, from your connection, while Activity is open, so the service can tell that those addresses belong to the same person. Transactions sent from this wallet are also remembered in your browser, so a new one shows at once. A lookup can associate an address with your connection. The vault password stays in the browser, and so do your account names, unless you connect a site (below).

The wallet connects to the Silt node you choose in Settings, over an encrypted `wss://` connection unless the node runs on your computer. To recognise the real Silt mainnet, the wallet downloads a small signed file from `siltnetwork.org` and from GitHub (`raw.githubusercontent.com`). These requests carry no address or account. The market service uses encrypted connections. Project Silt runs the endpoint through a public relay hosted by DigitalOcean. The relay and its network provider can see connection details such as an IP address and connection times. The published relay and wallet gateway configurations omit per-request access logs. Infrastructure providers may keep their own operational or security records. If you choose a node on your computer, the extension sends its requests to that local endpoint. [DigitalOcean privacy policy](https://www.digitalocean.com/legal/privacy-policy)

## Sites you connect

Silt Wallet runs a small script only on siltapp.io and testnet.siltapp.io, so those pages can ask the wallet for something. From 4.5.1 it can also run that script on Silt Console (console.siltapp.io and console.testnet.siltapp.io), but only after you allow it there: you open the wallet on a Console page and press Allow Silt Console, and Chrome asks you to confirm. Console then uses the same connect step and gets the same data as siltapp.io, nothing more. You can remove that access at any time in Chrome's settings for the extension or by disconnecting Console in the wallet; the script then stops running there. A site gets nothing until you connect it. Then it sees the public addresses and names of the accounts you choose and the network you're on, and it can ask you to approve a transaction, which you review in the wallet. A site never sees your keys, recovery words or password. Connected sites are listed in Settings → Connected sites, where you can disconnect them. From 4.5.2 a site can also disconnect itself, for example when you press its Disconnect button; the wallet then forgets that site's connection. The wallet sends no data to a site you haven't connected.

## Transactions on a public ledger

When you approve a transfer, stake or order, the wallet signs it locally and sends the signed transaction to the node. The network can relay it to other nodes. An included transaction records its public accounts, amounts, action and signature on the chain. Anyone can read and retain those records. Deleting your browser data leaves the public history intact.

## Data use and contact

The extension uses wallet data to provide the wallet features you choose. It contains no advertising, sends no usage analytics or crash reports to a tracking service, and does not read the websites you browse. Project Silt does not sell wallet data or use it for advertising, creditworthiness or lending. Its use of data complies with the Chrome Web Store User Data Policy, including the Limited Use requirements. [Chrome Web Store User Data Policy](https://developer.chrome.com/docs/webstore/program-policies/limited-use/)

For questions about this policy, contact the maintainers through the wallet support page. That page is public. Keep personal details, recovery words, private keys, backup files and passwords out of support reports. [Wallet support](https://github.com/project-silt/wallet/issues)
