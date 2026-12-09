# Wallet and CLI audit

> **Historical audit of the founding software.** This audit covers the founding (pre-v2) software. Features it mentions, such as NPoS elections, nominations, alpha-funded fees, fee sponsors, lot sizes, path payments, automatic buy plans and service invoices, are not part of Silt v2. In Silt v2, fees are SILT only. [How Silt v2 works](network.md)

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
