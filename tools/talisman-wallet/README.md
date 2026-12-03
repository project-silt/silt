# Silt Wallet local preview

**Looking for the full Talisman wallet fork?** Use the [Silt Wallet installation guide](../silt-wallet/SILT.md). This directory contains the earlier component-based preview.

This Chromium extension is a Silt-specific fork of Talisman Wallet v3.7.1, pinned to commit [125ff52b](https://github.com/TalismanSociety/talisman/tree/125ff52b45a3be8d57707cf7980b4ac8f08866f5). It opens in a popup or a full dashboard tab. The Talisman account list distinguishes signing accounts from watched addresses. Its selection controls the Silt balance, staking, markets, miner rewards and purchase plans. Receive shows the Silt ledger address and encodes it locally as a QR code.

## Build and load

From the Silt repository root, use Node 24.8+ and Python 3.9+.

```sh
npm ci --prefix tools/talisman-wallet/react --ignore-scripts
python3 tools/talisman-wallet/build.py
```

Open the extensions manager in Brave or Chrome, enable Developer mode, choose **Load unpacked**, and select **dist/silt-talisman-wallet**. The preview has its own browser storage. Use **Watch address** to follow an existing localnet account, or **Import wallet file** to restore an encrypted Silt backup. **Create account** makes an ML-DSA-65 wallet. **Use Bittensor account** restores an sr25519 identity. For both schemes, use **Receive** to copy the Silt address. Enter the localnet RPC under **Settings** and verify the genesis hash.

The npm install step downloads the pinned dashboard build dependencies. Subsequent builds work offline. The runtime uses the same Silt Wasm signing module as the existing wallet. Its [Rust source and build instructions](../../substrate/clients/browser-wallet-crypto/README.md) allow rebuilding it independently.

## Fork source and build verification

The source used in the fork is recorded in [upstream.lock.json](./upstream.lock.json). The builder verifies every pinned upstream file before it writes the extension. `upstream/` contains the unchanged source files used for the Silt profile, and the profile can also build directly from the complete upstream tree. To materialize that full fork with the Silt source and `build:silt` command:

```sh
curl --fail --location 'https://codeload.github.com/TalismanSociety/talisman/tar.gz/125ff52b45a3be8d57707cf7980b4ac8f08866f5' -o talisman-v3.7.1.tar.gz
python3 tools/talisman-wallet/fork_source.py talisman-v3.7.1.tar.gz /tmp/silt-wallet-fork-source
cd /tmp/silt-wallet-fork-source
npm ci --prefix apps/extension/silt/tools/talisman-wallet/react --ignore-scripts
npm run build:silt
```

The export verifies the entire archive SHA-256 and places Silt's sources under `apps/extension/silt`. Both recipes produce a Chromium manifest and a `silt-talisman-build.json` recording each shipped file's SHA-256. User keys, browser profiles and local chain data are outside the source inputs.

The popup and dashboard begin with Talisman's original HTML entries. The build compiles its account catalog and live React dashboard account-row components. The Silt adapter supplies public account selection and accessible labels. Silt supplies the vault, reviewed transaction encoding, balances and network flows. The extension requests storage and local RPC access. An individual HTTPS RPC host can be granted from Settings. This profile omits the upstream multichain background services, analytics, dapp injection and hardware wallets.

The fork is GPL-3.0-or-later. Silt's original modules retain their Apache-2.0 license and notices. The build ships both licenses, the Silt and Talisman notices and the third-party notices for QR generation, React and wallet cryptography. Publish the matching fork source and provide access to corresponding dependency sources alongside distributed binaries. Upstream code released under Talisman's later licensing terms requires a separate review before reuse.
