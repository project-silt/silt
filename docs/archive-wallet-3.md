# Archive: Silt Wallet 3 and moving a v1 account

> **Archive: this describes the first chain, which ended at block 400,000.** [All pages for the first Silt chain](archive-v1.md)

For people who mined SILT or hold it from the first Silt chain, in Silt Wallet 3 or the v1 command-line tool. New users don't need this page: see [Staking](stake-day-1.md).

**Silt Wallet 3 stopped showing balances at launch (December 19).** It can only connect to `rpc.siltnetwork.org`, and that address switched to Silt v2 at launch (December 19). It won't update itself. Your keys and recovery phrases are not affected.

## Move your account to the new Silt Wallet

Keep your recovery phrase or backup file. Install the new Silt Wallet from the [Chrome Web Store](https://chromewebstore.google.com/detail/fcmfhgmiphdbhaokkjjegclchhpkonib) (it works on the test network and connects to Silt by itself), then import your account. You get the same address with the same balance. Every account that held SILT, a pending mining reward or a bond at the end of mining carries over.

1. Open the new Silt Wallet and choose **Import an account**, then **Silt v1 phrase**. If you have a backup file from Silt Wallet 3 instead, choose **3.x backup file**.
2. Enter the same 24 words, or choose the same backup file and type its password.

## Addresses

Accounts from the first Silt chain keep their address that starts with `5`. Both kinds of address work the same way. Only send to Silt addresses: other networks, such as Bittensor and Polkadot, also use addresses that start with `5`, and SILT sent to one of those is lost for good.

## Accounts made with the command-line tool

An account made with siltcli can be followed in the new wallet: choose **Watch a Silt address** during setup and paste the address shown by `wallet show`. Its private key stays with the command-line tool. To send from it in the wallet, import its recovery phrase or encrypted backup. [siltcli for Silt v1](archive-siltcli.md)

## Installing a wallet ZIP by hand (older method)

Older releases of Silt Wallet 3 were installed from a signed ZIP on GitHub. Don't use this for the current wallet: it installs Silt Wallet 3, which stopped showing balances at launch (December 19). Add the current wallet from the Chrome Web Store instead.

1. Download the wallet ZIP, checksum, checksum signature and public key from the wallet release. Compare the public-key fingerprint with a copy obtained through an independent channel, follow the release's verification commands, then extract the verified ZIP.
2. In desktop Chrome 131 or newer, open `chrome://extensions`, enable **Developer mode**, choose **Load unpacked**, and select the extracted folder containing `manifest.json`. [Wallet releases](https://github.com/project-silt/wallet/releases)
3. Updates are manual: verify the new release, replace the files, and choose **Reload** on the extension card.

