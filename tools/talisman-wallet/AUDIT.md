# Silt Wallet local preview audit

The review covers the unpacked Chromium wallet built on Talisman v3.7.1 and its Silt v20 localnet transactions. The SHA-256 of its file inventory is `dc1304a2a31321db21ebec8edd2d3b1b0325b2af55aecd501c37c4e849bab015`. Building from the Silt checkout and from a fresh export of the complete pinned Talisman source produced identical extension files. [Build and installation](README.md)

## Accounts and signing

The popup and expanded dashboard share the selected account. A disposable Brave profile exercised default ML-DSA-65 creation, optional Bittensor sr25519 import, two signing accounts and a watched account. An independent ZXing decoder read the QR pixels and recovered the Silt receiving address. Selecting a different account in the dashboard dismissed the open Receive dialog in the popup. [Browser checks](verify_views.py)

An sr25519 key has both a linked Bittensor identity and a Silt ledger account. Both addresses can start with `5`. Receive copies the Silt address. Send detects plain linked addresses belonging to saved profiles. For someone else's Bittensor identity, enter `bittensor:` followed by the linked address, or ask them for their Silt receiving address. Check the full resolved destination in the review before signing.

Send binds the genesis, account nonce, destination, asset, integer amount and selected fee limits to the signature. Submission checks the finalized checkpoint and available funds again. A GAMMA transfer funded with GAMMA must cover both the amount sent and the maximum authorized fee sale. A native-fee review keeps its original fee choice when balances change. Both account types passed wire-format checks for SILT and the longest supported alpha ticker. Precision tests covered one grain, the largest representable amount and rejection of excess decimal places. [Signer tests](../../test/extension-wallet.test.mjs) · [Fee and transfer tests](../../test/extension-trade-rpc.test.mjs)

## Localnet settlement

The rehearsal runs two independently installed wallets in a disposable browser profile and starts an isolated v20 Docker chain. It exports encrypted backups through the original wallet and restores them in the fork. An independent node client checks the signed transaction, finalized block, fees, and balances immediately before and after settlement. The wallet compares its receipt with the finalized transaction. [Rehearsal](../../substrate/localnet/sdk_wallet_fork.py) · [Finalized receipts](../../substrate/localnet/verified-browser-talisman-v20.json)

| Check | Observed on the final build |
| --- | --- |
| SILT transfer from each recovered account | Finalized at blocks 53 and 55. Recipient gains 0.099 SILT each time. Each sender spends 0.100 SILT including the fee. |
| GAMMA-only order with an empty bid book | Wallet explains the missing bids. No extrinsic submitted. Balances and nonce stay the same from finalized block 56 through 58. |
| Same order after bids arrive at two prices | At block 61 the fee sale uses 0.00886 GAMMA and returns 20 SILT grains in change. A separate 0.1 GAMMA backs the resting ask. |
| One-grain GAMMA transfer from an sr25519 account holding zero SILT | At block 65 the recipient gains one GAMMA grain. The sender sells 0.01 GAMMA for the 0.001 SILT fee at the funded bid price, ending with zero of both assets. |

## Dependencies and permissions

The installed build uses packaged scripts and Wasm. It asks for local storage and loopback RPC access. Remote HTTPS endpoints require a host permission and a pinned genesis. RPC requests omit cookies and reject redirects. The fork has no injected webpage scripts, remote signing service or background multichain worker. The wallet relies on the user's chosen RPC node for chain data. The testnet operator should publish its genesis separately from the node. [Network implementation](../browser-extension/network.js)

On December 1, 2026, npm reported zero listed advisories for the locked React and build-tool packages and for the vendored QR library, `qrcode-generator` 1.5.2. RustSec at revision `752b5e29f64ccfc4097411defa7954bffc057872` reported one advisory in the signer lockfile. It affects the AVX-512 backend in `curve25519-dalek` 4.1.3. The browser signer was built with stable Rust 1.100.0 for `wasm32v1-none`, which cannot execute that backend. The signer binary SHA-256 is `89713f865fbe3c452ba739fe985d4e8a5fd036af71fbf07a326a316cedb68c36`. [RustSec advisory](https://rustsec.org/advisories/RUSTSEC-2026-0620.html) · [Signer build](../../substrate/clients/browser-wallet-crypto/README.md)

The repository's JavaScript suite passed all 217 tests in this review, including 54 wallet tests. The live browser tests cover localnet signing and settlement after the NPoS handoff. Browser-store installation and updates, remote public testnet operation, and an independent custody review remain outside the verified scope.
