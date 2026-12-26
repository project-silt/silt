# Use your mining account in Silt

If you mined SILT, or held it, on the first Silt chain, your SILT is in your **mining account**. It has the same address and the same balance in Silt. You don't move any SILT. You only add the account to a tool that can sign with it: Silt Wallet, or siltcli on the command line. Keep your recovery phrase or backup file safe.

Seeing 0 SILT? Don't make a new account. A new account has a new address and a zero balance. Add your mining account instead.

| What you have | Use |
|---|---|
| 24 recovery words | Silt Wallet, or siltcli |
| A backup file from Silt Wallet 3 | Silt Wallet |
| A key file from siltcli (no recovery words) | siltcli now; Silt Wallet when the converter is released (see below) |

Keep your recovery words or key file until the account works in its new tool. Never paste your words, a password or a key into a website, a chat or a message. You type them yourself, at the tool's own prompt.

## In Silt Wallet

Silt Wallet can add your mining account from its 24 recovery words or from a backup file made by Silt Wallet 3. The pictures below were taken on the test network, so they show a TESTNET badge. On Silt you won't see it. The account in them is a throwaway made only for these pictures.

### With 24 recovery words

1. Install Silt Wallet and choose **Import**, then choose a password for the wallet. If the wallet is already set up, click **+** next to **Accounts** on the Portfolio, then **Import**.
2. On **Add account**, click **Have SILT from mining?**

   ![Add account, Import, with the "Have SILT from mining?" link](images/wallet-mining-1-import.png)
3. **Add your mining account** opens. Give the account a name, then type your 24 recovery words.

   ![The Add your mining account form](images/wallet-mining-2-form.png)
4. The wallet shows the account's full address, which starts with 5, and its balance. Check the address. Then click **Import**.

   ![The words entered (blurred here), with the account's address and balance](images/wallet-mining-3-words.png)

   The grey note in this picture appears on the test network only. On Silt, an account that had SILT when the first chain ended shows no note. An account that had none shows a red warning that it can't be used on Silt, and SILT sent to it can never be moved again. If the wallet can't reach Silt yet, it tells you not to send anything to the account until it has checked.
5. The account is in your wallet with its SILT.

   ![The Portfolio with the mining account added](images/wallet-mining-4-portfolio.png)

### With a backup file from Silt Wallet 3

1. On **Add your mining account**, click **Have a backup file instead? Open it**.
2. **Import a backup file** opens. Drop the file there or browse to it.

   ![Import a backup file](images/wallet-mining-5-backup-file.png)
3. Type the password the file was saved with, then click **Unlock backup file**.
4. The wallet shows the file's account, with its address and balance. Check the address, then click **Import**.

   ![The unlocked backup file's account, with its address and balance](images/wallet-mining-6-unlocked.png)

   The grey note here is the same test-network note as above.
5. The account is in your wallet with its SILT.

The same form also has a link, **Mined with the command line? Use your key file.** It opens the backup-file screen. The wallet's key-file converter is being built, so use siltcli for a key file for now (see below).

## With siltcli

siltcli keeps your account on your computer and signs from the command line. You can read balances, bond, nominate, trade and transfer with it.

### 1. Download and check the files

From https://github.com/project-silt/silt/releases/tag/siltcli-2.0.4 download:

- `siltcli-2.0.4-py3-none-any.whl` (its SHA-256 is `63e04915172da8fb0f47df60d8ff1f520509d11a273d705578e54afbeacee44c`)
- one `silt_core-1.0.1` file for your computer: `silt_core-1.0.1-cp310-abi3-macosx_11_0_arm64.whl` (Apple Silicon Mac, macOS 11 or later), `silt_core-1.0.1-cp310-abi3-manylinux_2_34_x86_64.whl` (Linux x86-64) or `silt_core-1.0.1-cp310-abi3-manylinux_2_34_aarch64.whl` (Linux ARM64)
- `SHA256SUMS`, `SHA256SUMS.sig` and `release-public.pem`

You need Python 3.10 to 3.14 and OpenSSL 3.5 or later (the signature check needs it). Check the key first. Its fingerprint must be exactly this, which is the same key as for the node release:

```bash
openssl pkey -pubin -in release-public.pem -outform DER | shasum -a 256
# must print f0dc3f1501c613848a95a58f9f47e10e823f700362b638d9bd172ce37bac690f
```

Then check the signature and the files:

```bash
openssl pkeyutl -verify -rawin -pubin -inkey release-public.pem -in SHA256SUMS -sigfile SHA256SUMS.sig
shasum -a 256 -c SHA256SUMS --ignore-missing
```

The first command must say the signature is verified. The second must say `OK` for each file you downloaded. On Linux you can use `sha256sum` in place of `shasum -a 256`.

### 2. Install

Install both wheels, by path, into a new virtual environment. Use your own `silt_core` file name in place of the example:

```bash
python3 -m venv ~/.siltcli && . ~/.siltcli/bin/activate
pip install ./siltcli-2.0.4-py3-none-any.whl ./silt_core-1.0.1-cp310-abi3-manylinux_2_34_x86_64.whl
siltcli --version
```

The last command prints `2.0.4`.

Always name both files. Never install by name (`pip install siltcli`, `pip install silt-core` or `--find-links`), and never run `pip install -U siltcli`. To upgrade, download the new release, check it the same way and install its two files by path.

### 3. Import your mining account

```bash
siltcli wallet import-v1 --file PATH_TO_YOUR_KEY_FILE -w my-v1 --expect-address YOUR_5_ADDRESS
```

With recovery words instead of a file:

```bash
siltcli wallet import-v1 -w my-v1 --expect-address YOUR_5_ADDRESS
```

`--expect-address` is your own address, the one that starts with `5`. siltcli stops if the file or the words give a different address. With recovery words and `--yes`, it is required.

siltcli asks for your password (for an encrypted key file) or your words at a hidden prompt. It is never typed as part of the command. Use a wallet name, here `my-v1`, that holds no other account: siltcli refuses a wallet that already holds a different key. The file is either an encrypted key file or a raw 32-byte seed file. Leave out `--file` to type your 24 recovery words instead, at a hidden prompt.

For an encrypted key file it asks `Account passphrase:`. For a raw 32-byte seed file it asks `New passphrase to store this seed:` and then `Repeat for confirmation:`, because it keeps the seed encrypted in the wallet folder under the password you choose now. When it finishes it prints:

```
Account imported
        wallet  my-v1
  Silt address  5…
```

Check that the address is the one you expect, character for character. Importing costs nothing and sends no transaction. Your account keeps its address, which starts with `5`, and its balance. It then signs like any other account: you type your password each time you sign.

Don't put your recovery words into `regen-coldkey`. That makes a new, different account.

## A siltcli key file in Silt Wallet

A way to turn a siltcli key file into a wallet backup file for Silt Wallet is being built. This page will give the steps when it is released. Until then, your SILT stays in your mining account, and siltcli can use it.

## Your Silt address

Your mining account keeps its address, which starts with `5`.

Your Silt address starts with `5`. Share it to receive SILT.

Only send to Silt addresses. Bittensor, Polkadot and many exchanges also use addresses that start with `5`. SILT sent to one of those is lost for good. If an address has never been used on Silt, the wallet asks you to confirm it came from a Silt wallet.
