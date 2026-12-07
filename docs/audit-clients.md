# Wallet and CLI audit

This December 2, 2026 review covers signing and account workflows in the SDK v20 checkout. The signing and account-recovery tests ran offline with disposable keys.

## Findings fixed in the Python SDK

| Finding | Consequence | Change and evidence |
| --- | --- | --- |
| Ordinary ML-DSA fee-paying and base transactions could reach the signing path without verifying the runtime version. Other operations performed their own partial checks. A genesis hash stays the same when a chain upgrades. | After an upgrade, an older wallet could sign using a transaction format it had never validated against the selected runtime. The existing fee and nonce tests all used known formats. | The shared preview now reads the runtime at the exact preview block. It requires Silt SDK v10–v20 and transaction version 1 before looking up the signing identity or quoting the call. Feature-specific minimum versions still apply, including v16 for sr25519. The new tests check ordinary and paid calls, future or mismatched versions, and supported signer versions. [SDK source](../substrate/clients/sdk_wallet.py) · [SDK regression tests](../test/test_sdk_wallet.py) |
| Some malformed RPC responses could cause a Python attribute or key error. Python also considered a Boolean reply ID equal to the numerical ID that the client had sent. | A malformed gateway response could appear to answer a different request correctly, or leave users with an unrelated Python exception. This is an input-handling finding. | The shared RPC client now checks the envelope type, numerical request ID and that exactly one of result or error is present. A legitimate null result still works. Isolated tests exercise success, node errors and malformed envelopes without a live RPC server. [SDK regression tests](../test/test_sdk_wallet.py) · [JSON-RPC response specification](https://www.jsonrpc.org/specification#response_object) |

## What was checked

- **CLI account custody.** Read the key creation and import paths, staging and publication of a named wallet, local signer selection and signer/nonce checks. Ran a fresh native `siltcli wallet create`, `show` and `list` in a temporary directory. All returned the same receiving address and the generated ML-DSA key file had owner-only mode 0600. That earlier CLI wrote a raw seed. The v31 candidate encrypts new native wallets by default. The local founder rehearsal checks the custody file, independent online signer and beneficiary through the handoff. [Encrypted wallet and validator rehearsal](../substrate/localnet/verified-sdk-v31-encrypted-validator.json) [CLI implementation](../substrate/clients/siltcli) · [Native key handling](../substrate/clients/wallet/src/keys.rs)
- **Transaction and accounting boundaries.** Reviewed the SDK's pinned-block preview, paid-call and book-fee checks, signing, finalized receipts, custody pagination and escrow reconciliation. The Python suite exercises account import, joining staking, fee grants, receipts, alpha stake shares, exit accounting, book priority and control totals. The suite discovering `test/test_*.py` passed 149 tests at this review. [Custody checker](../substrate/clients/sdk_custody.py) · [Custody tests](../test/test_sdk_custody.py)
- **Browser wallet.** Read the Silt account onboarding, network selection and genesis pins, review and confirmation flows, network switching, pending submission tracking and token-funded fee handling. The 55 extension tests passed, covering wallet crypto interoperability, backup format, network and fee handling, staking, trades and rewards. These are local tests using signer and state fixtures. [Silt wallet adapter](../tools/silt-wallet/apps/extension/src/ui/domains/Silt/ledger.js) · [Fee checks](../tools/silt-wallet/apps/extension/src/ui/domains/Silt/chain/fee-payment.js)
- **Unpacked browser artifact.** The existing Playwright acceptance harness verified the inventory of distributed files and installed the build in temporary Brave profiles. A generated 24-word ML-DSA account recovered the same receiving address in a second profile. The backup challenge, password confirmation, lock, wrong password rejection, unlock, a public sr25519 development identity and watch-only restrictions passed. No live transaction was part of this run. The artifact inventory's SHA-256 was `58b78d14970b0399bbd678acab6571d145f6b0c722afd7d49d17ed24de80e8b4`. [Browser acceptance harness](../tools/silt-wallet/playwright/silt-wallet.mjs)

## Release boundary

The earlier localnet receipt covers finalized ML-DSA and sr25519 transactions, a successful alpha-funded fee and refusal when the bid book was empty. The earlier dependency review covers the fork lockfile and emitted modules, including two advisories that remain in the dependency graph. This pass reused its distributed wallet artifact. A public HTTPS build and any changed build assets need their own provenance and verification. The Python SDK fixes are changes to the source checkout. Existing operator images and packaged clients need to be rebuilt and rehearsed before distribution. [Earlier wallet receipt](../substrate/localnet/verified-dependency-review-wallet-local.json) · [Dependency review](../tools/silt-wallet/SILT-DEPENDENCIES.json)

The version check establishes what the selected RPC reports at the preview block. Users still need a trusted RPC endpoint and a verified chain identity. The signed format does not commit to the runtime version. Before deploying a format-changing runtime upgrade, specify how pending signed transactions are invalidated or remain valid, then rehearse the upgrade with pending transfers. The checks above cover selected Silt-facing paths. They do not amount to an independent review of Talisman's full upstream wallet, the cryptographic implementations, the host OS, or custody on compromised devices.

## Re-run without starting a node

From the repository root, run the Python and extension checks with the project dependencies installed.

```sh
python3 -m unittest discover -s test -p 'test_*.py' -q
node --test test/extension*.test.mjs
```

For the browser walkthrough with disposable profiles, set `SILT_CHROMIUM` to an installed Chromium executable that supports unpacked extensions. Leave the node and network fixtures unset. The harness generates test accounts and discards the profiles. [Try the wallet yourself](browser-wallet.md)

```sh
env -u SILT_WALLET_BIN -u SILT_OBSERVER_MANIFEST -u SILT_GAMMA_REPORT \
    -u SILT_CHECK_PUBLIC_PROFILE -u SILT_EXTENSION -u SILT_WALLET_SCREENSHOTS \
    -u SILT_WALLET_RECEIPT node tools/silt-wallet/playwright/silt-wallet.mjs
```

## SILT and alpha portfolio acceptance plan

The first screen should answer “What do I own, what can I use now, and where is the rest?” A private test account at finalized block 400,031 held **0.071970337 SILT and 0.000040000 LOAD**. LOAD was the alpha token for subnet 1. These are two independent balances. The installed CLI read both at the same hash. The app’s account lookup currently reads native balances, its staking lookup needs the subnet and validator, and the wallet shows free alpha for the selected asset. A holder who does not already know which subnet to select needs a way to discover that holding. [Two-machine ledger](../substrate/localnet/scp_handoff/verified-v44-two-machine-market.json) · [Explorer reads](../tools/siltapp/live.mjs) · [Wallet portfolio](../tools/silt-wallet/apps/extension/src/ui/domains/Silt/SiltPortfolio.jsx)

### Required before showing a combined portfolio

| Priority | Change | What a holder should see or be able to verify |
| --- | --- | --- |
| P0 | Read one account at one finalized block. Return the genesis, height, hash, asset identifier, symbol, decimals and exact amounts in grains. Keep integers through formatting and return decimal strings in machine-readable output. | The same address and block produce the same amounts in all three clients, including one grain and amounts beyond JavaScript’s safe integer range. |
| P0 | Discover every asset with a liquid holding, open order or staking position. Use a paginated account index or a paginated scan at the same hash. Include an asset held only in escrow or through a validator. | Someone can open a fresh wallet, paste an address into Siltapp or run one CLI command and find LOAD without entering its ticker. Two subnets with similar display names remain distinguishable by network and subnet ID. |
| P0 | Give each asset an available balance and itemize the rest. For SILT show funds committed to bids, any recoverable locks and the permanent SCP bond separately. For each alpha show liquid tokens, tokens remaining in asks, and the current redeemable stake grouped by validator. | A funded bid reduces available SILT. An ask reduces available alpha. A cancellation returns only the unfilled quantity. A permanent bond carries an explicit “permanently locked” label and never appears in the amount available to send. |
| P0 | Reconcile partial fills from finalized events and current open orders. Distinguish initial order size, filled, remaining, fees and any released reservation. Preview how the actual fee currency affects both resulting balances. | A 1,000-alpha order filled for 400 and then cancelled records one fill of 400 and a release of 600. Refreshing or restarting the wallet reproduces the two balances exactly. |
| P0 | Define stake and earnings consistently. Show deposited principal, current redeemable value and earnings. Attribute subnet miner and validator earnings to the actual payout account. Identify SCP voting payouts separately in SILT. | The private staker deposited 0.010000000 LOAD. Its 0.017686938 LOAD position already included 0.007686938 in earnings. A portfolio counts the position once. [Five-role ledger](../substrate/localnet/scp_handoff/verified-v44-five-roles.json) |
| P0 | Distinguish a verified zero, loading, missing market metadata, an incomplete page and an unavailable node. Keep the last successful block and timestamp when disconnected. | A network error cannot turn a saved holding into zero. After switching networks or accounts the previous account’s balance never appears under the new address. |
| P1 | Show price, depth and quote age separately from token quantity. If a user asks what a holding could sell for, walk funded bids and display the quantity executable at each price, fee and unsold remainder. | An empty book still shows the full alpha holding. It shows “No funded bids” for the quote. A last trade is dated and cannot imply guaranteed proceeds. |

### Changes by client

| Client | First deliverable | Next deliverable |
| --- | --- | --- |
| Siltapp | Make address search land on an asset table with available, in orders and staked amounts. Link each alpha to its subnet and market. Show the snapshot block and whether further pages are loading. | Add a read-only account activity view with transfers, order fills and cancellations, subnet rewards and SCP payouts. Link each change to its finalized block and provide a shareable address-and-block view. |
| Silt Wallet | Put SILT and every held alpha on the home screen, including very small holdings. Open a token to see its balance breakdown and actions available for that asset. | A send or trade confirmation should name the asset, recipient or subnet, fee currency, maximum debit and estimated remaining available balance. Track submitted, finalized, failed and expired states across app restarts. Show a permanent-bond confirmation in its own flow. |
| siltcli | Add a proposed `wallet portfolio --address ADDRESS` view with one row per asset, exact units, snapshot height and hash. Preserve existing `wallet balance` and `subnet balance` behavior. Add an optional historical block and stable JSON output. | Add a breakdown by subnet, validator and order ID. Return an explicit incomplete result or error on failed pages. Add a receipt command that explains the asset deltas and fees for a finalized transaction. |

### Cross-client release test

Use a single disposable chain and export an independent reference from finalized runtime state. Run each action once. Open the same account and finalized block through an installed CLI, installed browser wallet and Siltapp. Compare exact integer quantities with the reference after every action. Record client versions, hashes, transaction IDs and the visible results. Mark each client separately if one cannot display a field.

1. Start with SILT only. Receive one grain of alpha, then acquire a second subnet’s alpha. Check asset discovery after refreshing and reopening each client.
2. Place a funded bid, partially fill it, cancel the rest, then repeat from the seller’s side. Verify both parties’ balances, remaining reservations and fees.
3. Stake all liquid alpha, receive a dividend, withdraw part, then exit. The token must stay visible throughout, including while free alpha is zero.
4. Inspect an owner after an epoch payout, a subnet miner after graded work, a subnet validator after its dividend, a staker after earnings accrue and a node operator after a vote is paid. Use separate owner and operational signing accounts where applicable.
5. Restart during a pending transfer, disconnect one client, then reconnect. Compare its last verified snapshot and its eventual finalized result with the other two. Repeat on an empty order book and with holdings spanning more than one results page.

The existing two-machine run finalized 79 transfers and 20 partial fills with 100 voting accounts and drained its backlog in four blocks. It supplies a ledger reference for client testing. A three-client pass requires the same balances and receipts to be visible through all three ordinary interfaces. [Recorded market run](../substrate/localnet/scp_handoff/verified-v44-two-machine-market.json)
