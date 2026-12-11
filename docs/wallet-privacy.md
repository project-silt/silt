# Silt Wallet privacy

Effective December 10, 2026 (Silt Wallet 4.0). Project Silt publishes Silt Wallet for Chrome and Firefox. You can create or restore an account offline, watch a public address, or connect to a Silt node to read balances and submit transactions.

## On your device

The extension stores account names, public addresses, network settings and pending transaction references in your browser profile. When you create or import an account with a private key, the wallet protects its signing material in a local encrypted vault. Passwords unlock the vault or a backup on your device. Recovery words and signing keys stay on your device. A watch-only account stores the public address you enter and its label.

You can remove accounts in the wallet or clear the extension's local data by uninstalling it. Keep a recovery phrase or encrypted backup and its password before removing an account with a private key. An exported backup remains wherever you saved it until you delete it.

## When you connect

Connecting lets the wallet send queries to the selected node. Those queries can identify the public addresses you view, including watched addresses, and the balances, staking positions or market activity you request. Opening Activity → Mainnet history sends the selected public account ID to the Silt v1 history API at `rpc.siltnetwork.org` until launch day, and at `v1-rpc.siltnetwork.org` from launch day. Silt v2 activity comes from Siltapp's own API. Transactions sent from this wallet are remembered in your browser so Activity can list them. A lookup can associate an address with your connection. Your account label and vault password stay in the browser.

The wallet connects to the Silt node you choose in Settings, over an encrypted `wss://` connection unless the node runs on your computer. The v1 history API (`rpc.siltnetwork.org` until launch day, `v1-rpc.siltnetwork.org` from launch day) uses an encrypted connection. Project Silt runs the endpoint through a public relay hosted by DigitalOcean. The relay and its network provider can see connection details such as an IP address and connection times. The published relay and wallet gateway configurations omit per-request access logs. Infrastructure providers may keep their own operational or security records. If you choose a node on your computer, the extension sends its requests to that local endpoint. [DigitalOcean privacy policy](https://www.digitalocean.com/legal/privacy-policy)

## Sites you connect

Silt Wallet runs a small script only on siltapp.io, its testnet and localnet sites, and pages served from your own computer, so those pages can ask the wallet for something. A site gets nothing until you connect it. Then it sees the public addresses of the accounts you choose and the network you're on, and it can ask you to approve a transaction, which you review in the wallet. A site never sees your keys, recovery words or password. Connected sites are listed in Settings → Connected sites, where you can disconnect them. The wallet sends no data to a site you haven't connected.

## Transactions on a public ledger

When you approve a transfer, stake or order, the wallet signs it locally and sends the signed transaction to the node. The network can relay it to other nodes. An included transaction records its public accounts, amounts, action and signature on the chain. Anyone can read and retain those records. Deleting your browser data leaves the public history intact.

## Data use and contact

The extension uses wallet data to provide the wallet features you choose. It contains no advertising, sends no usage analytics or crash reports to a tracking service, and does not read the websites you browse. Project Silt does not sell wallet data or use it for advertising, creditworthiness or lending. Its use of data complies with the Chrome Web Store User Data Policy, including the Limited Use requirements, and Mozilla's add-on policies. [Chrome Web Store User Data Policy](https://developer.chrome.com/docs/webstore/program-policies/limited-use/)

For questions about this policy, contact the maintainers through the wallet support page. That page is public. Keep personal details, recovery words, private keys, backup files and passwords out of support reports. [Wallet support](https://github.com/project-silt/wallet/issues)
