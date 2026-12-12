# Archive: Silt Wallet 3 and moving a v1 account

For people who held SILT before Silt v2 in Silt Wallet 3 or the v1 command-line tool. New users don't need this page: see [Stake on day one](stake-day-1.md).

**Silt Wallet 3 stops showing balances on December 19.** It can only connect to `rpc.siltnetwork.org`, and that address switches to Silt v2 on December 19. It won't update itself. Your keys and recovery phrases are not affected.

## Move your account to the new Silt Wallet

Keep your recovery phrase or backup file. Install the new Silt Wallet (it works on the test network now and connects to Silt by itself on December 19; it is in Chrome Web Store review and should be released in the next few days, being built), then import your account. You get the same address with the same balance. Every account that held SILT, a pending mining reward or a bond at the end of mining carries over.

1. Open the new Silt Wallet and choose **Import an account**, then **Silt v1 phrase**. If you have a backup file from Silt Wallet 3 instead, choose **3.x backup file**.
2. Enter the same 24 words, or choose the same backup file and type its password.

## Addresses

Accounts from before Silt v2 keep their address that starts with `5`. Both kinds of address work the same way. Only send to Silt addresses: other networks, such as Bittensor and Polkadot, also use addresses that start with `5`, and SILT sent to one of those is lost for good.

## Accounts made with the command-line tool

An account made with siltcli can be followed in the new wallet: choose **Watch a Silt address** during setup and paste the address shown by `wallet show`. Its private key stays with the command-line tool. To send from it in the wallet, import its recovery phrase or encrypted backup. [siltcli for Silt v1](siltcli.md)
