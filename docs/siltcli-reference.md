# siltcli command reference

Every command in siltcli 2.0.4, with its options. This page is generated from `siltcli --help`, command by command, so it matches the release. For installing, safety and the common jobs, see the [siltcli guide](siltcli.md). Run `siltcli COMMAND --help` for the same text in your terminal.

Options that apply to every command (`--network`, `--wallet`, `--json`, `--yes`, `--dry-run` and the others) are in the [guide](siltcli.md#options-for-every-command) and are not repeated below. Prices are SILT per alpha. Amounts are in SILT unless a command says otherwise.

## `siltcli wallet`

Create and manage wallets.

### `siltcli wallet create`

Create a new coldkey and hotkey.

Writes key files under the wallet path and prints each key's mnemonic to the terminal — record them somewhere safe, they are the only way to recover the keys. Prompts for a coldkey encryption password unless --no-password is given; the hotkey is always stored unencrypted.

Hashed keys require y/n approval of registration and the live deposit before key creation. No cancels creation. Yes registers (sent in the clear) and waits for finalization; --yes does not bypass this deposit confirmation.

| Option | Type | What it does |
| --- | --- | --- |
| `--n-words` | int | Number of words in the generated mnemonic: 12, 15, 18, 21, or 24. Post-quantum schemes require 24 words. Default: 24. |
| `--no-password` | bool | Store the coldkey unencrypted on disk. Anyone who can read the file can spend from it; only use this for test or throwaway keys. |
| `--overwrite` | bool | Replace existing key files with the same name. An old coldkey file is first kept in a dated owner-only backup beside it (coldkey.backup-...); an old hotkey is gone unless you have its mnemonic. |
| `--crypto-type` | str | Signing scheme: ms (ML-DSA-65, default), falcon512, or falcon1024. Select --type hashed to add rotation (a one-time 0.1 SILT reserve). Silt refuses classical sr25519 and ed25519 signers; `wallet import-v1` imports an account from the mined chain. [default: ms] |
| `--type` | str | Account mode: standard (fixed signing key) or hashed (rotating keys). New wallets default to standard; restore using the original mode. |
| `--hotkey-type` | str | Hotkey account mode; defaults to --type. |
| `--hotkey-crypto-type` | str | Hotkey type; defaults to --crypto-type. Override to use a different scheme. |
| `--registration-payer` | str | Existing funded wallet paying hashed registration deposits and fees. |

### `siltcli wallet new-coldkey`

Create a new coldkey in the configured wallet.

Writes coldkey files under the wallet path and prints the mnemonic to the terminal — record it somewhere safe, it is the only way to recover the key. Prompts for an encryption password unless --no-password is given. Hashed keys require y/n approval before creation, then register (sent in the clear) and wait for finalization. No cancels without changing key files.

| Option | Type | What it does |
| --- | --- | --- |
| `--n-words` | int | Number of words in the generated mnemonic: 12, 15, 18, 21, or 24. Post-quantum schemes require 24 words. Default: 24. |
| `--no-password` | bool | Store the coldkey unencrypted on disk. Anyone who can read the file can spend from it; only use this for test or throwaway keys. |
| `--overwrite` | bool | Replace existing key files with the same name. An old coldkey file is first kept in a dated owner-only backup beside it (coldkey.backup-...); an old hotkey is gone unless you have its mnemonic. |
| `--crypto-type` | str | Signing scheme: ms (ML-DSA-65, default), falcon512, or falcon1024. Select --type hashed to add rotation (a one-time 0.1 SILT reserve). Silt refuses classical sr25519 and ed25519 signers; `wallet import-v1` imports an account from the mined chain. [default: ms] |
| `--type` | str | Account mode: standard (fixed signing key) or hashed (rotating keys). New wallets default to standard; restore using the original mode. |
| `--registration-payer` | str | Existing funded wallet paying hashed registration deposits and fees. |

### `siltcli wallet new-hotkey`

Create a new hotkey in the configured wallet.

Writes the hotkey file (stored unencrypted) under the wallet path and prints its mnemonic to the terminal — record it if you need to regenerate the hotkey later. Hashed keys require y/n approval before creation, then register (sent in the clear) and wait for finalization. No cancels without changing key files.

| Option | Type | What it does |
| --- | --- | --- |
| `--n-words` | int | Number of words in the generated mnemonic: 12, 15, 18, 21, or 24. Post-quantum schemes require 24 words. Default: 24. |
| `--overwrite` | bool | Replace existing key files with the same name. An old coldkey file is first kept in a dated owner-only backup beside it (coldkey.backup-...); an old hotkey is gone unless you have its mnemonic. |
| `--crypto-type` | str | Signing scheme: ms (ML-DSA-65, default), falcon512, or falcon1024. Select --type hashed to add rotation (a one-time 0.1 SILT reserve). Silt refuses classical sr25519 and ed25519 signers; `wallet import-v1` imports an account from the mined chain. [default: ms] |
| `--type` | str | Account mode: standard (fixed signing key) or hashed (rotating keys). New wallets default to standard; restore using the original mode. |
| `--registration-payer` | str | Wallet paying hashed registration; defaults to this wallet's coldkey. |

### `siltcli wallet register`

Register saved hashed keys (sent in the clear) without generating new keys.

Use this to retry after creation's registration could not be confirmed. Already registered keys are verified and are not charged again.

| Option | Type | What it does |
| --- | --- | --- |
| `--registration-payer` | str | Existing funded wallet paying the registration deposits and fees. |
| `--key` | str | Keys to register: coldkey, hotkey, or both. [default: both] |

### `siltcli wallet regen-coldkey`

Regenerate a coldkey from a mnemonic, seed, private key, or JSON keystore.

Pass exactly one of --mnemonic, --seed, --private-key, or --json-path; if none are given you are prompted securely on the terminal (128-hex → private key, 64-hex → seed, otherwise mnemonic). Rewrites the wallet's coldkey files on disk and prompts for a new encryption password unless --no-password is given. When importing from JSON, the key type is read from the keystore; --crypto-type applies only to mnemonic/seed/private-key regeneration. Restore with the original --crypto-type and --type; either choice changes the address. This restores accounts made on the new chain only. A seed from the mined chain makes a new, different account here; to bring a mined-chain account across, use `siltcli wallet import-v1`. siltcli checks the chain and stops if the words are a mined-chain account's.

| Option | Type | What it does |
| --- | --- | --- |
| `--mnemonic` | str | Coldkey mnemonic. Prompted for securely if omitted; avoid passing on the command line (it leaks to shell history and the process list). |
| `--seed` | str | 32-byte hex seed (alternative to --mnemonic). Avoid passing on the command line (it leaks to shell history and the process list). |
| `--private-key` | str | Hex private key from a decrypted Silt keyfile, for the key's original --crypto-type, optional 0x prefix. v1 sr25519/ed25519 keys are refused here (use `wallet import-v1`). Avoid passing on the command line (it leaks to shell history and the process list). |
| `--json-path` `-j` | str | Not supported for Silt keys: PolkadotJS JSON keystores hold classical sr25519/ed25519 keys, which Silt refuses. For an account from the mined chain, use `wallet import-v1`. |
| `--json-password` | str | Passphrase for the encrypted JSON keystore. Prompted securely if --json-path is set and this is omitted. |
| `--no-password` | bool | Store the coldkey unencrypted on disk. Anyone who can read the file can spend from it; only use this for test or throwaway keys. |
| `--overwrite` | bool | Replace existing key files with the same name. An old coldkey file is first kept in a dated owner-only backup beside it (coldkey.backup-...); an old hotkey is gone unless you have its mnemonic. |
| `--crypto-type` | str | Signing scheme: ms (ML-DSA-65, default), falcon512, or falcon1024. Select --type hashed to add rotation (a one-time 0.1 SILT reserve). Silt refuses classical sr25519 and ed25519 signers; `wallet import-v1` imports an account from the mined chain. [default: ms] |
| `--type` | str | Account mode: standard (fixed signing key) or hashed (rotating keys). New wallets default to standard; restore using the original mode. |

### `siltcli wallet regen-hotkey`

Regenerate a hotkey from a mnemonic, hex seed, or private key.

Pass exactly one of --mnemonic, --seed, or --private-key; if none are given you are prompted securely on the terminal (128-hex → private key, 64-hex → seed, otherwise mnemonic). Rewrites the hotkey file (stored unencrypted) under the wallet path. The crypto type must match the one the key was created with, or the regenerated key will have a different address.

| Option | Type | What it does |
| --- | --- | --- |
| `--mnemonic` | str | Hotkey mnemonic. Prompted for securely if omitted. |
| `--seed` | str | 32-byte hex seed (alternative to --mnemonic). Avoid passing on the command line (it leaks to shell history and the process list). |
| `--private-key` | str | Hex private key from a decrypted Silt keyfile, for the key's original --crypto-type, optional 0x prefix. v1 sr25519/ed25519 keys are refused here (use `wallet import-v1`). Avoid passing on the command line (it leaks to shell history and the process list). |
| `--overwrite` | bool | Replace existing key files with the same name. An old coldkey file is first kept in a dated owner-only backup beside it (coldkey.backup-...); an old hotkey is gone unless you have its mnemonic. |
| `--crypto-type` | str | Signing scheme: ms (ML-DSA-65, default), falcon512, or falcon1024. Select --type hashed to add rotation (a one-time 0.1 SILT reserve). Silt refuses classical sr25519 and ed25519 signers; `wallet import-v1` imports an account from the mined chain. [default: ms] |
| `--type` | str | Account mode: standard (fixed signing key) or hashed (rotating keys). New wallets default to standard; restore using the original mode. |

### `siltcli wallet regen-coldkeypub`

Regenerate a coldkey public file from its complete Silt address.

Writes only the coldkeypub file (no secret material), which is enough for watch-only operations like checking balances. The wallet cannot sign until the full coldkey is regenerated from its mnemonic or seed. An address that starts with 5 also needs --public-key.

| Option | Type | What it does |
| --- | --- | --- |
| `--address,--ss58` | str | Silt address of the coldkey. *(required)* |
| `--public-key` | str | Hex public key; required only for a 5… address. |
| `--overwrite` | bool | Replace existing key files with the same name. An old coldkey file is first kept in a dated owner-only backup beside it (coldkey.backup-...); an old hotkey is gone unless you have its mnemonic. |
| `--crypto-type` | str | Signing scheme: ms (ML-DSA-65, default), falcon512, or falcon1024. Select --type hashed to add rotation (a one-time 0.1 SILT reserve). Silt refuses classical sr25519 and ed25519 signers; `wallet import-v1` imports an account from the mined chain. [default: ms] |
| `--type` | str | Account mode: standard (fixed signing key) or hashed (rotating keys). New wallets default to standard; restore using the original mode. |

### `siltcli wallet regen-hotkeypub`

Regenerate a hotkey public file from its complete Silt address.

Writes only the hotkeypub file (no secret material). The hotkey cannot sign until the full hotkey is regenerated from its mnemonic or seed. An address that starts with 5 also needs --public-key.

| Option | Type | What it does |
| --- | --- | --- |
| `--address,--ss58` | str | Silt address of the hotkey. *(required)* |
| `--public-key` | str | Hex public key; required only for a 5… address. |
| `--overwrite` | bool | Replace existing key files with the same name. An old coldkey file is first kept in a dated owner-only backup beside it (coldkey.backup-...); an old hotkey is gone unless you have its mnemonic. |
| `--crypto-type` | str | Signing scheme: ms (ML-DSA-65, default), falcon512, or falcon1024. Select --type hashed to add rotation (a one-time 0.1 SILT reserve). Silt refuses classical sr25519 and ed25519 signers; `wallet import-v1` imports an account from the mined chain. [default: ms] |
| `--type` | str | Account mode: standard (fixed signing key) or hashed (rotating keys). New wallets default to standard; restore using the original mode. |

### `siltcli wallet swap-hotkey`

Swap a registered hotkey for a new one.

Moves the old hotkey's registrations and stake to the new hotkey, signed by the owning coldkey. Use this to rotate a hotkey you suspect is compromised without touching the coldkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--new-hotkey` | str | Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). *(required)* |
| `--netuid` | int | Only swap the hotkey's registration on this subnet. Omit to swap it across all subnets. |

### `siltcli wallet swap-coldkey`

Notice: executing a coldkey swap is temporarily unavailable. The command fails for every account until an upgrade fixes it. Your balance and stake stay where they are. If you already announced a swap, wait for the upgrade, then run this command. Until then this account can sign only swap calls; if you'd rather not wait, you can clear the announcement about 6 days after you made it.

Execute an announced coldkey swap.

Moves the coldkey's balance, alpha stake, and subnet ownership to the new coldkey. The swap must have been announced beforehand with `announce-coldkey-swap` and the announcement delay elapsed.

Does NOT move: the NPoS staking bond, nominations, a chain-validator role, or open order-book offers and their deposits: those stay with the old coldkey, so unbond, chill and cancel them first.

Cost: the fee in SILT. Can't be undone.

| Option | Type | What it does |
| --- | --- | --- |
| `--new-coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). *(required)* |
| `--leave-behind-bond-and-offers` | bool | Swap even though a staking bond or open order-book offers (or ones that couldn't be read) stay on the OLD coldkey. After the announcement the old key can't unbond or cancel them. --yes alone never implies this. |
| `--confirm-endpoint` | str | When the destination is this wallet's protected account: a second node, trusted independently of --network, that confirms it again before the swap. [env var: SILTCLI_CONFIRM_ENDPOINT] |

### `siltcli wallet swap-check`

Check pending coldkey swap announcement and recovery lock.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli wallet announce-coldkey-swap`

Notice: changing an account's main key (coldkey swap), including moving an account into a protected account, is temporarily unavailable. An upgrade will fix it. Don't announce a swap until then: an announcement would lock the account for about 6 days without completing. If you already announced one, you can clear it once that waiting period has passed (about 6 days after you announced).

Announce intent to swap coldkey.

Publishes the intended new coldkey on chain and starts the mandatory waiting period; the swap itself happens later via `swap-coldkey`. Check progress with `swap-check`.

Does NOT move: the NPoS staking bond, nominations, a chain-validator role, and open order-book offers and their deposits stay with the old coldkey.

Cost: 0.1 SILT key-swap cost (recycled) plus the fee, on every announcement. Takes: 5 days on mainnet before `swap-coldkey` can run (1 day before a re-announcement); meanwhile this coldkey can sign only swap calls. If someone else announced a swap on your coldkey, a dispute freezes it, and only the stewards can lift a dispute, until block 2,592,000 (about day 90; Siltapp shows it as #2,992,000).

| Option | Type | What it does |
| --- | --- | --- |
| `--new-coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). *(required)* |
| `--hashed-descriptor` | str | Developer option: the public setup data of a rotating-key destination, so it is registered with this call. |
| `--leave-behind-bond-and-offers` | bool | Swap even though a staking bond or open order-book offers (or ones that couldn't be read) stay on the OLD coldkey. After the announcement the old key can't unbond or cancel them. --yes alone never implies this. |

### `siltcli wallet import-v1`

Import an account from the mined chain into this wallet as its coldkey.

The account keeps its Silt address (it starts with 5) and its balance. Import it from its key file (--file), or from its 24-word recovery phrase (leave out --file). siltcli shows the address and whether the chain knows it, and asks before writing anything. The key is kept encrypted in the wallet directory. You type the passphrase and the words at hidden prompts; they are never taken as arguments.

Use a wallet that holds no other account (for example -w my-v1). Don't put these words into `regen-coldkey`: that makes a new, different account.

It then signs like any coldkey (you type its passphrase when signing), so it can bond, nominate, trade and transfer as before.

Cost: nothing; no transaction is sent. Takes: a moment, on this machine only. It refuses a wallet that already holds a different coldkey: use a new wallet name (for example `-w my-v1`).

| Option | Type | What it does |
| --- | --- | --- |
| `--file` | file | Key file of an account from the mined chain (from siltcli 1): an encrypted SILTML31 file or a raw 32-byte seed. Leave it out to type the account's 24-word recovery phrase instead (Silt Wallet 3); it is asked for at a hidden prompt, never as an argument. |
| `--overwrite` | bool | Replace this wallet's imported key file. The old file is kept as a dated backup. |
| `--expect-address` | str | The 5… address you expect. siltcli stops if the key or words give another. Required with --yes when importing from a recovery phrase. |

### `siltcli wallet sign`

Sign a message with the wallet's coldkey (or hotkey).

Signing with the coldkey requires unlocking it, so you may be prompted for the wallet password. The signature is printed as bare hex (no `0x`) under the classic `signed_message` / `signer_address` field names so paste-into-verifier flows match old siltcli. Checked with `siltcli wallet verify`.

| Option | Type | What it does |
| --- | --- | --- |
| `--message` | str | Message text to sign (utf-8). *(required)* |
| `--use-hotkey` | bool | Sign with the hotkey instead of the coldkey. |

### `siltcli wallet verify`

Verify a message signature against an address.

| Option | Type | What it does |
| --- | --- | --- |
| `--message` | str | The exact message that was signed. *(required)* |
| `--signature` | str | Hex signature (with or without a 0x prefix). *(required)* |
| `--crypto-type` | str | Trusted signature scheme; required for 5… addresses. |
| `--type` | str | Account mode: standard (fixed signing key) or hashed (rotating keys). New wallets default to standard; restore using the original mode. |
| `--ss58` | str | Address the message was signed with. *(required)* |

### `siltcli wallet encrypt`

Encrypt a message for a recipient (ED25519).

| Option | Type | What it does |
| --- | --- | --- |
| `--message` | str | Message text to encrypt (utf-8). *(required)* |
| `--recipient` | str | Recipient Silt address. Must be an ed25519 key; sr25519 keys cannot receive encrypted messages. *(required)* |

### `siltcli wallet decrypt`

Decrypt a message with the wallet key.

Uses the coldkey by default, which requires unlocking it (you may be prompted for the wallet password). The decrypted plaintext is printed to the terminal, or copied to the clipboard with --copy.

| Option | Type | What it does |
| --- | --- | --- |
| `--ciphertext` | str | 0x-hex ciphertext. *(required)* |
| `--use-hotkey` | bool | Decrypt with the hotkey instead of the coldkey. |
| `--copy` | bool | Copy the decrypted message to the clipboard instead of printing it (keeps secrets out of terminal scrollback). |

### `siltcli wallet unlock`

Unlock the configured wallet's coldkey (prompts for the password on a terminal).

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli wallet transfer`

Transfer SILT to another coldkey.

On a terminal you can omit `--dest` and `--amount`: the CLI lists address-book contacts and other wallets, then asks for the amount. `--dest` is a coldkey (Silt address, address-book name, or local wallet name), not a hotkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--dest` | str | Destination account (a coldkey, not a hotkey): Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name. Omit this flag on a terminal to pick from the address book. |
| `--amount-tao,--amount` | str | Amount to send, in SILT. Pass `all` for the entire transferable balance. |
| `--all` | bool | Send the entire transferable balance (same as `--amount all`). |
| `--hashed-descriptor` | str | Developer option: the public setup data of a rotating-key destination, so it is registered with this call. |

### `siltcli wallet associate-hotkey`

Associate a hotkey with the wallet coldkey on chain.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli wallet show`

Show public addresses and finalized registration on the selected network.

| Option | Type | What it does |
| --- | --- | --- |
| `--offline` | bool | Show public addresses without checking on-chain registration. |

### `siltcli wallet list`

List wallets on disk, saved multisigs, the address book, and the proxy book.

| Option | Type | What it does |
| --- | --- | --- |
| `--offline` | bool | Show public addresses without checking on-chain registration. |

### `siltcli wallet balance`

Show SILT (free and held, exact) and alpha, with a separate alpha estimate.

The alpha estimate uses each subnet's last trade: one trade of any size sets it, and a real sale moves the book. It is never added to the SILT total. Alpha on a subnet that has never traded is listed as an amount marked "no price yet". A wallet is called empty only when it holds no SILT, no held SILT and no alpha.

| Argument | Type | What it does |
| --- | --- | --- |
| `address` | str | Coldkey Silt address, a local wallet name, or an address-book / saved multisig name. Defaults to the configured wallet's coldkey. |

| Option | Type | What it does |
| --- | --- | --- |
| `--all` `-a` | bool | Show balances for every wallet under --wallet-path and every saved multisig. |
| `--sort` | str | When using --all: name, free, held, alpha, or total (default: total, largest first). total is the exact SILT total (free + held); alpha sorts by the last-trade estimate. |
| `--empty` | bool | Also show empty wallets: no free SILT, no held SILT (bond, unbonding, escrow, deposits) and no alpha at all. JSON always includes every wallet. |

### `siltcli wallet overview`

Show free SILT and per-subnet stake for a wallet (or all wallets with --all).

Positions whose hotkey is registered on the subnet show the hotkey's UID there. Zero-stake registrations are omitted — use `wallet registrations` to list every local hotkey and where it is registered.

SILT is exact; alpha shows as an amount with a separate estimate at each subnet's last trade. Alpha on a subnet that has never traded is marked "no price yet".

| Option | Type | What it does |
| --- | --- | --- |
| `--all` `-a` | bool | Overview for every wallet. |
| `--netuid` | int | Filter to one subnet. |
| `--dust` | bool | Also show dust: positions on a traded subnet worth under 0.001 SILT at the last trade. Alpha on a subnet with no price yet is never hidden. JSON always includes every position. |

### `siltcli wallet registrations`

List every local hotkey and where it is registered, including zero-stake UIDs.

`wallet overview` only shows a UID when that hotkey also has stake on the subnet. This command lists every hotkey on disk (and any extra hotkeys the coldkey owns on chain) and every subnet it holds a UID on. `siltcli overview` adds each UID's stake, emission, incentive and dividends.

| Option | Type | What it does |
| --- | --- | --- |
| `--all` `-a` | bool | Registrations for every wallet. |
| `--netuid` | int | Filter to one subnet. |

### `siltcli wallet history`

Show recent transfers for a coldkey (needs a Silt transfer indexer; none is public yet).

No address leaves this machine: siltcli sends nothing to a third-party indexer.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |
| `--limit` | int | Max transfers to show (newest first). [default: 50] |

### `siltcli wallet inspect`

Detailed wallet view: balance, stake, delegation, identity.

SILT is exact; alpha shows as an amount, with a separate estimate at each subnet's last trade. Alpha on a subnet that has never traded is marked "no price yet".

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |
| `--dust` | bool | Also show dust: positions on a traded subnet worth under 0.001 SILT at the last trade. Alpha on a subnet with no price yet is never hidden. JSON always includes them. |

### `siltcli wallet set-identity`

Set on-chain identity for the wallet coldkey.

The identity is public and stored on chain. Every field not passed as a flag is prompted for interactively, with Enter keeping its current value.

| Option | Type | What it does |
| --- | --- | --- |
| `--name` | str | Display name shown for this coldkey. |
| `--url` | str | Website associated with this identity. |
| `--description` | str | Short free-text description of who this key belongs to. |
| `--github-repo` | str | GitHub repository URL. |
| `--image` | str | Avatar or logo image URL. |
| `--discord` | str | Discord handle or server invite. |
| `--additional` | str | Any extra free-text information to publish. |

### `siltcli wallet get-identity`

Show on-chain identity for a coldkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

## `siltcli stake`

Query and manage stake. Chain staking (NPoS): `bond`, `nominate`, `unstake`, `rewards`, `payout`. Subnet stake: `add` buys alpha on the order book and stakes it; `remove` sells from a stake. Use `siltcli alpha` to stake/unstake without trading.

### `siltcli stake add`

Stake SILT on a validator: buy alpha on the order book, staked to `hotkey`.

siltcli's `stake add`, on Silt. There is no pool, so staking SILT means buying the subnet's alpha from people selling it; the alpha lands staked to `hotkey` (the wallet's own hotkey by default). By default it acts like a market order: up to `tolerance` past the best ask, and only the SILT that fills now is sent (the rest stays in the wallet). Give `price` and `rest` to wait on the book instead.

Cost: the SILT transaction fee; a resting offer also holds a 0.01 SILT deposit, returned when it fills or is cancelled. Can't undo: fills are final trades; getting SILT back means selling the alpha. Takes: one block (about 3 s); a resting offer waits until someone trades against it or you cancel it (offers do not expire).

Verify afterwards: siltcli query offers

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha is traded against SILT. (required) |
| `--amount-silt,--amount` | str | SILT to spend. (required) |
| `--price` | str | Limit price in SILT per alpha, as a decimal (e.g. 0.25). A buy never pays more, a sell never takes less. The exact on-chain ratio n/d is shown before signing. |
| `--stake-to` | str | Hotkey the stake is held on (the validator backing the position). |
| `--rest` `--no-rest` | bool | Leave any unfilled part on the book as a resting offer (holds a refundable 0.01 SILT deposit). Off: the book is read first and only the part that fills within the limit now is sent; the rest is not sent and stays with you. [default: no-rest] |
| `--tolerance` | float | Used only without --price: how far past the best opposite offer the limit may go, as a fraction (0.05 = 5%). [default: 0.05] |

### `siltcli stake remove`

Unstake to SILT: sell alpha straight from the stake on `hotkey`.

siltcli's `stake remove`, on Silt. The stake on `from_hotkey` (the wallet's own hotkey by default) is unstaked and sold into the bids. Without `rest` only the alpha that fills within the limit now is sent; the rest stays staked. To unstake without selling, use `alpha unstake` (instant, keeps the alpha).

Cost: the SILT transaction fee; a resting offer also holds a 0.01 SILT deposit, returned when it fills or is cancelled. Can't undo: fills are final trades. Takes: one block (about 3 s); a resting offer waits until someone trades against it or you cancel it (offers do not expire).

Verify afterwards: siltcli query offers

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha is traded against SILT. (required) |
| `--amount-alpha,--amount` | str | Alpha to sell, or `all` (with --from-hotkey). Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--price` | str | Limit price in SILT per alpha, as a decimal (e.g. 0.25). A buy never pays more, a sell never takes less. The exact on-chain ratio n/d is shown before signing. |
| `--from-hotkey` | str | Hotkey the stake is held on (the validator backing the position). |
| `--rest` `--no-rest` | bool | Leave any unfilled part on the book as a resting offer (holds a refundable 0.01 SILT deposit). Off: the book is read first and only the part that fills within the limit now is sent; the rest is not sent and stays with you. [default: no-rest] |
| `--tolerance` | float | Used only without --price: how far past the best opposite offer the limit may go, as a fraction (0.05 = 5%). [default: 0.05] |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli stake move`

Move staked alpha from one hotkey to another on the same subnet.

Re-delegates an existing position without passing through free alpha: the stake leaves the origin hotkey and lands on the destination hotkey, on the same subnet. Ownership stays with the signing coldkey; use `transfer_stake` to hand the position to another coldkey. Pass `all` to move the entire origin position.

Silt has no pools, so a move to another subnet would be a trade: sell on one subnet's order book and buy on the other's (`siltcli market`). The chain rejects a cross-subnet move with `CrossSubnetStakeMoveDisabled`.

| Option | Type | What it does |
| --- | --- | --- |
| `--origin-hotkey` | str | Hotkey the stake moves away from. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). (required) |
| `--dest-hotkey` | str | Hotkey the stake moves to. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). (required) |
| `--netuid` | int | Subnet the stake lives on. (required) |
| `--amount-alpha,--amount` | str | How much of the origin position to move, or `all`. Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli stake transfer`

Transfer stake ownership to another coldkey.

Hands the position itself to the destination coldkey: after this call that coldkey — not you — controls and can unstake those funds, so this is a transfer of value and is irreversible. Double-check the destination address. The stake stays on the same hotkey by default; pass a destination hotkey to re-delegate it in the same call (dispatched as `transfer_stake_and_hotkey`).

Conviction locks: a lock is a coldkey-wide floor (stake hotkey and lock hotkey may differ). Amounts at or below free (unlocked) alpha transfer without moving the lock. Amounts above free pull locked mass with the stake — that locked portion must land on the **receiver's** existing lock hotkey or the call fails with `LockHotkeyMismatch`. Fix: keep `hotkey_ss58` as the hotkey that holds the stake and set `dest_hotkey_ss58` to the receiver's lock hotkey (see `siltcli stake list` / `siltcli conviction show`). Pulling from the lock hotkey when the stake still sits elsewhere fails with `NotEnoughStakeToWithdraw`. See the conviction guide's "Transferring locked stake" section.

Silt: the stake stays on the same subnet. Moving value to another subnet is a trade and goes through the order book. Fails with `TransferDisallowed` when the subnet owner has disabled stake transfers on the origin or destination subnet. A spend-cap policy treats this as an unbounded spend and blocks it until the cap is raised. Use `move_stake` to re-delegate without changing owners. Pass `all` to hand over the entire origin position; on chain (spec 469+) `alpha_amount = u64::MAX` means the same and is resolved against the live position at execution, so a figure copied from a `StakeAdded` event — which can read one rao above the position — is not needed. A call that fails is charged the work it did, not its declared weight.

| Option | Type | What it does |
| --- | --- | --- |
| `--dest-coldkey,--dest` | str | Coldkey that becomes the new owner of the stake. Destination account (a coldkey, not a hotkey): Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name. Omit this flag on a terminal to pick from the address book. (required) |
| `--hotkey` | str | Hotkey the stake is held on (the validator backing the position). Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--netuid` | int | Subnet the stake lives on. (required) |
| `--amount-alpha,--amount` | str | How much of the position to hand over, or `all`. Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--dest-hotkey` | str | Hotkey the stake lands on. Defaults to the origin hotkey. Required when the transfer moves locked alpha and the receiver already locks to a different hotkey — pass their lock hotkey (see `siltcli stake list` / `siltcli conviction show`). Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli stake bond`

Bond SILT for staking (Silt NPoS); adds to the bond if one exists.

The bonded SILT stays in your account but cannot be spent while bonded. Bonding alone earns nothing: then `nominate` validators (at least 1 SILT bonded) or `validate` (at least 1,000 SILT). Rewards are paid per era (24 hours) to `payee`: `Staked` adds them to the bond (default), `Stash` pays them to the account unbonded, `Account` to another address, `None` nowhere. The payee is set by the first bond; adding to a bond keeps the stored payee: a different `payee` is refused, change it with `set_payee` (`siltcli stake set-payee`).

Cost: the transaction fee in SILT; the bonded SILT is held, not spent. Undo: `unbond`. A nominator gets it back at once; a validator's own bond (or one that validated recently) waits BondingDuration, 28 eras (about 28 days) on mainnet, and stays slashable until then. Takes: the bond is held at once; it earns from the next era after you `nominate` or `validate`.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |
| `--amount-silt,--amount` | str | SILT to bond. Or pass `--max`. (required) |
| `--payee` | str | Where rewards go: Staked, Stash, Account, None (Staked = compound; None = nobody, the rewards are lost). Account(ADDRESS) pays another Silt address. Only for a first bond (default Staked); adding to a bond keeps the stored payee (change it with `stake set-payee`). |
| `--payee-account` | str | Address that receives rewards when --payee Account. |
| `--max` | bool | Bond everything free except a fee reserve (0.01 SILT, plus the existential deposit), so the account can still pay to nominate, unstake or send. |

### `siltcli stake nominate`

Nominate up to 16 validators with your bonded SILT.

Replaces any earlier nominations, from the next era's election. Your bond backs the elected validators you chose; rewards are shared per era by stake, after each validator's commission. Nominators are never slashed, and can unstake at once (`unbond`).

Cost: the transaction fee in SILT; nothing is spent or locked beyond your bond. Undo: nominate again (replaces the list) or `chill`. Takes: effective from the next era's election (eras last 24 hours).

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |
| `--validators` | str | Validator stash addresses (1 to 16). Comma-separated values (e.g. 1,2) or a JSON list. (required) |

### `siltcli stake unstake`

Unstake bonded SILT: instant for nominators, 28 eras for validators.

A stash that is not a validator, and was not one within the chain's BondingDuration, gets the SILT back at once. Unstaking during an era forfeits that era's reward on the unstaked part. A validator's (or recent validator's) bond unbonds over BondingDuration and stays slashable; then `withdraw` frees it. Unbonding below the minimum bond needs `chill` first.

Cost: the transaction fee in SILT, plus this era's reward on the unstaked part. Can't be undone: the era's reward on that part is forfeited; bond again to restake. Takes: instant for nominators. For validators, BondingDuration eras: 28 eras (about 28 days, eras last 24 hours) on mainnet. `siltcli stake status` reads the chain's value and shows the eras left and an approximate date for each unbonding amount.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |
| `--amount-silt,--amount` | str | SILT to unstake, or `all`. Pass `all` for the entire available amount. (required) |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli stake withdraw`

Free SILT whose unbonding has finished (validators; 28 eras on mainnet).

Nominator unstakes are instant and need no withdraw. `siltcli stake status` shows the eras left for each unbonding amount.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli stake set-payee`

Change where this account's staking rewards go.

Pays each era's reward to `payee`: `Staked` adds it to the bond, `Stash` to the account unbonded, `Account` to another Silt address (checked like any destination), `None` to nobody (the reward is lost). The account must be bonded. The review shows the current payee and the new one.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |
| `--payee` | str | Where rewards go: Staked, Stash, Account, None (Staked = compound; None = nobody, the rewards are lost). Account(ADDRESS) pays another Silt address. (required) |
| `--payee-account` | str | Address that receives rewards when --payee Account. |

### `siltcli stake status`

Show an account's chain staking: bond, role, nominations, unbonding, payee.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli stake rewards`

Show your staking rewards per era: your estimated share, and whether it's paid.

Rewards are paid automatically; you don't have to do anything. The default view covers your own validator and the validators you nominate now. --history covers every validator you backed in each era, past nominations included, with totals for that era range; add --blocks N to list the exact payouts you received in the last N blocks. Shares are estimates: unstaking during an era gives up part of that era's reward.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |
| `--unpaid` | bool | Only eras not paid out yet. |
| `--history` | bool | Every validator you backed in each era (past nominations too), with totals. |
| `--eras` | int range | [1<=x<=84]      With --history: past eras. [default: 84] |
| `--blocks` | int range | [0<=x<=201600]  With --history: also scan this many recent blocks for the exact payouts you received (28,800 blocks is about a day; each block is one lookup). [default: 0] |

### `siltcli stake payout`

Pay out unpaid era rewards: yours by default, or any validator's eras.

Without options it finds every unpaid era of your validator and the validators you nominate, and pays them in one all-or-nothing transaction. With `--validator` and `--era` it pays exactly those (anyone may pay any validator's eras; the caller pays only the fee).

| Option | Type | What it does |
| --- | --- | --- |
| `--validator` | str | Validator stash to pay out (default: every validator with unpaid eras for you). |
| `--era` | list[int] | Era to pay (repeatable; default: every unpaid era found). |

### `siltcli stake rebond`

Cancel unbonding: put SILT that is still unbonding back to work (validators).

A validator's unbond takes 28 eras. Until it finishes, `rebond` returns part or all of it to the active bond, newest unbonding first, so it earns and backs your validator again (and is slashable again). Nominators unstake instantly, so they have nothing to rebond. `all` is read from the chain once, before the review, and that exact amount is signed.

| Option | Type | What it does |
| --- | --- | --- |
| `--amount-silt` | str | Unbonding SILT to put back to work, or `all` (everything still unbonding). *(required)* |

### `siltcli stake show`

Show stake held by a coldkey on a hotkey within a subnet (in the subnet's own currency).

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--netuid` | int | Numeric identifier of the subnet the command operates on. *(required)* |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli stake list`

List stake per subnet for a coldkey (or all wallets with --all).

One table row per validator position: netuid, alpha amount, locked, an estimate in SILT at the subnet's last trade, validator, hotkey, sorted by the estimate, largest first. Alpha on a subnet that has never traded shows its amount marked "no price yet" and is never hidden as dust. When a conviction lock is active, the subnet's locked mass shows on its largest position. JSON carries the same lock fields on each row.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |
| `--all` `-a` | bool | List stake for every wallet. |
| `--dust` | bool | Also show dust: positions on a traded subnet worth under 0.001 SILT at the last trade. Alpha on a subnet with no price yet is never hidden. JSON always includes every position. |

### `siltcli stake auto`

List auto-stake destinations for a coldkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli stake set-auto`

Set auto-stake destination for a subnet.

All future rewards the wallet coldkey earns on the subnet are then staked automatically to the chosen hotkey (the wallet's own hotkey by default) instead of accruing unstaked.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose future rewards are auto-staked. *(required)* |
| `--hotkey` | str | Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli stake child`

Child hotkeys are switched off on Silt. `child get` still reads.

#### `siltcli stake child get`

Show child hotkeys assigned to a parent hotkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Numeric identifier of the subnet the command operates on. *(required)* |
| `--hotkey` | str | Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

## `siltcli validator`

Run a chain validator: validate with a commission, set the consensus key, chill, and list validators. Bond first with `siltcli stake bond` (1,000 SILT minimum).

### `siltcli validator validate`

Offer to validate, with a commission. Needs 1,000 SILT bonded and a key.

From the next election the stash is a validator candidate; the chain elects the most-backed candidates up to the validator count (1 at launch). Set the consensus key with `set_validator_key` before the election. Commission (0-100%) is taken from the validator's era reward before the rest is shared by stake; validators also earn on their own stake. A validator's own bond is slashable and unbonds over 28 eras.

Cost: the transaction fee in SILT. Risk: the validator's own bond can be slashed for misbehaviour (slashes wait 27 eras so the stewards can cancel a wrong one). Undo: `chill` from the next era; the bond then still unbonds over 28 eras (about 28 days) on mainnet.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |
| `--commission` | float | Commission in percent, 0 to 100. (required) |
| `--blocked` `--no-blocked` | bool | Refuse new nominations (existing ones stay). [default: no-blocked] |

### `siltcli validator set-keys`

Register or rotate your validator's ML-DSA-65 consensus key.

Make the key and its proof of possession on the validator node (`node-subtensor seat-key generate`, then the command printed by `siltcli validator pop-command`). The proof binds the key to this account and this chain. A new key takes effect from the next session in which the account is an elected validator.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |
| `--public-key` | str | Validator public key (hex, 1952 bytes ML-DSA-65), from `node-subtensor seat-key generate`. (required) |
| `--pop` | str | Proof of possession (hex, 3309 bytes), from `node-subtensor seat-key sign-pop` (see `siltcli validator pop-command`). (required) |

### `siltcli validator chill`

Stop validating or nominating, from the next era. The bond stays bonded.

A stash that validated still unbonds over 28 eras after chilling.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli validator pop-command`

Print the node command that makes the proof of possession for `validator set-keys`.

Run it on the validator node that holds the key; pass its output as `--pop`. The proof binds the key to this wallet's coldkey (the stash) and this chain.

| Option | Type | What it does |
| --- | --- | --- |
| `--key-hash` | str | Key hash printed by `node-subtensor seat-key generate`. |

### `siltcli validator list`

List validator candidates: elected or waiting, commission, self-bond, backing.

| Option | Type | What it does |
| --- | --- | --- |

## `siltcli order`

Place and manage orders on a subnet's alpha/SILT book: buy, sell, update, cancel, list yours. Prices are SILT per alpha.

### `siltcli order buy`

Buy alpha with SILT on a subnet's order book.

Spends up to `amount_silt` SILT at prices up to `price`. Bought alpha is staked to `stake_to` when given, else to the coldkey's auto-stake hotkey for the subnet, else credited as free alpha (staked by default). Without `price` the limit is the best ask plus `tolerance`, so it acts like a market buy. With `rest` the unfilled part stays on the book as a bid. Without it, the book is read first and only the SILT that fills within the limit now is sent; the rest is not sent.

Cost: the SILT transaction fee; a resting offer also holds a 0.01 SILT deposit, returned when it fills or is cancelled. Can't undo: fills are final trades. Takes: one block (about 3 s); a resting offer waits until someone trades against it or you cancel it (offers do not expire).

Verify afterwards: siltcli query offers

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha is traded against SILT. (required) |
| `--amount-silt,--amount` | str | SILT to spend. (required) |
| `--price` | str | Limit price in SILT per alpha, as a decimal (e.g. 0.25). A buy never pays more, a sell never takes less. The exact on-chain ratio n/d is shown before signing. |
| `--stake-to` | str | Validator hotkey the bought alpha is staked to. |
| `--rest` `--no-rest` | bool | Leave any unfilled part on the book as a resting offer (holds a refundable 0.01 SILT deposit). Off: the book is read first and only the part that fills within the limit now is sent; the rest is not sent and stays with you. [default: no-rest] |
| `--tolerance` | float | Used only without --price: how far past the best opposite offer the limit may go, as a fraction (0.05 = 5%). [default: 0.05] |

### `siltcli order sell`

Sell alpha for SILT on a subnet's order book.

Sells `amount_alpha` at prices down to `price`. The alpha comes from free alpha, or straight out of the stake on `from_hotkey` (unstaked first, with the `unstake_alpha` rules). Without `price` the limit is the best bid minus `tolerance`. With `rest` the unsold part stays on the book as an ask. Without it, the book is read first and only the alpha that fills within the limit now is sent; the rest is not sent and stays where it is (free alpha, or the stake).

Cost: the SILT transaction fee; a resting offer also holds a 0.01 SILT deposit, returned when it fills or is cancelled. Can't undo: fills are final trades. Takes: one block (about 3 s); a resting offer waits until someone trades against it or you cancel it (offers do not expire).

Verify afterwards: siltcli query offers

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha is traded against SILT. (required) |
| `--amount-alpha,--amount` | str | Alpha to sell, or `all` (with --from-hotkey). Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--price` | str | Limit price in SILT per alpha, as a decimal (e.g. 0.25). A buy never pays more, a sell never takes less. The exact on-chain ratio n/d is shown before signing. |
| `--from-hotkey` | str | Sell straight from the stake on this hotkey instead of free alpha. |
| `--rest` `--no-rest` | bool | Leave any unfilled part on the book as a resting offer (holds a refundable 0.01 SILT deposit). Off: the book is read first and only the part that fills within the limit now is sent; the rest is not sent and stays with you. [default: no-rest] |
| `--tolerance` | float | Used only without --price: how far past the best opposite offer the limit may go, as a fraction (0.05 = 5%). [default: 0.05] |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli order update`

Change an open offer's amount and price (Stellar's manage-offer).

If the new price crosses the book the offer trades first; what is left rests. An amount of 0 deletes the offer and refunds escrow and deposit. A larger amount or a new price sends the offer to the back of its price level; its id stays the same.

Cost: the SILT transaction fee; a larger amount moves more SILT or alpha into escrow. Can't undo: any part that trades is final. Takes: one block.

Verify afterwards: siltcli query offer

| Option | Type | What it does |
| --- | --- | --- |
| `--offer-id` | int | Id of your open offer (see `market orders`). (required) |
| `--price` | str | Limit price in SILT per alpha, as a decimal (e.g. 0.25). A buy never pays more, a sell never takes less. The exact on-chain ratio n/d is shown before signing. (required) |
| `--amount` | str | New remaining amount: SILT for a buy offer, alpha for a sell offer. Omit to keep what is left; 0 cancels. |

### `siltcli order cancel`

Cancel an open offer: its escrow and deposit come back at once.

Works even when the subnet is not tradable, so escrow can always be withdrawn. Alpha from a sell that unstaked returns as free alpha.

Cost: the SILT transaction fee. The escrowed SILT or alpha and the 0.01 SILT deposit come back. Takes: one block.

Verify afterwards: siltcli query offers

| Option | Type | What it does |
| --- | --- | --- |
| `--offer-id` | int | Id of your open offer (see `market orders`). (required) |

### `siltcli order list`

List open offers of a coldkey (the wallet by default), with escrow and deposit.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

## `siltcli book`

Look at a subnet's order book: both sides, price, and quotes.

### `siltcli book show`

Show both sides of a subnet's book, best price first.

Bids are buy offers (SILT waiting to buy alpha); asks are sell offers (alpha waiting to be sold). Amounts are summed per price level.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha/SILT book to use. *(required)* |
| `--depth` | int range | [1<=x<=256]  Price levels per side. [default: 10] |

### `siltcli book price`

Show a subnet's last trade price in SILT, and the best bid and ask.

Display only: one trade of any size sets the last trade price, and nothing in the protocol reads the alpha price. A subnet that has never traded shows "no price yet".

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha/SILT book to use. *(required)* |

### `siltcli book quote`

Estimate a market buy or sell against the current book (no transaction).

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha/SILT book to use. *(required)* |
| `--buy` | str | Estimate spending this much SILT. |
| `--sell` | str | Estimate selling this much alpha. |

## `siltcli alpha`

Free vs staked alpha: see both, stake free alpha, unstake to free (instant), send free alpha. Nothing here trades.

### `siltcli alpha stake`

Stake free alpha to a validator hotkey on the same subnet.

Moves alpha the coldkey already holds as free alpha onto `hotkey` so it earns dividends. No SILT changes hands and no trade happens. Pass `all` to stake every free alpha on the subnet. Fails with `NotEnoughFreeAlpha` when the coldkey holds less free alpha than asked.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet the stake lives on. (required) |
| `--amount-alpha,--amount` | str | Free alpha to stake, or `all`. Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--hotkey` | str | Validator hotkey to stake to. Defaults to the wallet's own hotkey. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli alpha unstake`

Unstake alpha from a hotkey into free alpha, instantly.

The alpha stays yours on the same subnet; it just stops earning dividends. Nothing is sold: to turn alpha into SILT, sell it on the order book (`siltcli market sell` or `siltcli stake remove`). There is no cooldown. Conviction locks and the minimum-stake rule still apply.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet the stake lives on. (required) |
| `--amount-alpha,--amount` | str | Staked alpha to unstake, or `all`. Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--hotkey` | str | Hotkey the stake is held on (the validator backing the position). Defaults to the wallet's own hotkey. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli alpha transfer`

Send free alpha to another coldkey on the same subnet.

Irreversible: the destination coldkey owns the alpha afterwards. Only free alpha moves; unstake first (`unstake_alpha`) to send staked alpha, or use `transfer_stake` to hand over a staked position as is.

| Option | Type | What it does |
| --- | --- | --- |
| `--dest-coldkey,--dest` | str | Coldkey that receives the alpha. Destination account (a coldkey, not a hotkey): Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name. Omit this flag on a terminal to pick from the address book. (required) |
| `--netuid` | int | Subnet the stake lives on. (required) |
| `--amount-alpha,--amount` | str | Free alpha to send, or `all`. Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli alpha balance`

Free and staked alpha per subnet for a coldkey, with an estimate at each subnet's last trade.

The estimate is for display: one trade of any size sets the last trade price, and a real sale moves the book. A subnet that has never traded shows "no price yet"; its alpha is still listed by amount.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

## `siltcli market`

Trade alpha against SILT on each subnet's order book: book, price, quotes, buy, sell, your open offers, update and cancel. Prices are SILT per alpha.

From runtime 513, a market order placed without `--rest` fills what it can immediately and returns the unfilled part. It no longer rests on the book.

### `siltcli market buy`

Buy alpha with SILT on a subnet's order book.

Spends up to `amount_silt` SILT at prices up to `price`. Bought alpha is staked to `stake_to` when given, else to the coldkey's auto-stake hotkey for the subnet, else credited as free alpha (staked by default). Without `price` the limit is the best ask plus `tolerance`, so it acts like a market buy. With `rest` the unfilled part stays on the book as a bid. Without it, the book is read first and only the SILT that fills within the limit now is sent; the rest is not sent.

Cost: the SILT transaction fee; a resting offer also holds a 0.01 SILT deposit, returned when it fills or is cancelled. Can't undo: fills are final trades. Takes: one block (about 3 s); a resting offer waits until someone trades against it or you cancel it (offers do not expire).

Verify afterwards: siltcli query offers

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha is traded against SILT. (required) |
| `--amount-silt,--amount` | str | SILT to spend. (required) |
| `--price` | str | Limit price in SILT per alpha, as a decimal (e.g. 0.25). A buy never pays more, a sell never takes less. The exact on-chain ratio n/d is shown before signing. |
| `--stake-to` | str | Validator hotkey the bought alpha is staked to. |
| `--rest` `--no-rest` | bool | Leave any unfilled part on the book as a resting offer (holds a refundable 0.01 SILT deposit). Off: the book is read first and only the part that fills within the limit now is sent; the rest is not sent and stays with you. [default: no-rest] |
| `--tolerance` | float | Used only without --price: how far past the best opposite offer the limit may go, as a fraction (0.05 = 5%). [default: 0.05] |

### `siltcli market sell`

Sell alpha for SILT on a subnet's order book.

Sells `amount_alpha` at prices down to `price`. The alpha comes from free alpha, or straight out of the stake on `from_hotkey` (unstaked first, with the `unstake_alpha` rules). Without `price` the limit is the best bid minus `tolerance`. With `rest` the unsold part stays on the book as an ask. Without it, the book is read first and only the alpha that fills within the limit now is sent; the rest is not sent and stays where it is (free alpha, or the stake).

Cost: the SILT transaction fee; a resting offer also holds a 0.01 SILT deposit, returned when it fills or is cancelled. Can't undo: fills are final trades. Takes: one block (about 3 s); a resting offer waits until someone trades against it or you cancel it (offers do not expire).

Verify afterwards: siltcli query offers

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha is traded against SILT. (required) |
| `--amount-alpha,--amount` | str | Alpha to sell, or `all` (with --from-hotkey). Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--price` | str | Limit price in SILT per alpha, as a decimal (e.g. 0.25). A buy never pays more, a sell never takes less. The exact on-chain ratio n/d is shown before signing. |
| `--from-hotkey` | str | Sell straight from the stake on this hotkey instead of free alpha. |
| `--rest` `--no-rest` | bool | Leave any unfilled part on the book as a resting offer (holds a refundable 0.01 SILT deposit). Off: the book is read first and only the part that fills within the limit now is sent; the rest is not sent and stays with you. [default: no-rest] |
| `--tolerance` | float | Used only without --price: how far past the best opposite offer the limit may go, as a fraction (0.05 = 5%). [default: 0.05] |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli market update`

Change an open offer's amount and price (Stellar's manage-offer).

If the new price crosses the book the offer trades first; what is left rests. An amount of 0 deletes the offer and refunds escrow and deposit. A larger amount or a new price sends the offer to the back of its price level; its id stays the same.

Cost: the SILT transaction fee; a larger amount moves more SILT or alpha into escrow. Can't undo: any part that trades is final. Takes: one block.

Verify afterwards: siltcli query offer

| Option | Type | What it does |
| --- | --- | --- |
| `--offer-id` | int | Id of your open offer (see `market orders`). (required) |
| `--price` | str | Limit price in SILT per alpha, as a decimal (e.g. 0.25). A buy never pays more, a sell never takes less. The exact on-chain ratio n/d is shown before signing. (required) |
| `--amount` | str | New remaining amount: SILT for a buy offer, alpha for a sell offer. Omit to keep what is left; 0 cancels. |

### `siltcli market cancel`

Cancel an open offer: its escrow and deposit come back at once.

Works even when the subnet is not tradable, so escrow can always be withdrawn. Alpha from a sell that unstaked returns as free alpha.

Cost: the SILT transaction fee. The escrowed SILT or alpha and the 0.01 SILT deposit come back. Takes: one block.

Verify afterwards: siltcli query offers

| Option | Type | What it does |
| --- | --- | --- |
| `--offer-id` | int | Id of your open offer (see `market orders`). (required) |

### `siltcli market orders`

List open offers of a coldkey (the wallet by default), with escrow and deposit.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli market book`

Show both sides of a subnet's book, best price first.

Bids are buy offers (SILT waiting to buy alpha); asks are sell offers (alpha waiting to be sold). Amounts are summed per price level.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha/SILT book to use. *(required)* |
| `--depth` | int range | [1<=x<=256]  Price levels per side. [default: 10] |

### `siltcli market price`

Show a subnet's last trade price in SILT, and the best bid and ask.

Display only: one trade of any size sets the last trade price, and nothing in the protocol reads the alpha price. A subnet that has never traded shows "no price yet".

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha/SILT book to use. *(required)* |

### `siltcli market quote`

Estimate a market buy or sell against the current book (no transaction).

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha/SILT book to use. *(required)* |
| `--buy` | str | Estimate spending this much SILT. |
| `--sell` | str | Estimate selling this much alpha. |

## `siltcli service`

Subnet services: finding them, what they offer, calling them, and your balance at them.

### `siltcli service list`

List the services published on chain that siltcli can use.

--all adds the ones it cannot, and why; with --json every service is listed, with `usable` and `problem`.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Only this subnet's services. |
| `--all` | bool | Also list the services siltcli cannot use. |

### `siltcli service show`

Show a service and the operations it offers.

A `hotkey` operation requires a signature. An `optional` operation accepts one. An `open` operation needs no key. `siltcli service call --netuid N OPERATION --help` describes one.

With --json, each operation lists its inputs by the names --inputs takes; --schemas adds their JSON Schema.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet of the service. |
| `--service-hotkey` | str | A validator's hotkey, to use the service it published, not the subnet owner's. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). |
| `--document` |  | URL     Read the services document at this url, not the chain's, to try a service before publishing it. It must list --netuid and --service-hotkey in its publishers when they are given. Signing requires a local document and endpoint. |
| `--schemas` | bool | With --json, include every operation's input schema. |

### `siltcli service call`

Call an operation of a service.

siltcli service call --netuid 19 json-rpc-request --method system_health --id 1

siltcli --json service call --netuid 19 json-rpc-request --inputs '{"method": "system_health", "id": 1}'

Inputs follow the operation as flags (`max_tokens` is `--max-tokens`), or all at once as a JSON object with --inputs. `OPERATION --help` lists them, and without OPERATION the service's operations are listed. --inputs and --body read a file named with @ (@- reads stdin).

A service may charge your balance for a signed call. An optional operation is signed only when you name a wallet or hotkey (-w, -H, SILT_WALLET, SILT_WALLET_HOTKEY, or siltcli's config), and --unsigned leaves it unsigned even then.

With --json the answer is `{status, content_type, signed, body}` (`text` when the body is not JSON, `out` when it went to a file), and an error is JSON on stderr with a `code`. It exits 2 when the call does not fit the operation, and 1 for any other failure, an HTTP error among them.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet of the service. |
| `--inputs` |  | JSON                    The inputs as one JSON object, by name (@FILE, @- for stdin); flags add to it. |
| `--out` | path | Write the response body to this file (- for stdout). A binary response, or one without a content type, goes to a temporary file without it. |
| `--service-hotkey` | str | A validator's hotkey, to use the service it published, not the subnet owner's. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). |
| `--body` | str | The whole body: JSON, or the text or bytes of a body that is not JSON (@FILE, @- for stdin). |
| `--file` |  | NAME=PATH               Send a file as the file input NAME (PATH - for stdin); repeat it for more. |
| `--dry-run` | bool | Validate and preview without sending. |
| `--unsigned` | bool | Call an optional operation without signing. |
| `--timeout` | float range | [x>=0.1]  Seconds the call may take, or each wait for more of a body written out as it arrives. [default: 60.0] |
| `--document` |  | URL                     Read the services document at this url, not the chain's, to try a service before publishing it. It must list --netuid and --service-hotkey in its publishers when they are given. Signing requires a local document and endpoint. |

### `siltcli service key`

Call a service's signed key operation. Use --netuid N to list its actions, or create, list or revoke with --netuid N --help for the operation's inputs.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet of the service. |
| `--inputs` |  | JSON                    The inputs as one JSON object, by name (@FILE, @- for stdin); flags add to it. |
| `--out` | path | Write the response body to this file (- for stdout). A binary response, or one without a content type, goes to a temporary file without it. |
| `--service-hotkey` | str | A validator's hotkey, to use the service it published, not the subnet owner's. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). |
| `--body` | str | The whole body: JSON, or the text or bytes of a body that is not JSON (@FILE, @- for stdin). |
| `--file` |  | NAME=PATH               Send a file as the file input NAME (PATH - for stdin); repeat it for more. |
| `--dry-run` | bool | Validate and preview without sending. |
| `--unsigned` | bool | Call an optional operation without signing. |
| `--timeout` | float range | [x>=0.1]  Seconds the call may take, or each wait for more of a body written out as it arrives. [default: 60.0] |
| `--document` |  | URL                     Read the services document at this url, not the chain's, to try a service before publishing it. It must list --netuid and --service-hotkey in its publishers when they are given. Signing requires a local document and endpoint. |

### `siltcli service balance`

Show what a hotkey can still spend at a service.

Reads your wallet's hotkey (-w, -H), signing when the service asks for it. --hotkey reads any other hotkey without a wallet, where the service shows balances to anyone.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet of the service. *(required)* |
| `--hotkey` | str | Read this hotkey's balance (an address), not your wallet's. |
| `--service-hotkey` | str | A validator's hotkey, to use the service it published, not the subnet owner's. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). |

## `siltcli subnets`

Inspect subnets.

### `siltcli subnets list`

List all subnets: name, last trade price of alpha, alpha emission, neuron burn and lifecycle.

Silt subnets are permanent: none is ever dissolved or pruned.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli subnets show`

Show one subnet: lifecycle, owner, identity, registration, and capacity.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli subnets hyperparameters`

Show subnet hyperparameters.

| Option | Type | What it does |
| --- | --- | --- |
| `--name` | str | Explain a single hyperparameter in detail, including the command that changes it. |

### `siltcli subnets price`

Show a subnet's last trade price in SILT, and the best bid and ask.

Display only: one trade of any size sets the last trade price, and nothing in the protocol reads the alpha price. A subnet that has never traded shows "no price yet".

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Numeric identifier of the subnet. *(required)* |

### `siltcli subnets conviction`

Show conviction for one hotkey, or every locked hotkey on a subnet.

Without `--hotkey`, lists each hotkey holding locked stake: its locked alpha, conviction, and the estimated time until its own conviction exceeds 18% of the subnet's eligible alpha — the single-hotkey gate that reassigns subnet ownership.

Automatic subnet-ownership change by conviction is not part of Silt: the gate is shown for information only and ownership does not change.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Numeric identifier of the subnet. *(required)* |
| `--hotkey` | str | Show conviction for this hotkey only: a Silt address, address-book name, or a local hotkey name. Omit to list every locked hotkey. |
| `--all` | bool | Also show negligible locks. JSON always includes every lock. |

### `siltcli subnets metagraph`

Show metagraph data for a subnet.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli subnets get-identity`

Show subnet identity metadata.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli subnets burn-cost`

Show the SILT burned to register a hotkey (neuron) on a subnet, and when.

There is no per-interval limit: each registration raises the price, which then decays. Also says whether the owner has registration turned on.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli subnets create-cost`

Show the SILT burned to create a new subnet right now, and when one can register.

Starts at 1 SILT, doubles with each registration and decays back toward 1 SILT. It is burned: nothing is locked or refunded. Network-wide, one new subnet can register per 28,800 blocks (about a day).

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli subnets register`

Register a hotkey (a neuron UID) on a subnet by burning SILT.

Burns the subnet's current registration cost from the wallet coldkey. It is a pure burn: there is no miner collateral and no refund. Check the cost first with `siltcli subnets burn-cost NETUID`. There is no per-interval limit: each registration raises the price, which then decays. The review shows the price and when; a registration the chain would refuse (turned off, hotkey already registered) is refused before signing.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to register on. *(required)* |
| `--hotkey` | str | Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli subnets create`

Register a new subnet by burning SILT. Subnets are permanent.

Creates a new subnet owned by the wallet coldkey and burns the current cost (see `siltcli subnets create-cost`): 1 SILT, doubling with each registration and decaying back toward 1 SILT. Nothing is locked or refunded, and the subnet can never be dissolved or pruned. It does not emit until its owner activates it with `siltcli hparams start`. The first 439 subnets each get a glyph; a ticker is optional (`SILT` is reserved).

Network-wide, one new subnet can register per 28,800 blocks (about a day), and not before the chain's start block. The review shows the price and when; if it isn't open yet, siltcli says when and stops before signing.

| Option | Type | What it does |
| --- | --- | --- |
| `--ticker` | str | Optional ticker for the subnet's alpha: 1 to 8 capital letters or digits, starting with a letter. SILT is reserved. |
| `--confirm-endpoint` | str | A second node, trusted separately from --network, that must report the same price (or set SILTCLI_CONFIRM_ENDPOINT). Without one the price comes from one node. |

### `siltcli subnets set-identity`

Set subnet identity metadata (subnet owner).

Only the subnet owner can call this. The chain replaces the whole identity, so every field not passed as a flag is prompted for interactively, with Enter keeping its current value.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet the identity is for; the signer must be its owner. *(required)* |
| `--name` | str | Display name shown for the subnet. |
| `--github-repo` | str | GitHub repository URL for the subnet's code. |
| `--contact` | str | Contact address for the subnet operators. |
| `--url` | str | Website for the subnet. |
| `--discord` | str | Discord handle or server invite. |
| `--description` | str | Short free-text description of what the subnet does. |
| `--logo-url` | str | Logo image URL for the subnet. |
| `--additional` | str | Any extra free-text information to publish. |

### `siltcli subnets emission`

Subnet emission weights: how a subnet splits its alpha emission between burn, recycle, the owner, validators and miners.

Only the subnet owner coldkey can change the vector, subject to the configured per-subnet rate limit (1,440 blocks, 72 minutes, by default). The chain's rules: burn + recycle together at most 33%, owner at most 33%, validator at most 50%, miner at least 33%, and all five add up to exactly 100%. Add --dry-run to any write to preview every slot before and after; --json for machine-readable output.

Exit codes: 0 done; 1 subnet missing, change blocked right now, or rejected by the chain; 2 invalid input or a vector the chain's rules would reject.

#### `siltcli subnets emission show`

Show the emission split, the allowed ranges and the next change window.

Example: siltcli subnets emission show --netuid 4

JSON fields: netuid, block, weights (u64 parts), shares (0..1), gamma_share (parts), gamma_shares{netuid: parts} (left over from gamma, which Silt removed), limits{slot: min, max, min_parts, max_parts, why}, rate_limit{limit_blocks, last_change_block, next_allowed_block, blocks_until_allowed, owner_can_change_now}.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Numeric identifier of the subnet. *(required)* |

#### `siltcli subnets emission set`

Set all five slots in one go.

The chain's rules: burn + recycle together at most 33%, owner at most 33%, validator at most 50%, miner at least 33%, and all five add up to exactly 100%.

Example: siltcli subnets emission set --netuid 4 --owner 18% --validator 20% --miner 62% --dry-run Example with burn: siltcli subnets emission set --netuid 4 --burn 5% --owner 10% --validator 40% --miner 45%

Exit codes: 0 done; 1 subnet missing, change blocked right now, or rejected by the chain; 2 invalid input or a vector the chain's rules would reject.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Numeric identifier of the subnet. *(required)* |
| `--owner` | str | Owner share. A percentage (41%), a 0..1 fraction (0.41), or raw u64 parts. *(required)* |
| `--validator` | str | Validator share. A percentage (41%), a 0..1 fraction (0.41), or raw u64 parts. *(required)* |
| `--miner` | str | Miner share. A percentage (41%), a 0..1 fraction (0.41), or raw u64 parts. *(required)* |
| `--burn` | str | Burn share (default 0). A percentage (41%), a 0..1 fraction (0.41), or raw u64 parts. [default: 0] |
| `--recycle` | str | Recycle share (default 0). A percentage (41%), a 0..1 fraction (0.41), or raw u64 parts. [default: 0] |
| `--no-gamma` | bool | On a chain that still has gamma shares (Silt removed gamma): remove them all. |

#### `siltcli subnets emission set-value`

Set one slot; the other slots are rescaled to fill the rest.

The untouched slots keep their ratio: lowering owner from 18% to 10% hands the 8% to the other non-zero slots in their current proportions.

Example: siltcli subnets emission set-value --netuid 4 --slot validator --value 20% --dry-run

Exit codes: 0 done; 1 subnet missing, change blocked right now, or rejected by the chain; 2 invalid input or a vector the chain's rules would reject.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Numeric identifier of the subnet. *(required)* |
| `--slot` | str | Slot to change: burn, recycle, owner, validator or miner. *(required)* |
| `--value` | str | New share for the slot. A percentage (41%), a 0..1 fraction (0.41), or raw u64 parts. *(required)* |

#### `siltcli subnets emission increase`

Raise one slot by an amount; the other slots are rescaled to fill the rest.

Example: siltcli subnets emission increase --netuid 4 --slot miner --by 5%

Exit codes: 0 done; 1 subnet missing, change blocked right now, or rejected by the chain; 2 invalid input or a vector the chain's rules would reject.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Numeric identifier of the subnet. *(required)* |
| `--slot` | str | Slot to change: burn, recycle, owner, validator or miner. *(required)* |
| `--by` | str | Amount to add to the slot. A percentage (41%), a 0..1 fraction (0.41), or raw u64 parts. *(required)* |

#### `siltcli subnets emission decrease`

Lower one slot by an amount; the other slots are rescaled to fill the rest.

Example: siltcli subnets emission decrease --netuid 4 --slot validator --by 10%

Exit codes: 0 done; 1 subnet missing, change blocked right now, or rejected by the chain; 2 invalid input or a vector the chain's rules would reject.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Numeric identifier of the subnet. *(required)* |
| `--slot` | str | Slot to change: burn, recycle, owner, validator or miner. *(required)* |
| `--by` | str | Amount to take from the slot. A percentage (41%), a 0..1 fraction (0.41), or raw u64 parts. *(required)* |

## `siltcli conviction`

Stake-lock and conviction. Locking stake is not part of Silt; reading locks still works.

### `siltcli conviction list`

List locks per subnet for a coldkey (optionally filtered by netuid).

Each subnet shows the locked amount, an estimate in SILT at the subnet's last trade ("no price yet" if it has never traded), and the hotkey the lock targets; JSON output carries the flat per-lock records.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |
| `--netuid` | int | Only show the lock on this subnet. |
| `--dust` | bool | Also show dust locks: on a traded subnet, worth under 0.001 SILT at the last trade. A lock on a subnet with no price yet is never hidden. JSON always includes every lock. |

### `siltcli conviction targeting`

List every coldkey's lock targeting a hotkey on a subnet.

The reverse of `list`: instead of the locks one coldkey created, this shows which coldkeys point conviction at the hotkey — the target-side view a subnet owner needs to see who is building conviction toward their keys. Also reports the hotkey's total conviction.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. *(required)* |
| `--hotkey` | str | Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli conviction show`

Show detailed lock state for one subnet.

Includes the raw lock record plus the conviction accrued by the hotkey the lock targets.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose lock to inspect. *(required)* |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli conviction add`

Lock alpha stake on a subnet hotkey (not part of Silt).

Not part of Silt: siltcli refuses it before signing. Reading locks still works.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet the locked stake lives on. *(required)* |
| `--amount-alpha,--amount` | str | How much of the existing unlocked stake to lock, or `all`. |
| `--all` | bool | Lock every unlocked alpha on the subnet (same as `--amount all`). |
| `--hotkey` | str | Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--perpetual` | bool | Also switch on perpetual mode (the lock never unlocks until you switch back); both go in one all-or-nothing transaction. |

### `siltcli conviction mode`

Set perpetual or decaying lock mode for a subnet (not part of Silt).

Not part of Silt: siltcli refuses it before signing. Reading locks still works.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose lock mode is changed. *(required)* |
| `--perpetual` `--decaying` | bool | True for perpetual mode (lock never decays), false for decaying mode. *(required)* |

### `siltcli conviction accept`

Opt this coldkey in or out of receiving locked alpha transfers.

A locked-stake transfer to a coldkey that has not opted in fails with `AccountRejectsLockedAlpha`; the receiver runs this once with `--allow` before the sender transfers. `conviction list` shows the current setting.

| Option | Type | What it does |
| --- | --- | --- |
| `--allow` `--reject` | bool | Whether this coldkey accepts incoming locked alpha (transfers of conviction-locked stake and coldkey swaps that carry locks). Coldkeys reject locked alpha by default. *(required)* |

### `siltcli conviction move`

Move an existing lock to a different hotkey (not part of Silt).

Not part of Silt: siltcli refuses it before signing. Reading locks still works.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet the lock lives on. *(required)* |
| `--destination-hotkey` | str | Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). *(required)* |

## `siltcli hparams`

Subnet-owner config and governance.

### `siltcli hparams set`

Set an owner-settable subnet hyperparameter.

Only the subnet owner coldkey can sign this. The change takes effect immediately, and some parameters are rate-limited by the chain. Use `siltcli hparams get` to see current values and per-parameter help.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to configure; the signer must be its owner. *(required)* |
| `--name` | str | Name of the hyperparameter to change; an unknown name lists the owner-settable ones. (required) |
| `--value` | str | Raw on-chain integer, or the human form with a decimal point (0..1 fraction for normalized params). SILT-valued params need the unit: '100 SILT' or '100000000000 rao'. (required) |

### `siltcli hparams get`

Show subnet hyperparameters.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Numeric identifier of the target subnet. *(required)* |
| `--name` | str | Explain a single hyperparameter in detail, including the command that changes it. |

### `siltcli hparams check-start`

Show when a subnet can call start_call.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Numeric identifier of the target subnet. *(required)* |

### `siltcli hparams start`

Start a registered subnet.

Only the subnet owner can call this, and only after the post-registration waiting period (see `siltcli hparams check-start`). It activates emissions for the subnet and cannot be undone.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to activate; the signer must be its owner. *(required)* |

### `siltcli hparams set-symbol`

Update a subnet symbol.

Only the subnet owner can call this. The symbol is the ticker shown for the subnet's alpha currency across explorers and the CLI.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose symbol to change; the signer must be its owner. *(required)* |
| `--symbol` | str | New token symbol; must be one of the chain's predefined symbols and not in use by another subnet. *(required)* |

### `siltcli hparams get-identity`

Show subnet identity metadata.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli hparams set-identity`

Set subnet identity metadata (subnet owner).

Only the subnet owner can call this. The chain replaces the whole identity, so every field not passed as a flag is prompted for interactively, with Enter keeping its current value.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet the identity is for; the signer must be its owner. *(required)* |
| `--name` | str | Display name shown for the subnet. |
| `--github-repo` | str | GitHub repository URL for the subnet's code. |
| `--contact` | str | Contact address for the subnet operators. |
| `--url` | str | Website for the subnet. |
| `--discord` | str | Discord handle or server invite. |
| `--description` | str | Short free-text description of what the subnet does. |
| `--logo-url` | str | Logo image URL for the subnet. |
| `--additional` | str | Any extra free-text information to publish. |

### `siltcli hparams trim`

Trim a subnet to at most max_n UIDs.

Only the subnet owner can call this. Neurons beyond the new maximum are deregistered immediately and lose their UIDs; they can only get back in by registering again.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to trim; the signer must be its owner. *(required)* |
| `--max-n` | int | New maximum number of UIDs; lowest-emission neurons above this are removed. *(required)* |

### `siltcli hparams trim-null-batch`

Prune one bounded Null batch; repeat the same target until completion.

Each transaction can remove at most 64 UIDs. Commit cleanup may produce a batch with no UID deletions. Check NullPruningTarget and SubnetworkN after inclusion; a successful receipt alone does not mean pruning is done.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Null subnet owned by the signer. *(required)* |
| `--target` | int | Final UID count, shared by every continuation. *(required)* |

### `siltcli hparams trim-null`

Prune sequential finalized Null batches for a return to Yuma.

Deregisters participants and may change survivor UIDs. Restart with the same target to resume from on-chain state. --switch-to-yuma is opt-in; without it, consensus remains Null. --dry-run previews one transaction. Each transaction uses the usual confirmation flow; --yes skips prompts.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int range | [1<=x<=4095] *(required)* |
| `--target` | int range | [1<=x<=65535]    Final population. Defaults to the pending target or floor(256 / mechanism_count). |
| `--switch-to-yuma` | bool | Switch to Yuma after pruning and its prerequisites pass. |
| `--wait-timeout` | float range | [1<=x<=86400]  Maximum seconds for each administration-window or switch-prerequisite wait. [default: 3600] |
| `--poll-seconds` | float range | [1<=x<=60]     Seconds between state polls while waiting. [default: 12] |
| `--max-batches` | int range | [1<=x<=4096]     Stop after this many batches; rerun to resume. [default: 256] |
| `--state-file` | path | Recovery record; default is beside siltcli config, keyed by chain and subnet. |

### `siltcli hparams mechanisms`

Subnet mechanism configuration.

#### `siltcli hparams mechanisms count`

Get or set mechanism count.

Without --value this is a read-only query. With --value it submits a transaction that only the subnet owner can sign.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Numeric identifier of the target subnet. *(required)* |
| `--value` | int | New mechanism count to set (subnet owner only). Omit to just display the current count. |

#### `siltcli hparams mechanisms emissions`

Show mechanism emission split.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Numeric identifier of the target subnet. *(required)* |

### `siltcli hparams get-take`

Show the delegate take for a hotkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli hparams set-take`

Set delegate take (delegates to tx set-take).

Signed by the coldkey that owns the hotkey. The take is the fraction of staker rewards the delegate keeps for itself; the chain bounds the allowed range and rate-limits changes.

| Option | Type | What it does |
| --- | --- | --- |
| `--take` | str | New take: a 0..1 fraction with a decimal point (e.g. 0.18) or the raw u16 integer (0..65535). (required) |
| `--hotkey` | str | Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

## `siltcli trades`

Show recent trades, newest first, from the chain's Trade events.

The chain keeps no trade history in storage, so this scans the last `--blocks` blocks (100 blocks is 5 minutes; up to 28,800, about a day). Each fill is at the resting (maker) offer's price. With --mine (or --ss58), only that account's fills, with the side it took.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to show (0 = every subnet). [default: 0] |
| `--blocks` | int range | [1<=x<=28800]  Recent blocks to scan, 3 seconds each (1,200 is an hour; 28,800 is a day). [default: 100] |
| `--mine` | bool | Only your wallet's trades (as the resting or the incoming order). |
| `--ss58` | str | Only this Silt address's trades (instead of --mine). |

## `siltcli overview`

Show every UID your hotkeys hold, with stake, emission, incentive and dividends.

Covers every wallet on disk unless `-w` names one. One table, grouped by subnet, for the UIDs `wallet registrations` lists: activity, alpha stake, incentive, emission per tempo, dividends, validator permit, and time since the UID last updated, all read at one block. `--netuid` shows a single subnet. `wallet overview` is the stake portfolio; `subnets metagraph` shows every neuron on a subnet.

| Option | Type | What it does |
| --- | --- | --- |
| `--all` `-a` | bool | Every wallet on disk, even when -w names one. |
| `--netuid` | int | Only this subnet. |

## `siltcli addr`

Save and reuse named Silt addresses.

### `siltcli addr add`

Save a named address: `siltcli addr add triumph-a 5FHne...`.

With `--vault`, the address is scanned from your Polkadot Vault phone instead of typed: `siltcli addr add my-vault --vault`. With `--extension`, it is picked from your browser extension via the local bridge: `siltcli addr add my-ext --extension`. Both also tag the contact so a multisig co-sign is just `--signatory <name>` — and a bare `-w <multisig>` run can plan the member's approval automatically.

To tag an existing contact without re-scanning: `siltcli addr add VAULT --signer vault`.

| Option | Type | What it does |
| --- | --- | --- |
| `--vault` | bool | Scan the address from a Polkadot Vault phone via the webcam (open the key in Vault so its QR is on screen). Tags the contact as a vault signer so `--signatory NAME` infers `--signer vault`. |
| `--extension` | bool | Pick the address from your browser extension (polkadot{.js}, Talisman, ...) via the local bridge. Tags the contact as an extension signer so `--signatory NAME` infers `--signer extension`. |
| `--signer` | str | How this contact signs when it is a multisig member: vault, ledger, or extension. Implied by --vault / --extension. Lets `--signatory NAME` pick the backend without extra flags. |
| `--note` | str | Optional note stored with the entry. |

### `siltcli addr save`

Alias for `add`: `siltcli addr save triumph-a 5FHne...`.

| Option | Type | What it does |
| --- | --- | --- |
| `--note` | str | Optional note stored with the entry. |

### `siltcli addr list`

List saved address-book entries.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli addr show`

Show one saved address.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli addr remove`

Remove a saved address.

| Option | Type | What it does |
| --- | --- | --- |

## `siltcli commitments`

Publish independent channel commitments.

### `siltcli commitments commit`

Publish a channel commitment signed and paid for by the coldkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet containing the target hotkey. *(required)* |
| `--data` | str | UTF-8 text, hex with --hex, or empty text to clear. *(required)* |
| `--mechid` | int | Mechanism whose channel to publish on. [default: 0] |
| `--channel` | int | Independent channel index (0..255). [default: 0] |
| `--hotkey` | str | Hotkey publishing the commitment; defaults to the wallet hotkey. |
| `--max-burn` | str | Maximum current SILT burn accepted (exact decimal). [default: 0] |
| `--hex` | bool | Interpret --data as hexadecimal instead of UTF-8. |
| `--reveal-round` | int | Future drand round for a timelocked commitment. |

### `siltcli commitments price`

Show the live decayed burn price and stored channel configuration.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose commitment channel to inspect. *(required)* |
| `--mechid` | int | Mechanism whose channel to inspect. [default: 0] |
| `--channel` | int | Independent channel index (0..255). [default: 0] |

### `siltcli commitments show`

Show a hotkey's independent channel commitment.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet containing the target hotkey. *(required)* |
| `--hotkey` | str | Hotkey whose commitment to show; defaults to the wallet hotkey. |
| `--mechid` | int | Mechanism whose channel to inspect. [default: 0] |
| `--channel` | int | Independent channel index (0..255). [default: 0] |

### `siltcli commitments burn-config`

Set one owner-controlled commitment burn parameter.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet owned by the signing coldkey. *(required)* |
| `--name` | str | Burn parameter: enabled, min_burn, max_burn, half_life, or increase_mult. *(required)* |
| `--value` | str | Enabled flag, SILT min/max, half-life in blocks, or decimal in 1..3. *(required)* |
| `--mechid` | int | Mechanism whose channel to configure. [default: 0] |
| `--channel` | int | Independent channel index (0..255). [default: 0] |

## `siltcli proxy`

On-chain proxy management, protected accounts, and the local proxy book.

### `siltcli proxy fund`

Fund a protected account's controller after migration, using a separate wallet.

| Option | Type | What it does |
| --- | --- | --- |
| `--from-wallet` | str | Separate wallet paying the top-up. *(required)* |

### `siltcli proxy create`

Create a pure proxy account.

Spawns a fresh keyless account with your coldkey registered as its proxy. The spawned address (from the chain's PureCreated event) and the creation block height / extrinsic index are shown in the result; pass --name to record them in the local proxy book so `--proxy-for NAME` and `siltcli proxy kill NAME` work later.

| Option | Type | What it does |
| --- | --- | --- |
| `--proxy-type` | Any|Owner|NonCritical|NonTransfer|Senate|NonFungible|Triumvirate|Governance|Staking|Regist  Scope of calls the delegation covers. One of: Any, Owner, NonCritical, NonTransfer, Senate, ration|Transfer|SmallTransfer|RootWeights|ChildKeys|SudoUncheckedSetCode|SwapHotkey|SubnetL  NonFungible, Triumvirate, Governance, Staking, Registration, Transfer, SmallTransfer, easeBeneficiary|RootClaim|BasketTrading|Validate|Weights|Lock|GammaSpend|Trading | RootWeights, ChildKeys, SudoUncheckedSetCode, SwapHotkey, SubnetLeaseBeneficiary, RootClaim, BasketTrading, Validate, Weights, Lock, GammaSpend, Trading. Senate, Triumvirate, Governance, RootWeights, GammaSpend, SubnetLeaseBeneficiary, RootClaim, BasketTrading allow nothing on Silt. Any, NonCritical, Transfer and NonTransfer can move or destroy this account's funds (NonTransfer can burn alpha and spend SILT on registrations); granting one with no delay needs --allow-funds-access. Prefer the narrowest type that covers your use. Trading can also move value: the delegate can sell this account's staked alpha (it is unstaked instantly) and its free alpha at any price it picks, and stake what it buys. A dishonest delegate can trade your free and staked alpha away at a loss, so grant it only to someone you trust. Required. Permanent for a pure proxy: only Any or NonCritical can send SILT out AND close the account. *(required)* |
| `--delay` | int | Announcement delay in blocks: the delegate must announce each call and wait this long before executing it, giving you time to veto. 0 executes immediately. [default: 0] |
| `--index` | int | [default: 0] |
| `--account-mode` | str | Account derivation: legacy or safe; MS defaults to safe. |
| `--name` | str | Save the spawned pure proxy to the local proxy book under this name (records the address plus the creation height/ext-index that `kill` needs). |
| `--confirm-endpoint` | str | A second node, trusted independently of --network, that must confirm the new pure proxy (finalized block, your transaction, its PureCreated event and grant) before siltcli uses or saves it. Required: two dishonest nodes that agree would still pass, so pick a node you trust separately. [env var: SILTCLI_CONFIRM_ENDPOINT] |

### `siltcli proxy add`

Add a proxy delegate.

The review card says what the delegate can do. Any, NonCritical, Transfer and NonTransfer can move or destroy this account's funds and need --allow-funds-access; types that allow nothing on Silt are refused.

| Option | Type | What it does |
| --- | --- | --- |
| `--delegate` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). *(required)* |
| `--proxy-type` | Any|Owner|NonCritical|NonTransfer|Senate|NonFungible|Triumvirate|Governance|Staking|Regis  Scope of calls the delegation covers. One of: Any, Owner, NonCritical, NonTransfer, Senate, tration|Transfer|SmallTransfer|RootWeights|ChildKeys|SudoUncheckedSetCode|SwapHotkey|Subne  NonFungible, Triumvirate, Governance, Staking, Registration, Transfer, SmallTransfer, tLeaseBeneficiary|RootClaim|BasketTrading|Validate|Weights|Lock|GammaSpend|Trading | RootWeights, ChildKeys, SudoUncheckedSetCode, SwapHotkey, SubnetLeaseBeneficiary, RootClaim, BasketTrading, Validate, Weights, Lock, GammaSpend, Trading. Senate, Triumvirate, Governance, RootWeights, GammaSpend, SubnetLeaseBeneficiary, RootClaim, BasketTrading allow nothing on Silt. Any, NonCritical, Transfer and NonTransfer can move or destroy this account's funds (NonTransfer can burn alpha and spend SILT on registrations); granting one with no delay needs --allow-funds-access. Prefer the narrowest type that covers your use. Trading can also move value: the delegate can sell this account's staked alpha (it is unstaked instantly) and its free alpha at any price it picks, and stake what it buys. A dishonest delegate can trade your free and staked alpha away at a loss, so grant it only to someone you trust. [default: Staking] |
| `--delay` | int | Announcement delay in blocks: the delegate must announce each call and wait this long before executing it, giving you time to veto. 0 executes immediately. [default: 0] |
| `--allow-funds-access` | bool | Required to grant Any, NonCritical, Transfer or NonTransfer with no delay: those let the delegate move or destroy this account's funds at once. --yes doesn't skip it. |

### `siltcli proxy remove`

Remove a proxy delegate.

| Option | Type | What it does |
| --- | --- | --- |
| `--delegate` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). |
| `--proxy-type` | Any|Owner|NonCritical|NonTransfer|Senate|NonFungible|Triumvirate|Governance|Staking|Registratio  Scope of calls the delegation covers. One of: Any, Owner, NonCritical, NonTransfer, Senate, n|Transfer|SmallTransfer|RootWeights|ChildKeys|SudoUncheckedSetCode|SwapHotkey|SubnetLeaseBenefi  NonFungible, Triumvirate, Governance, Staking, Registration, Transfer, SmallTransfer, ciary|RootClaim|BasketTrading|Validate|Weights|Lock|GammaSpend|Trading | RootWeights, ChildKeys, SudoUncheckedSetCode, SwapHotkey, SubnetLeaseBeneficiary, RootClaim, BasketTrading, Validate, Weights, Lock, GammaSpend, Trading. Senate, Triumvirate, Governance, RootWeights, GammaSpend, SubnetLeaseBeneficiary, RootClaim, BasketTrading allow nothing on Silt. Any, NonCritical, Transfer and NonTransfer can move or destroy this account's funds (NonTransfer can burn alpha and spend SILT on registrations); granting one with no delay needs --allow-funds-access. Prefer the narrowest type that covers your use. Trading can also move value: the delegate can sell this account's staked alpha (it is unstaked instantly) and its free alpha at any price it picks, and stake what it buys. A dishonest delegate can trade your free and staked alpha away at a loss, so grant it only to someone you trust. [default: Staking] |
| `--delay` | int | Announcement delay in blocks: the delegate must announce each call and wait this long before executing it, giving you time to veto. 0 executes immediately. [default: 0] |
| `--all` | bool | Remove every proxy at once, including the hotkey's Validate/Weights grants. |

### `siltcli proxy kill`

Kill a pure proxy account.

Irreversible: any funds left in the account become permanently inaccessible. siltcli reads its SILT, stake, bond and open offers first and refuses while anything is left, unless you pass --abandon-funds. The chain requires the exact creation parameters (spawner, type, index, block height, extrinsic index) — with a proxy book entry created via `siltcli proxy create --name`, all of them are filled in automatically.

| Argument | Type | What it does |
| --- | --- | --- |
| `name` | str | Proxy book entry to kill (fills the spawner, type, index, height, and ext-index recorded at create time). Flags override individual values. |

| Option | Type | What it does |
| --- | --- | --- |
| `--account-mode` | str | Derivation mode at creation; defaults to the proxy book entry or legacy. |
| `--spawner` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). |
| `--proxy-type` | Any|Owner|NonCritical|NonTransfer|Senate|NonFungible|Triumvirate|Governance|Staking|Registrat  Type the pure proxy was created with (must match exactly). ion|Transfer|SmallTransfer|RootWeights|ChildKeys|SudoUncheckedSetCode|SwapHotkey|SubnetLeaseBe neficiary|RootClaim|BasketTrading|Validate|Weights|Lock|GammaSpend|Trading |  |
| `--index` | int | Index the pure proxy was created with (must match exactly). |
| `--height` | int | Block number of the creating create_pure_proxy call. |
| `--ext-index` | int | Extrinsic index of the creating call within that block. |
| `--abandon-funds` | bool | Kill the pure proxy even though it still holds SILT, stake, a bond or open offers (or they couldn't be read): all of it is lost for good. --yes doesn't skip this. |

### `siltcli proxy list`

Show an account's on-chain proxy delegations.

Lists who may sign on the account's behalf (delegate, proxy type, delay) and the deposit reserved for them, straight from chain state. For a pure proxy, pass the pure account itself — its spawner shows up as a delegate.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli proxy protect`

Notice: moving an account into a protected account uses a coldkey swap, which is temporarily unavailable. An upgrade will fix it. Don't run this command to set up a protected account, or to finish an interrupted setup, until then: its swap announcement would lock the account for about 6 days without completing. Changing the delay or allows on a protected account that is already set up does not announce a swap. If you already announced one, you can clear it once that waiting period has passed (about 6 days after you announced).

Create (or update) a coercion-resistant protected account.

Spawns a keyless pure proxy controlled by this wallet with a mandatory announcement delay, optionally grants zero-delay restricted allows, and announces a coldkey swap that moves stake/subnets/identity onto the protected account. Re-running with new --delay/--allow/--disallow queues the changes as delayed announcements.

Cost: SILT transaction fees; a refundable proxy deposit held per proxy (base plus per-proxy amount, read from the chain); 0.1 SILT for the coldkey swap. The staking bond, nominations and open offers do NOT move with the swap: unbond and cancel them first. Can't undo: the protected account has no key, so it is reachable only through its controller and the delay; the coldkey swap is final once executed. Takes: the swap runs after the chain's announcement delay (5 days on mainnet, read from the chain); each later change waits the --delay you set.

| Option | Type | What it does |
| --- | --- | --- |
| `--bind-network` | bool | Bind an older local protected-account record and queue to the selected network after verifying its pure account and controller. Does not change grants. |
| `--delay` | str | Announcement delay for the controller proxy. Duration (36h, 2d) or blocks (10800). Defaults to 36h for a new account; preserves the active delay when updating an existing account. Must be greater than zero. |
| `--allow` | list[str] | Zero-delay restricted proxy to grant (repeatable). Known items: staking, childkeys, validate, weights, owner, swap-hotkey. Each token grants its complete runtime ProxyType, not only the named command. Use a separate --allow-key and review the warning before accepting. Refuses transfer/proxy/swap-capable types, Trading, Registration, and Lock. No presets — omit for none. |
| `--disallow` | list[str] | On an already-protected wallet: queue removal of a zero-delay allow (same tokens as --allow). |
| `--allow-key` | str | Wallet or Silt address that holds the zero-delay --allow proxies (default: the controller wallet). |
| `--confirm-endpoint` | str | A second node, trusted independently of --network, that must confirm the new pure proxy (finalized block, your transaction, its PureCreated event and grant) before siltcli uses or saves it. Required: two dishonest nodes that agree would still pass, so pick a node you trust separately. [env var: SILTCLI_CONFIRM_ENDPOINT] |

### `siltcli proxy show`

List pending protected-account announcements (or one in detail).

| Option | Type | What it does |
| --- | --- | --- |
| `--index` | int | Show full detail for one local announcement. |

### `siltcli proxy cancel`

Cancel pending protected-account announcement(s).

Without --index, cancels all pending items after a confirm prompt (skipped with --yes / -y).

| Option | Type | What it does |
| --- | --- | --- |
| `--index` | int | Cancel one announcement by local index. |

### `siltcli proxy execute`

Execute announced proxy call(s) after the delay.

Protected-account form (requires -w): `siltcli proxy execute --index N` or `siltcli proxy execute` to run every READY item (not-ready items are listed with a countdown and skipped — not an error). Fee payer can be any single signer; multisig is not required to execute.

Low-level form: pass --delegate, --real, and --inner-op explicitly.

Cost: the SILT transaction fee; the announcement deposit comes back. Can't undo: the announced call runs as announced. Takes: one block, once the announcement delay has passed.

| Option | Type | What it does |
| --- | --- | --- |
| `--index` | int | Execute one local protected-account announcement. |
| `--delegate` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). |
| `--real` | str | Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). |
| `--inner-op` | str | Intent op name for the inner call (low-level form). |
| `--inner-args` | str | JSON object of inner intent args. [default: {}] |
| `--force-proxy-type` | Any|Owner|NonCritical|NonTransfer|Senate|NonFungible|Triumvirate|Governance|Staking|Registr ation|Transfer|SmallTransfer|RootWeights|ChildKeys|SudoUncheckedSetCode|SwapHotkey|SubnetLea seBeneficiary|RootClaim|BasketTrading|Validate|Weights|Lock|GammaSpend|Trading |  |
| `--fee-payer` | str | Local single-key wallet that signs and pays only for permissionless execution of a protected announcement. It receives no authority over the protected account. |

### `siltcli proxy rotate`

Rotate the delayed controller of a protected account.

Announces a batch that adds --to as the delayed Any controller and removes the current wallet. No coldkey swap. After execution, local config is rebound automatically; pass --finalize to rebind manually if needed.

| Option | Type | What it does |
| --- | --- | --- |
| `--to` | str | New controller wallet (or Silt address) to add as the delayed Any proxy. *(required)* |
| `--finalize` | bool | After the rotate announcement has executed: move the local protected-account record to --to. |

### `siltcli proxy book`

Local proxy address book (named pure/delegate proxies).

#### `siltcli proxy book add`

Add an entry to the local proxy address book.

| Option | Type | What it does |
| --- | --- | --- |
| `--name` | str |  *(required)* |
| `--address` | str | Pure or delegate proxy Silt address. *(required)* |
| `--spawner` | str |  |
| `--account-mode` | str | Derivation mode used at creation: legacy or safe. [default: legacy] |
| `--proxy-type` | Any|Owner|NonCritical|NonTransfer|Senate|NonFungible|Triumvirate|Governance|Staking|Registra  Scope of calls the delegation covers. One of: Any, Owner, NonCritical, NonTransfer, Senate, tion|Transfer|SmallTransfer|RootWeights|ChildKeys|SudoUncheckedSetCode|SwapHotkey|SubnetLease  NonFungible, Triumvirate, Governance, Staking, Registration, Transfer, SmallTransfer, Beneficiary|RootClaim|BasketTrading|Validate|Weights|Lock|GammaSpend|Trading | RootWeights, ChildKeys, SudoUncheckedSetCode, SwapHotkey, SubnetLeaseBeneficiary, RootClaim, BasketTrading, Validate, Weights, Lock, GammaSpend, Trading. Senate, Triumvirate, Governance, RootWeights, GammaSpend, SubnetLeaseBeneficiary, RootClaim, BasketTrading allow nothing on Silt. Any, NonCritical, Transfer and NonTransfer can move or destroy this account's funds (NonTransfer can burn alpha and spend SILT on registrations); granting one with no delay needs --allow-funds-access. Prefer the narrowest type that covers your use. Trading can also move value: the delegate can sell this account's staked alpha (it is unstaked instantly) and its free alpha at any price it picks, and stake what it buys. A dishonest delegate can trade your free and staked alpha away at a loss, so grant it only to someone you trust. [default: Staking] |
| `--delay` | int | [default: 0] |
| `--index` | int | [default: 0] |
| `--height` | int | Block number of the creating create_pure_proxy call. |
| `--ext-index` | int | Extrinsic index of the creating call within that block. |
| `--note` | str |  |

#### `siltcli proxy book list`

List entries in the local proxy address book.

| Option | Type | What it does |
| --- | --- | --- |
| `--verify` | bool | Check each entry against on-chain proxy state (needs a connection). |

#### `siltcli proxy book remove`

Remove a proxy book entry.

| Option | Type | What it does |
| --- | --- | --- |

#### `siltcli proxy book update`

Update a proxy book entry.

| Option | Type | What it does |
| --- | --- | --- |
| `--address` | str |  |
| `--note` | str |  |

#### `siltcli proxy book clear`

Clear the local proxy address book.

| Option | Type | What it does |
| --- | --- | --- |

## `siltcli multisig`

Save multisig signer sets and track pending multisig operations.

### `siltcli multisig add`

Save a named multisig signer set for `pending` and `call --multisig`.

The entry is stored in the local multisig book; the on-chain multisig address is derived from the resolved signer set and threshold and shown in the result.

Example: siltcli multisig add silt-sudo --threshold 2 --signatories suro,triumph-a,triumph-b

| Argument | Type | What it does |
| --- | --- | --- |
| `name` | str | Name to save the multisig under (defaults to the -w wallet name). |

| Option | Type | What it does |
| --- | --- | --- |
| `--account-mode` | str | Account derivation: safe for a new group, legacy for an existing standard group. |
| `--threshold` | int range | [x>=1]  Approvals required before a multisig call executes (the M in M-of-N). *(required)* |
| `--signatories` | str | Full signer set: wallet names, address-book names, or Silt addresses (comma-separated, space-separated, or mixed). |
| `--signatory` | list[str] | One signatory ref; repeat for each member (wallet name, address-book name, or Silt address). |
| `--note` | str | Free-form note stored with the entry. |
| `--overwrite` | bool | Replace an existing entry with the same name. |

### `siltcli multisig list`

List saved multisig signer sets.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli multisig show`

Derive the on-chain multisig address for a saved signer set.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli multisig remove`

Remove a saved multisig signer set.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli multisig pending`

List pending multisig operations with approval status and co-signer commands.

Example: siltcli multisig pending --multisig silt-sudo --call-hash 0x1234... --call-data 0xabcd...

| Option | Type | What it does |
| --- | --- | --- |
| `--multisig` | str | Named multisig (same name as -w); defaults to -w when saved. |
| `--multisig-account-mode` | str | Account derivation: legacy or safe; saved groups retain their mode. |
| `--multisig-threshold` | int | Approvals needed before the multisig call executes. |
| `--signatories` | str | Full signer set: wallet names, address-book names, or Silt addresses (comma/space-separated; include yourself). |
| `--other-signatories` | str | Other signers only: wallet names, address-book names, or Silt addresses (comma/space-separated); your -w wallet coldkey is added. |
| `--signer` | str | Which wallet key is in the signer set: 'coldkey' or 'hotkey'. [default: coldkey] |
| `--call-hash` | str | Show one pending operation by call hash. |
| `--call-data` | str | Scale-encoded call hex. Use when call details are not in local cache. |

## `siltcli query`

Query chain state (generated from reads).

### `siltcli query balance`

Free SILT balance of a coldkey address.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose free balance to read. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli query balances`

Free SILT balance for several coldkey addresses in one batched request.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkeys` | str | Coldkeys whose free balances to read. Comma-separated list. (required) |

### `siltcli query coldkey-swap-announcement`

A coldkey's swap state (execute block, new-key hash, dispute, recovery lock), or None.

This is the `swap-check` status: `ColdkeySwapAnnouncements` stores the block at which the swap becomes executable and the BlakeTwo256 hash committed to. `import_source_policies` is the V2 policy snapshot committed with the destination: True or False for V2, None for a legacy announcement. The hash, snapshot and dispute state are read at the same block. `recovery_locked` is true after root `reset_coldkey_swap_keep_locked` (stored dispute block 0): the coldkey can only make swap calls until a successful swap or a full reset, even when no announcement is pending.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose pending swap announcement to check. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli query existential-deposit`

Minimum balance an account must keep to stay alive.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query held-balances`

Held (reserved) SILT per address: staking bonds, order-book offer escrow and deposits.

Held SILT belongs to the account but cannot be spent until the hold is released.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkeys` | str | Coldkeys whose held SILT to read. Comma-separated list. (required) |

### `siltcli query multisig`

A pending multisig operation (opening timepoint, approvals, depositor), or None.

| Option | Type | What it does |
| --- | --- | --- |
| `--account` | str | Multisig account the pending operation belongs to. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |
| `--call-hash` | str | Hash of the multisig call, as 0x-prefixed or bare hex. (required) |

### `siltcli query proxies`

Proxy delegations of an account: who may sign on its behalf, and the reserved deposit.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Account whose proxy delegations to list. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli query proxy-announcements`

Pending delayed-proxy announcements made by a delegate, plus reserved deposit.

| Option | Type | What it does |
| --- | --- | --- |
| `--delegate` | str | Delegate whose pending Proxy.announce entries to list (announcements are keyed by the announcing delegate). Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |

### `siltcli query block-info`

A block's hash, timestamp, and extrinsics (as module.function summaries).

Programmatic callers wanting the fully decoded extrinsics and raw header should use `client.block_info()` instead.

| Option | Type | What it does |
| --- | --- | --- |
| `--block` | int | Block number to describe. (required) |

### `siltcli query block-time`

Seconds per block, detected from the chain (12.0 mainnet, 0.25 fast-blocks).

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query is-fast-blocks`

Whether the chain runs fast blocks (0.25s slots, local/e2e testing mode).

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query mev-shield-next-key`

The MEV Shield ML-KEM-768 public key (0x-hex) used to encrypt shielded txs, or None.

Shielded transactions are removed in runtime 513, so this query stops working (returns an error) from that upgrade. Don't use it there.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query timestamp`

Current chain time (from the Timestamp pallet) and the block it was read at.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query tx-rate-limit`

Global transaction rate limit in blocks.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query childkey-threshold-suspended`

Whether a parent hotkey's child relations are currently inert.

The chain re-checks a parent's total stake against the childkey stake threshold (`StakeThreshold`) whenever that stake changes. A parent that has dropped below it is flagged here: its `children` and `parents` rows stay stored, but stake inheritance and dividend routing ignore them on every subnet the parent does not own. The flag clears on its own once the parent's stake meets the threshold again.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Parent hotkey to check. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli query children`

Child hotkeys of a parent on a subnet, as (proportion, child_ss58) pairs.

Proportions are u64-normalized fractions of the parent's stake, where u64::MAX means 100%. This is the stored relation set; while the parent is below the childkey stake threshold (see `childkey_threshold_suspended`) the chain treats these edges as inert on every subnet the parent does not own.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Parent hotkey whose children to list. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query delegate`

Delegate info for one hotkey, or None if it is not a delegate.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Delegate hotkey to look up. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli query delegate-take`

A hotkey's delegate take (emission fraction it keeps) with the allowed min/max.

`take`, `min`, and `max` are fractions in 0..1; `take_u16` is the raw on-chain u16 value.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Delegate hotkey whose take to read. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli query delegated`

Every nomination a coldkey holds: (delegate, netuid, stake) per position.

Each `stake` is denominated in the subnet's own currency: subnet alpha, or SILT when netuid is 0.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose nominations to list. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli query delegates`

Every delegate hotkey on the network, with take and registrations.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query is-delegate`

Whether a hotkey is a delegate.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Hotkey to check for delegate status. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli query parents`

Parent hotkeys of a child on a subnet, as (proportion, parent_ss58) pairs.

Proportions are u64-normalized fractions of the parent's stake, where u64::MAX means 100%. This is the stored relation set; a parent that is below the childkey stake threshold (see `childkey_threshold_suspended`) contributes nothing to the child until it qualifies again, unless it owns the subnet.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Child hotkey whose parents to list. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query pending-children`

Proposed child hotkeys of a parent still in cooldown, and when they apply.

`set_children` normally does not take effect immediately: the proposal is parked here until `cooldown_block`, then promoted to the finalized set that the `children` read returns. On subnets whose subtoken is not yet enabled the cooldown is skipped and children apply immediately, so nothing lingers here. `children` is (proportion, child_ss58) pairs with u64-normalized proportions, matching the `children` read.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Parent hotkey whose pending children to list. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query blocks-since-last-step`

Blocks since the subnet's last epoch step ran.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query blocks-since-last-update`

Blocks since a neuron last set or committed weights on a subnet (mechanism 0), or None.

On commit-reveal subnets LastUpdate is bumped at commit time, not when the weights are revealed and applied. None means the subnet has no LastUpdate vector or the uid does not exist. The standard "is this validator still setting weights" health check.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |
| `--uid` | int | UID of the neuron on that subnet. (required) |

### `siltcli query blocks-until-next-epoch`

Blocks until the subnet's next epoch fires, or None if tempo is 0.

Derived from the chain's own `next_epoch_start_block` at one pinned block. The actual fire can shift by a few blocks (per-block epoch cap defers, owner triggers pull earlier) — to act on the epoch itself, use `client.wait_for_epoch()`.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query epoch-status`

Where a subnet is in its epoch cycle, in one block-pinned read.

Bundles tempo, the last epoch run, the chain-computed next start block, and the remaining blocks/seconds (seconds use the chain's detected block time, so they are correct on fast-blocks chains too). `pending_epoch_at` is the block of an owner-triggered epoch, or None when none is pending.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query next-epoch-start-block`

Block at which the subnet's next epoch is expected to fire, or None if tempo is 0.

Chain-computed: `LastEpochBlock + tempo`, pulled earlier by any pending owner-triggered epoch. This is the source of truth — the epoch schedule is stateful, so the legacy client-side modular formula is wrong on subnets whose tempo changed or whose owner triggered an epoch.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query difficulty`

Upstream proof-of-work difficulty for a subnet; unused on Silt.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query immunity-period`

Blocks a newly registered neuron is immune from deregistration.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query max-weight-limit`

Normalized-fraction cap on any single weight: after the chain normalizes the submitted vector, no weight may exceed max_weight_limit/65535 of the total. Not a raw u16 ceiling per weight.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query min-allowed-weights`

Minimum number of weights a validator must set on a subnet. A pure self-weight (a single entry pointing at the caller's own uid) bypasses the minimum, and the subnet owner bypasses validator-permit rules.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query reveal-period`

Commit-reveal reveal window, in epochs, for a subnet.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query subnet-emission-enabled`

A flag left from the upstream chain (1 = set). New registrations set it; only the chain's sudo origin can change it. Silt has no pools and nothing in the runtime reads it, so it has no effect.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query weights-rate-limit`

Blocks a hotkey must wait between weight sets on a subnet.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query channel-commitment`

One hotkey's independent channel commitment, or None when absent.

Reads the runtime API and decodes the returned SCALE registration. The `revealed` list reports plaintext and reveal blocks even after the active record is removed.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet containing the mechanism and hotkey. (required) |
| `--mechid` | int | Mechanism whose independent channel to read. [default: 0] |
| `--channel` | int | Independent channel index (0..255). [default: 0] |
| `--hotkey` | str | Hotkey whose channel commitment to read. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). |

### `siltcli query commit-burn`

Live decayed channel burn price and its stored configuration.

`burn` is the price a commitment would pay now, or None when the burn is disabled/unconfigured. The runtime API returns no record when disabled, so this read also inspects `CommitBurnConfig` to show `enabled` and the other parameters. Direct storage readers should not treat stored `burn` as live: decay is lazy; this read's `price_is_decayed` marks the runtime quote.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose commitment channel to inspect. (required) |
| `--mechid` | int | Mechanism whose channel to inspect. [default: 0] |
| `--channel` | int | Independent commitment channel index (0..255). [default: 0] |

### `siltcli query commitment`

The commitment a hotkey has published on a subnet, or None.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet the commitment was published on. (required) |
| `--hotkey` | str | Hotkey that published the commitment. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli query commitments`

Every commitment on a subnet, newest first: hotkey, uid, content, block, age, reveal state.

One row per hotkey that has (or had) a commitment — including sealed timelocked payloads waiting on drand (`status` `sealed`), terminal on-chain reveal failures retained for audit (`status` `failed`), and fully-revealed ones whose live storage entry the chain already dropped. `commitment` is the currently visible content: the plaintext, or the latest chain-decrypted payload; null while sealed or failed.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose commitments to list. (required) |

### `siltcli query hotkey-identities`

On-chain identities for hotkeys (via each hotkey's owner coldkey), keyed by hotkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkeys` | str | Hotkeys to resolve identities for. Comma-separated list. (required) |

### `siltcli query identity`

The on-chain identity of a coldkey (name, links, description), or None.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose identity to read. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli query revealed-commitment`

The revealed (timelock-decrypted) commitment for a hotkey on a subnet, or None.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet the commitment was published on. (required) |
| `--hotkey` | str | Hotkey that published the commitment. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli query accepts-locked-alpha`

Whether a coldkey accepts incoming locked alpha transfers.

Coldkeys reject locked alpha by default; the pallet's `set_reject_locked_alpha(false)` sets bit 0 of the coldkey's `AccountFlags` to opt in.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose locked-alpha acceptance flag to read. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli query coldkey-lock`

Lock state for a coldkey on a subnet, or None if no lock exists.

`locked_alpha` is denominated in the subnet's alpha and rolled forward (decayed) to the current block; `is_perpetual` locks do not decay.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose lock to read. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query hotkey-conviction`

Conviction metrics for a hotkey on a subnet.

Returns `conviction_alpha` denominated in the subnet's alpha, rolled forward to the current block.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Hotkey whose conviction to read. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query locks-for-coldkey`

Every lock a coldkey holds (one per subnet), rolled forward to now.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose locks to list. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli query locks-for-hotkey`

Every coldkey's lock targeting a hotkey on a subnet, rolled forward to now.

The reverse of `locks_for_coldkey`: scans the `LockingColdkeys` reverse index for the coldkeys with a non-zero lock pointed at the hotkey, then loads each lock record. This is the target-side view — a subnet owner can see which coldkeys are building conviction toward a hotkey, not just the locks their own coldkey created.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Hotkey the locks target. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query most-convicted-hotkey`

Hotkey with the highest conviction on a subnet, if any.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query subnet-convictions`

Every hotkey with locked stake on a subnet, rolled forward to now.

Per hotkey: locked mass, conviction, and the estimated blocks until its own conviction strictly exceeds 18% of the subnet's eligible alpha. Eligible alpha is `SubnetAlphaOut - SubnetProtocolAlpha - AlphaBurned` (saturating at zero). Ownership change by conviction is not part of Silt. The gate it would use: `change_subnet_owner_if_needed` reassigns ownership when the subnet is at least ~1 year old (10,519,200 blocks) and the highest-conviction hotkey holds more than 18% of eligible alpha on its own, at which point that hotkey's coldkey becomes the subnet owner. The gate measures a single hotkey — exactly 18% is not enough — so `leader_hotkey` and `leader_blocks_to_threshold` describe the current conviction leader's standing against the gate, while the subnet-wide `total_conviction_alpha` is reported for context only and never gates the takeover. Projections assume the lock rates and alpha accounting stay constant.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query genesis-hash`

The chain's genesis hash (what a validator key's proof of possession signs over).

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query staking-account`

An account's staking: bond, unbonding SILT, payee, role, nominations.

`role` is `validator`, `nominator`, `bonded` (bonded but idle) or `none`. `unstake` says whether an unbond is instant (nominators) or takes the chain's BondingDuration (28 eras on mainnet; validators, and stashes that validated within that window). `bonding_duration_eras` is read from the chain (None when it can't be). Each unbonding chunk carries `eras_left` and an approximate `unlocks_at` (UTC) from the active era. A stash whose ledger can't be read says so (`ledger_readable` false): its bond is never reported as 0.

| Option | Type | What it does |
| --- | --- | --- |
| `--account` | str | Stash account (the wallet's coldkey by default). Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |

### `siltcli query staking-era`

The active era, the era being planned, and how many validators are elected.

Eras last 24 hours; rewards are per era, and the chain keeps 84 eras of history.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query staking-reward-history`

Reward history for a stash: per-era estimates, and actual payouts in a block range.

`estimates` covers eras `era_from`..`era_to` (every validator the stash backed in each era, past nominations included), each `paid` or not, with totals. These are estimates: unstaking during an era forfeits part. `payouts` (exact amounts from `Staking.Rewarded` events) covers only blocks `blocks_from`..`blocks_to`, and is None when no blocks were scanned. Neither is a lifetime total.

| Option | Type | What it does |
| --- | --- | --- |
| `--account` | str | Stash account (the wallet's coldkey by default). Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |
| `--eras` | int | How many past eras to estimate (1 to 84). [default: 84] |
| `--blocks` | int | Recent blocks to scan for actual payouts (0 to 201600). [default: 0] |

### `siltcli query staking-rewards`

Era rewards for an account over the last 84 eras: paid or waiting, with estimates.

Covers the account's own validator and the validators it nominates now. `estimate` is the account's share by the era's points, commission and exposure; a mid-era unstake forfeits part of it. An unpaid era is paid by anyone calling `payout_stakers` (`siltcli stake payout`).

| Option | Type | What it does |
| --- | --- | --- |
| `--account` | str | Stash account (the wallet's coldkey by default). Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |

### `siltcli query validators`

Every validator candidate: commission, self-bond, elected or not, backing.

`elected` and `total_backing` are for the active era (own bond plus nominators' bonds, from the era's snapshot).

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query hotkey-owner`

The coldkey that owns a hotkey, or None if unowned.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Hotkey whose owning coldkey to look up. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli query netuids-for-hotkey`

Every subnet a hotkey is registered on, as a sorted list of netuids.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Hotkey whose subnet registrations to list. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli query neurons`

Every neuron on a subnet in ONE runtime-API call (the metagraph fast path).

`lite=true` (the default) omits per-neuron weights/bonds, which is far smaller and what almost every caller wants.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose neurons to list. (required) |
| `--lite` `--no-lite` | bool | Omit per-neuron weights/bonds (much smaller; what most callers want). [default: lite] |

### `siltcli query owned-hotkeys`

Every hotkey owned by a coldkey (the reverse of `hotkey_owner`).

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose hotkeys to list. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli query uid`

UID of a hotkey on a subnet, or None if not registered there.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Hotkey whose UID to look up. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query alpha-price`

A subnet's last trade price in SILT per alpha, and the best bid/ask.

`last` is the last trade price, or None (`priced` false) when the subnet has never traded: "no price yet", never 0. One trade of any size sets it, so it is a display estimate, not a value you can sell at. Book quotes are shown but never used as a price: they cost nothing to place. Nothing in the protocol reads the alpha price.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha price to read. (required) |

### `siltcli query alpha-prices`

Last trade price of every subnet, SILT per alpha keyed by netuid.

None means the subnet has never traded ("no price yet"): never treat it as 0. For display estimates only; nothing in the protocol reads it.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query offer`

One open offer by id, or None when it has filled or been cancelled.

| Option | Type | What it does |
| --- | --- | --- |
| `--offer-id` | int | Id of the offer (from `offers` or the OfferPlaced event). (required) |

### `siltcli query offers`

Every open offer of an account, with its remaining escrow and deposit.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Account whose open offers to list. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli query order-book`

Both sides of a subnet's order book, aggregated by price, best level first.

Bids are buy offers (amounts in SILT, highest price first); asks are sell offers (amounts in alpha, lowest price first). Prices are SILT per alpha.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha/SILT book to read. (required) |
| `--depth` | int | Price levels per side (best first). [default: 20] |

### `siltcli query quote-buy`

Estimate buying alpha with `amount_silt` SILT against the current asks.

Walks the resting sell offers best first at each maker's price, as the chain does. An estimate: other trades can land first, and one call crosses at most `MaxCrossingsPerCall` offers.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha to buy. (required) |
| `--amount-silt` | float | SILT to spend. (required) |

### `siltcli query quote-sell`

Estimate selling `amount_alpha` alpha into the current bids.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha to sell. (required) |
| `--amount-alpha` | float | Alpha to sell. (required) |

### `siltcli query trades`

Recent trades from the order book's `Trade` events, newest first.

The chain keeps no trade history in storage; this scans the events of the last `blocks` blocks (3 seconds each; 28,800 is about a day), so it shows only fills in that range. `account_ss58` keeps only that account's fills (as maker or taker). An indexer (siltapp's history service) keeps the full record.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to show (0 = every subnet). [default: 0] |
| `--blocks` | int | How many recent blocks to scan (1 to 28800). [default: 100] |
| `--account` | str | Only trades where this account is the maker or the taker. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |

### `siltcli query auto-stake`

The hotkey a coldkey auto-stakes its rewards to on a subnet, or None if unset.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose auto-stake destination to read. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query auto-stake-all`

Every auto-stake destination configured for a coldkey.

One entry per subnet where a destination hotkey is set; subnets with no entry have auto-stake unset.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose auto-stake destinations to list. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli query free-alpha`

Free (unstaked) alpha a coldkey holds, by netuid.

Free alpha earns nothing; stake it (`alpha stake`) to earn dividends, send it (`alpha transfer`) or sell it (`market sell`). Staked alpha is listed by `stake_for_coldkey`.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose free (unstaked) alpha to list. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli query stake`

Alpha staked by a coldkey to a hotkey on a subnet (SILT when netuid is 0).

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey that owns the stake. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |
| `--hotkey` | str | Hotkey the stake is held on. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query stake-availability`

Free vs locked stake for a coldkey on one subnet.

`locked` is conviction-locked mass (Silt has no miner collateral). `available` is what can still be unstaked or transferred without moving lock mass. Both are denominated in the subnet's own currency (SILT on netuid 0).

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose free/locked stake to read. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query stake-availability-for-coldkey`

Free vs locked stake for a coldkey across many subnets (one runtime call).

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose free/locked stake to read. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |
| `--netuids` | str | Subnets to query (empty list returns no rows). Comma-separated list. (required) |

### `siltcli query stake-for-coldkey`

Every stake position held by a coldkey, across all hotkeys and subnets.

Each position's `stake` is denominated in the subnet's own currency: subnet alpha, or SILT when netuid is 0. Use `stake_value_for_coldkey` to mark alpha positions to SILT.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose stake positions to list. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli query stake-for-coldkeys`

Every stake position for several coldkeys at once, in one runtime call.

Each position's `stake` is denominated in the subnet's own currency: subnet alpha, or SILT when netuid is 0.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkeys` | str | Coldkeys whose stake positions to list. Comma-separated list. (required) |

### `siltcli query stake-value-for-coldkey`

A coldkey's stake with a SILT estimate at each subnet's last trade, block-pinned.

Subnets with no trade yet carry no estimate: see `StakeValuation.unpriced_alpha`.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose stake to value. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli query stake-value-for-coldkeys`

Last-trade stake estimates for several coldkeys at once, at one block.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkeys` | str | Coldkeys whose stake to value. Comma-separated list. (required) |

### `siltcli query staking-hotkeys`

Every hotkey a coldkey has staked alpha to.

Unlike `owned_hotkeys` this includes validator hotkeys the coldkey stakes to. A hotkey may stay listed with no current stake. Use `stake_for_coldkey` for the per-subnet amounts behind each entry.

| Option | Type | What it does |
| --- | --- | --- |
| `--coldkey` | str | Coldkey whose staking hotkeys to list. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). Defaults to your wallet's coldkey. |

### `siltcli query total-alpha-staked`

Total alpha currently staked on a subnet, across all hotkeys (SILT when netuid is 0).

This is the chain-maintained O(1) aggregate: it equals the sum of `TotalHotkeyAlpha` for the subnet. Use this instead of walking every position. After the v448 upgrade, the historical total is backfilled over otherwise-idle blocks. Until the bounded migration finishes, keys ahead of its cursor are omitted; concurrent stake changes are reconciled by completion but are not necessarily visible in this aggregate immediately.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query burn`

Current burn (recycle) cost to register on a subnet.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query commit-reveal-enabled`

Whether commit-reveal weights are enabled on a subnet.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query mechanism-count`

Current mechanism count configured for a subnet.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query mechanism-emission-split`

Emission split between mechanisms on a subnet.

Returns the raw on-chain per-mechanism share values, in mechanism order; an empty list means no explicit split is set.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query metagraph`

The full metagraph for a subnet in one call (stakes, ranks, emissions, axons, ...).

`name` and `symbol` are decoded to text (the wire carries them as compact-u16 vectors of utf-8 bytes, unlike every other text field). Silt has no miner collateral: any `collateral_*` fields the node returns are upstream leftovers and mean nothing here.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose metagraph to fetch. (required) |

### `siltcli query neuron-registration-timing`

Whether a neuron can register on a subnet now, and at what price.

Burn registration has no per-interval limit on Silt; the price rises after each registration and halves every `burn_half_life` blocks. Returns `block`, `exists`, `burn` (current price), `burn_half_life`, `registration_allowed`, `neurons`, `max_neurons`, `full` (a new UID replaces the lowest-emission non-immune neuron) and `already_registered` (the hotkey has a UID here).

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to register on. (required) |
| `--hotkey` | str | Hotkey to register (checked for an existing UID); may be empty. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). |

### `siltcli query services`

Every service published on a subnet, by hotkey.

Each `url` points to its hotkey's own document of its services and the payments they accept; the chain does not check what it says. `owner` marks the subnet owner's hotkey while the owner owns it. A url that is not printable text is returned as 0x-hex.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose services to list. (required) |

### `siltcli query subnet`

Tempo, burn, and neuron count for one subnet (the three reads run concurrently).

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query subnet-emission-weights`

The subnet's emission weight vector ` and when its owner may change it next, or None if the subnet does not exist (the root subnet has no vector).

Pair with the `set_subnet_emission_weights` intent. The chain's rules are the same for every subnet: burn + recycle <= 33%, owner <= 33%, validator <= 50%, miner >= 33%, and the slots sum to exactly 100%.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose emission weight vector to read. (required) |

### `siltcli query subnet-hyperparameters`

All hyperparameters for a subnet, as a flat name -> raw value mapping.

The set of names is version-dependent; None if the subnet does not exist. Uses the forward-compatible `get_subnet_hyperparams_v3` runtime API, so newly added chain hyperparameters (e.g. `burn_half_life`) show up without a client update.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query subnet-identity`

The identity metadata of a subnet, or None.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose identity to read. (required) |

### `siltcli query subnet-names`

Registered name of every subnet that published an identity, keyed by netuid.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query subnet-registration-cost`

Current cost to register a new subnet.

Denominated in SILT. The cost is dynamic: it rises when subnets register and decays back down over time.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query subnet-registration-timing`

When the next subnet can be registered.

Returns `block` (now), `start_block` (registration opens), `cooldown_blocks` (one new subnet per this many blocks, network-wide), `last_registered` (the last subnet registration's block, None if none or unread), `next_block` (first block a registration can succeed), `blocks_left` (0 when open) and `open`. `source` says whether `next_block` came from the chain's runtime API or from storage.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query subnet-start-schedule`

When a registered subnet can call `start_call`.

All values are block numbers: the subnet can start once the current block reaches `earliest_start_block` (registration block plus the chain's delay).

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to query. (required) |

### `siltcli query subnet-state`

Reporting lifecycle for one subnet, or None after cleanup/nonexistence.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose reporting lifecycle to query. (required) |

### `siltcli query subnet-states`

Reporting lifecycle for every subnet (Silt subnets are permanent: never dissolved).

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query subnets`

Info for every subnet, fetched in four batched map queries rather than one-query-per-subnet. This is what listing should use.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query token-symbols`

Chain-registered token symbol of every subnet, keyed by netuid.

Connecting runs this automatically (through a disk cache) and installs the result as the connection's display symbols, so balances decoded by that client render with each subnet's real symbol.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli query bonds`

Validator bond rows as `{validator_uid: {miner_uid: bond}}`, scaled to 0..1.

Bonds are the slow EMA of a validator's stake-weighted weights that pays its dividends; unlike weights their magnitude is meaningful, so values are scaled by the u16 maximum (1.0 = the largest bond the chain can store) rather than row-normalized.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose bond matrix to fetch. (required) |
| `--mechid` | int | Mechanism index within the subnet; 0 (the default) on ordinary subnets. [default: 0] |

### `siltcli query mech-weight-delegate`

The account authorized to set weights for this hotkey/mechanism, or None.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet containing the validator hotkey. (required) |
| `--mechid` | int | Mechanism whose delegate to inspect. [default: 0] |
| `--hotkey` | str | Validator hotkey whose delegate to inspect. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). |

### `siltcli query timelocked-weight-commits`

Pending (still-encrypted) commit-reveal weight commits, grouped by epoch.

Each entry carries the committing `hotkey`, the `commit_block`, the drand `reveal_round` at which the chain auto-decrypts and applies it, `reveals_at` (that round's UTC time, computed locally), and the `ciphertext`. Entries disappear from this map once revealed — revealed weights show up in the `weights` read.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose pending weight commits to list. (required) |
| `--mechid` | int | Mechanism index within the subnet; 0 (the default) on ordinary subnets. [default: 0] |

### `siltcli query weights`

Validator weight rows as `{validator_uid: {miner_uid: fraction}}`, each row summing to 1.

The chain stores max-upscaled u16 values whose absolute scale carries no meaning — consensus only uses within-row proportions — so rows are normalized to fractions here. On commit-reveal subnets a validator's row updates only when its timelocked commit reveals (see `timelocked_weight_commits` for what is pending).

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose weight matrix to fetch. (required) |
| `--mechid` | int | Mechanism index within the subnet; 0 (the default) on ordinary subnets. [default: 0] |

## `siltcli tx`

Submit transactions (generated from intents).

### `siltcli tx set-commit-burn`

Set one subnet owner's commitment-channel burn parameter.

`name` is one of `enabled`, `min_burn`, `max_burn`, `half_life`, or `increase_mult`. Min/max values are SILT amounts, half-life is blocks, and increase multiplier is a decimal in 1..3 (or its raw U64F64 bits). Changes require the subnet-owner coldkey or the stewards (sudo), respect the owner's rate-limit window, and are independent for each mechanism and channel. Disabling burn makes subsequent channel commitments free apart from fees; it does not refund earlier burns. Read the live decayed price and stored settings with the `commit_burn` read.

Requires: the subnet's owner coldkey.

Verify afterwards: siltcli query commit-burn

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to configure; the signer must be its owner. (required) |
| `--name` | str | Burn parameter: enabled, min_burn, max_burn, half_life, or increase_mult. (required) |
| `--value` | str | Enabled flag, min/max as a SILT amount WITH its unit ('2 SILT' or '2000000000 rao'; a bare number is refused), block half-life, or 1..3 multiplier / raw U64F64 integer. (required) |
| `--mechid` | int | Mechanism whose commitment channel to use. [default: 0] |
| `--channel` | int | Independent commitment channel; separate from the legacy commitment. [default: 0] |

### `siltcli tx set-hyperparameter`

Set an owner-settable subnet hyperparameter (siltcli `sudo set`).

Dispatches the matching AdminUtils `sudo_set_*` call for the named parameter (`alpha_low`/`alpha_high` read the current pair from chain and set both via `sudo_set_alpha_values`). The signer must be the subnet's owner coldkey; root-only parameters are not available here and must go through the raw-call escape hatch. Changes take effect on chain immediately and shape subnet economics and consensus (registration costs, weight rules, immunity, transfers), so verify the raw value before sending — `value` accepts either the raw on-chain integer or a human form that is converted for you. Some parameters are rate-limited by the chain, so a quick follow-up change can fail. Read current values back with the `subnet_hyperparameters` read.

Requires: the subnet's owner coldkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to configure; the signer must be its owner. (required) |
| `--name` | str | Hyperparameter to set. One of: activity_cutoff_factor, adjustment_alpha, alpha_high, alpha_low, alpha_sigmoid_steepness, bonds_moving_avg, bonds_penalty, bonds_reset_enabled, burn_half_life, burn_increase_mult, commit_reveal_period, commit_reveal_weights_enabled, epoch_consensus, immunity_period, liquid_alpha_enabled, max_allowed_uids, max_burn, min_allowed_weights, min_burn, min_childkey_take, owner_cut_auto_lock_enabled, owner_immune_neuron_limit, registration_allowed, rho, serving_rate_limit, tempo, transfers_enabled, weights_version, yuma3_enabled. (required) |
| `--value` | str | New value. Give the raw on-chain integer (within the parameter's codec bounds), or the human form as a float or a string with a decimal point (a 0..1 fraction for normalized parameters). SILT-valued parameters (min_burn, max_burn) need the unit: '100 SILT' or '100000000000 rao'; a bare number is refused. Boolean parameters take true/false or 0/1 only. (required) |

### `siltcli tx set-mechanism-count`

Set the number of mechanisms on a subnet.

Mechanisms are independent incentive sub-markets within one subnet, each running its own weights and consensus; this owner-only call sets how many the subnet runs. The count must be greater than zero and at most the chain's `MaxMechanismCount`, which defaults to 2; root can raise it to the hard maximum of 16. On a Yuma subnet, `max_allowed_uids` times the count must stay at most 256. On a Null subnet the UID capacity (up to 2500) does not depend on the count, but each weight row is then capped at `max(1, 2500 // count)` entries, and the count cannot change while weight commits are pending. Increasing the count opens new mechanisms; decreasing it removes the highest-numbered ones and the miner state in them. Any change to the count clears the emission split back to an even division. Rate-limited to one owner change per 28,800 blocks (one day) and blocked during the end-of-epoch admin freeze window.

Requires: the subnet's owner coldkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to configure; the signer must be its owner. (required) |
| `--mechanism-count` | int | Number of mechanisms the subnet should run. (required) |

### `siltcli tx set-subnet-emission-weights`

Set a subnet's emission split: its five slots.

The CLI command is `siltcli subnets emission`.

Dispatches `AdminUtils.sudo_set_subnet_emission_weights_v2` with the whole split. The signer must be the subnet's owner coldkey (the stewards may also call it through sudo). With `renormalize` the untouched slots are rescaled so the split still sums to one; without it the merged vector is submitted as given. Either way every slot is signed, so the pre-sign plan shows every slot now and after. Gamma shares a subnet still carries are kept unchanged, or removed with `clear_gamma`. The plan lists every rule the chain would reject (burn + recycle <= 33%, owner <= 33%, validator <= 50%, miner >= 33%, sum exactly 100%), so a bad vector is caught before signing. Owners may change the vector once per `SubnetEmissionWeightsRateLimit` blocks per subnet.

Requires: the subnet's owner coldkey.

Verify afterwards: siltcli query subnet-emission-weights

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to configure; the signer must be its owner. (required) |
| `--slots` | str | Slots to set, by name or uid: 0 burn, 1 recycle, 2 owner, 3 validator, 4 miner. Omitted slots keep their current share. Empty, with empty `values`, only with `clear_gamma`. Comma-separated values (e.g. 1,2) or a JSON list. (required) |
| `--values` | str | New share for each slot, pairwise with `slots`: a 0..1 fraction (0.41), a percentage ("41%"), or raw u64 parts of 2^64-1. The chain's rules: burn + recycle <= 33%; owner <= 33%; validator <= 50%; miner >= 33%; all five add up to exactly 100%. Comma-separated values (e.g. 1,2) or a JSON list. (required) |
| `--renormalize` `--no-renormalize` | bool | Keep the named slots as given and rescale the other slots proportionally so the split sums to 1 (the last free slot absorbs rounding). Without it, the update is applied verbatim and must already sum to 1 (the miner slot absorbs up to 1,000 parts of rounding). [default: no-renormalize] |
| `--clear-gamma` `--no-clear-gamma` | bool | Remove every gamma share the subnet still carries (Silt removed gamma, so normally there are none). Without it, leftover shares are kept unchanged. |

### `siltcli tx trim-null-subnet-batch`

Execute one bounded Null subnet pruning batch toward `target`.

Cancels pending weight commits before moving UIDs, then removes at most the runtime's batch size (currently 64). A large legacy commit backlog can produce a cleanup-only batch. Read `NullPruningTarget` and `SubnetworkN` after inclusion: a successful transaction does not imply the final target has been reached. Continue with the same target until the pending target is absent. Each batch is owner-authorized and respects the admin freeze window. Only the first batch starts the trimming cooldown; changing the target is a new operation. Survivor UID values can change.

Requires: the subnet's owner coldkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Null subnet owned by the signer. (required) |
| `--target` | int | Final UID count, shared by every continuation. (required) |

### `siltcli tx trim-subnet`

Trim a subnet to at most `max_n` UIDs (subnet owner).

Lowers the subnet's UID capacity and immediately deregisters the lowest-emission neurons above the new limit — those miners lose their slots and would have to re-register (paying the burn cost) to return. `max_n` must be between the chain's minimum allowed UIDs (64) and the subnet's current `max_allowed_uids`. Owner-immune and temporally immune UIDs are skipped, and the call fails if immune UIDs would exceed 80% of `max_n`. Surviving UIDs are renumbered consecutively from zero, so UID values change. Rate-limited to once per 216,000 blocks (30 days) and blocked during the end-of-epoch admin freeze window. Owner-only and disruptive to affected participants, so announce it before shrinking a live subnet. To simply cap future growth without evicting anyone, set the `max_allowed_uids` hyperparameter to a value at or above the current UID count instead.

For Null consensus, this legacy atomic operation can remove at most one pruning batch. Use `TrimNullSubnetBatch` repeatedly for a larger shrink.

Requires: the subnet's owner coldkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to trim; the signer must be its owner. (required) |
| `--max-n` | int | New maximum number of UIDs; lowest-emission neurons above this are removed. (required) |

### `siltcli tx transfer`

Transfer SILT from the coldkey to a destination address.

Sends free balance from the signing coldkey to the destination. On-chain transfers are irreversible — funds sent to a wrong address cannot be recovered, so double-check the destination. A transaction fee is deducted from the sender on top of the amount, and the call fails if the free balance cannot cover both. Pass `all` to sweep the entire transferable balance. With `keep_alive` (the default) the transfer refuses to drop the sender below the existential deposit; disable it only when intentionally emptying the account.

| Option | Type | What it does |
| --- | --- | --- |
| `--dest` | str | Destination account that receives the SILT (a coldkey, not a hotkey). Destination account (a coldkey, not a hotkey): Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name. Omit this flag on a terminal to pick from the address book. (required) |
| `--amount-tao,--amount` | str | How much to send. Amount in SILT. Pass `all` for the entire available amount. (required) |
| `--keep-alive` `--no-keep-alive` | bool | Refuse to drop the sender below the existential deposit. Disable it only when you intend to empty the account, which lets the chain reap it. [default: keep-alive] |
| `--hashed-descriptor` | str | Public descriptor hex for initial registration of a remote hashed wallet. |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli tx transfer-all`

Transfer the entire transferable balance to a destination address.

Drains the signing coldkey's transferable balance to the destination in one irreversible call — equivalent to `transfer` with `all` as the amount. Staked or otherwise reserved funds are not included; unstake first to move those. A spend-cap policy treats this as an unbounded spend and blocks it until the cap is raised. With `keep_alive` (the default) the existential deposit stays behind; disable it to empty and reap the account.

| Option | Type | What it does |
| --- | --- | --- |
| `--dest` | str | Destination account that receives the SILT (a coldkey, not a hotkey). Destination account (a coldkey, not a hotkey): Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name. Omit this flag on a terminal to pick from the address book. (required) |
| `--keep-alive` `--no-keep-alive` | bool | Refuse to drop the sender below the existential deposit. Disable it only when you intend to empty the account, which lets the chain reap it. [default: keep-alive] |
| `--hashed-descriptor` | str | Public descriptor hex for initial registration of a remote hashed wallet. |

### `siltcli tx set-channel-commitment`

Publish a hotkey's independent channel commitment, paid by its coldkey.

`data` is UTF-8 by default or hexadecimal with `encoding='hex'`. An empty plaintext clears this channel's commitment. With `reveal_round`, the payload is drand-timelock-encrypted and the chain reveals it at that round. The target is independent of the legacy commitment and other mechanisms/channels. The signing coldkey must own the registered hotkey. When this channel's burn is enabled, the current decayed SILT price is paid from the coldkey; the call fails rather than exceeding `max_burn_tao`. That maximum bounds policy spending; fees are additional. With no enabled burn, the commitment is free apart from the normal transaction fee.

Verify afterwards: siltcli query channel-commitment

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet containing the target mechanism and hotkey. (required) |
| `--mechid` | int | Mechanism whose commitment channel to use. [default: 0] |
| `--channel` | int | Independent commitment channel; separate from the legacy commitment. [default: 0] |
| `--data` | str | Commitment bytes as UTF-8 or hex; empty plaintext clears. |
| `--max-burn-tao` | str | Maximum current SILT burn accepted; never a tip or reserve. Amount in SILT. [default: 0] |
| `--hotkey` | str | Hotkey publishing the commitment; defaults to the wallet's hotkey. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--encoding` | str | Payload encoding: 'utf8' or 'hex'. [default: utf8] |
| `--reveal-round` | int | Future drand round for a timelocked commitment; omit for plaintext. |

### `siltcli tx multisig-approve`

Register approval for a multisig call (non-final approvals).

Records the signer's approval for a pending multisig operation without dispatching anything. The *opening* approval (omit `timepoint`; reserves a deposit from the signer) embeds the full call in the extrinsic, so every co-signer can recover the call — and a ready-to-run command — straight from `multisig pending`, with no out-of-band call data. Intermediate approvals (pass the opening `timepoint`) go up hash-only, which stays cheap even for huge calls like a runtime-upgrade blob. It never executes — once `threshold - 1` approvals exist, the last signatory must send `multisig_execute` with the full call. Approving twice from the same signer, or with a mismatched timepoint, threshold, or signatory set, fails.

Cost: the SILT transaction fee; the opening approval holds the refundable deposit (read from the chain). Can't undo: an approval stays until the opener cancels the operation. Takes: one block.

| Option | Type | What it does |
| --- | --- | --- |
| `--threshold` | int | Number of approvals required to execute, counting the signer. Together with the full signatory set it identifies the multisig account, so it must match on every approval. (required) |
| `--other-signatories` | str | The other members of the multisig (every signatory except the signer), as a JSON list of addresses. The same set must be given on every approval; order does not matter (sorted automatically). (required) |
| `--call` | str | The inner call to dispatch from the multisig account, as a JSON object {"op": <intent name>, ...args}. All approvals must describe the identical call — it is matched by hash. Its arguments must be fully explicit, since it runs as the multisig account, not the signer's wallet. (required) |
| `--account-mode` | str | Account derivation: safe (the default) or legacy. A signer set saved with `multisig add` must use its saved mode; see --legacy. |
| `--timepoint` | str | Block height and extrinsic index of the approval that opened the operation, as a JSON object {"height": ..., "index": ...}. Omit on the first approval; required on every later one (read it with the multisig query). |
| `--legacy` | bool | Use the legacy multisig derivation, on purpose. Without it, a signer set saved under another derivation is refused. |

### `siltcli tx multisig-cancel`

Cancel an ongoing multisig operation (only the original depositor may).

Abandons a pending operation before it collects enough approvals: the stored approvals are discarded and the deposit reserved at opening is returned. Only the signatory who opened the operation (and paid the deposit) may cancel it. The threshold, signatory set, call, and opening `timepoint` must all match the pending operation exactly.

Cost: the SILT transaction fee; the deposit comes back. Takes: one block.

| Option | Type | What it does |
| --- | --- | --- |
| `--threshold` | int | Number of approvals required to execute, counting the signer. Together with the full signatory set it identifies the multisig account, so it must match on every approval. (required) |
| `--other-signatories` | str | The other members of the multisig (every signatory except the signer), as a JSON list of addresses. The same set must be given on every approval; order does not matter (sorted automatically). (required) |
| `--call` | str | The inner call to dispatch from the multisig account, as a JSON object {"op": <intent name>, ...args}. All approvals must describe the identical call — it is matched by hash. Its arguments must be fully explicit, since it runs as the multisig account, not the signer's wallet. (required) |
| `--account-mode` | str | Account derivation: safe (the default) or legacy. A signer set saved with `multisig add` must use its saved mode; see --legacy. |
| `--timepoint` | str | Block height and extrinsic index of the approval that opened the operation, as a JSON object {"height": ..., "index": ...}. Required — it identifies which pending operation to cancel. (required) |
| `--legacy` | bool | Use the legacy multisig derivation, on purpose. Without it, a signer set saved under another derivation is refused. |

### `siltcli tx multisig-execute`

Approve and, if the threshold is met, execute a multisig call (final approval).

Sends the full inner call along with an approval. If this is the first approval (omit `timepoint`), it opens the operation and reserves a deposit from the signer, returned when the operation completes or is cancelled. If it is the final approval — bringing the count to `threshold` — the inner call executes as the multisig account in the same extrinsic. Intermediate signers can use the cheaper `multisig_approve` (hash only), but whoever approves last must use this intent so the chain has the call to run. Every approval must repeat the same threshold, signatory set, and call; later approvals must also pass the opening `timepoint` or they will not match the pending operation.

Cost: the SILT transaction fee; the first approval also holds a refundable deposit (base plus a per-signatory amount, read from the chain), returned when the call runs or is cancelled. Can't undo: the final approval runs the call. Takes: one block per approval; the call runs when the last one lands.

| Option | Type | What it does |
| --- | --- | --- |
| `--threshold` | int | Number of approvals required to execute, counting the signer. Together with the full signatory set it identifies the multisig account, so it must match on every approval. (required) |
| `--other-signatories` | str | The other members of the multisig (every signatory except the signer), as a JSON list of addresses. The same set must be given on every approval; order does not matter (sorted automatically). (required) |
| `--call` | str | The inner call to dispatch from the multisig account, as a JSON object {"op": <intent name>, ...args}. All approvals must describe the identical call — it is matched by hash. Its arguments must be fully explicit, since it runs as the multisig account, not the signer's wallet. (required) |
| `--account-mode` | str | Account derivation: safe (the default) or legacy. A signer set saved with `multisig add` must use its saved mode; see --legacy. |
| `--timepoint` | str | Block height and extrinsic index of the approval that opened the operation, as a JSON object {"height": ..., "index": ...}. Omit on the first approval; required on every later one (read it with the multisig query). |
| `--legacy` | bool | Use the legacy multisig derivation, on purpose. Without it, a signer set saved under another derivation is refused. |

### `siltcli tx multisig-threshold-1`

Dispatch a 1-of-N multisig call immediately (single approval).

For multisig accounts with threshold 1, where any single member may act alone: the call executes in this same extrinsic, with no approval round, no timepoint, and no deposit. The multisig account is derived from the signer plus `other_signatories`, so the full member set must still be supplied even though nobody else signs. For thresholds above 1 use `multisig_execute` / `multisig_approve` instead.

Cost: the SILT transaction fee. Can't undo: the call runs at once. Takes: one block.

| Option | Type | What it does |
| --- | --- | --- |
| `--other-signatories` | str | The other members of the multisig (every signatory except the signer), as a JSON list of addresses. The same set must be given on every approval; order does not matter (sorted automatically). (required) |
| `--call` | str | The inner call to dispatch from the multisig account, as a JSON object {"op": <intent name>, ...args}. All approvals must describe the identical call — it is matched by hash. Its arguments must be fully explicit, since it runs as the multisig account, not the signer's wallet. (required) |
| `--account-mode` | str | Account derivation: safe (the default) or legacy. A signer set saved with `multisig add` must use its saved mode; see --legacy. |
| `--legacy` | bool | Use the legacy multisig derivation, on purpose. Without it, a signer set saved under another derivation is refused. |

### `siltcli tx add-stake`

Stake SILT on a validator: buy alpha on the order book, staked to `hotkey`.

siltcli's `stake add`, on Silt. There is no pool, so staking SILT means buying the subnet's alpha from people selling it; the alpha lands staked to `hotkey` (the wallet's own hotkey by default). By default it acts like a market order: up to `tolerance` past the best ask, and only the SILT that fills now is sent (the rest stays in the wallet). Give `price` and `rest` to wait on the book instead.

Cost: the SILT transaction fee; a resting offer also holds a 0.01 SILT deposit, returned when it fills or is cancelled. Can't undo: fills are final trades; getting SILT back means selling the alpha. Takes: one block (about 3 s); a resting offer waits until someone trades against it or you cancel it (offers do not expire).

Verify afterwards: siltcli query offers

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha is traded against SILT. (required) |
| `--amount-silt,--amount` | str | SILT to spend. (required) |
| `--price` | str | Limit price in SILT per alpha, as a decimal (e.g. 0.25). A buy never pays more, a sell never takes less. The exact on-chain ratio n/d is shown before signing. |
| `--stake-to` | str | Hotkey the stake is held on (the validator backing the position). |
| `--rest` `--no-rest` | bool | Leave any unfilled part on the book as a resting offer (holds a refundable 0.01 SILT deposit). Off: the book is read first and only the part that fills within the limit now is sent; the rest is not sent and stays with you. [default: no-rest] |
| `--tolerance` | float | Used only without --price: how far past the best opposite offer the limit may go, as a fraction (0.05 = 5%). [default: 0.05] |

### `siltcli tx cancel-offer`

Cancel an open offer: its escrow and deposit come back at once.

Works even when the subnet is not tradable, so escrow can always be withdrawn. Alpha from a sell that unstaked returns as free alpha.

Cost: the SILT transaction fee. The escrowed SILT or alpha and the 0.01 SILT deposit come back. Takes: one block.

Verify afterwards: siltcli query offers

| Option | Type | What it does |
| --- | --- | --- |
| `--offer-id` | int | Id of your open offer (see `market orders`). (required) |

### `siltcli tx market-buy`

Buy alpha with SILT on a subnet's order book.

Spends up to `amount_silt` SILT at prices up to `price`. Bought alpha is staked to `stake_to` when given, else to the coldkey's auto-stake hotkey for the subnet, else credited as free alpha (staked by default). Without `price` the limit is the best ask plus `tolerance`, so it acts like a market buy. With `rest` the unfilled part stays on the book as a bid. Without it, the book is read first and only the SILT that fills within the limit now is sent; the rest is not sent.

Cost: the SILT transaction fee; a resting offer also holds a 0.01 SILT deposit, returned when it fills or is cancelled. Can't undo: fills are final trades. Takes: one block (about 3 s); a resting offer waits until someone trades against it or you cancel it (offers do not expire).

Verify afterwards: siltcli query offers

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha is traded against SILT. (required) |
| `--amount-silt,--amount` | str | SILT to spend. (required) |
| `--price` | str | Limit price in SILT per alpha, as a decimal (e.g. 0.25). A buy never pays more, a sell never takes less. The exact on-chain ratio n/d is shown before signing. |
| `--stake-to` | str | Validator hotkey the bought alpha is staked to. |
| `--rest` `--no-rest` | bool | Leave any unfilled part on the book as a resting offer (holds a refundable 0.01 SILT deposit). Off: the book is read first and only the part that fills within the limit now is sent; the rest is not sent and stays with you. [default: no-rest] |
| `--tolerance` | float | Used only without --price: how far past the best opposite offer the limit may go, as a fraction (0.05 = 5%). [default: 0.05] |

### `siltcli tx market-sell`

Sell alpha for SILT on a subnet's order book.

Sells `amount_alpha` at prices down to `price`. The alpha comes from free alpha, or straight out of the stake on `from_hotkey` (unstaked first, with the `unstake_alpha` rules). Without `price` the limit is the best bid minus `tolerance`. With `rest` the unsold part stays on the book as an ask. Without it, the book is read first and only the alpha that fills within the limit now is sent; the rest is not sent and stays where it is (free alpha, or the stake).

Cost: the SILT transaction fee; a resting offer also holds a 0.01 SILT deposit, returned when it fills or is cancelled. Can't undo: fills are final trades. Takes: one block (about 3 s); a resting offer waits until someone trades against it or you cancel it (offers do not expire).

Verify afterwards: siltcli query offers

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha is traded against SILT. (required) |
| `--amount-alpha,--amount` | str | Alpha to sell, or `all` (with --from-hotkey). Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--price` | str | Limit price in SILT per alpha, as a decimal (e.g. 0.25). A buy never pays more, a sell never takes less. The exact on-chain ratio n/d is shown before signing. |
| `--from-hotkey` | str | Sell straight from the stake on this hotkey instead of free alpha. |
| `--rest` `--no-rest` | bool | Leave any unfilled part on the book as a resting offer (holds a refundable 0.01 SILT deposit). Off: the book is read first and only the part that fills within the limit now is sent; the rest is not sent and stays with you. [default: no-rest] |
| `--tolerance` | float | Used only without --price: how far past the best opposite offer the limit may go, as a fraction (0.05 = 5%). [default: 0.05] |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli tx remove-stake`

Unstake to SILT: sell alpha straight from the stake on `hotkey`.

siltcli's `stake remove`, on Silt. The stake on `from_hotkey` (the wallet's own hotkey by default) is unstaked and sold into the bids. Without `rest` only the alpha that fills within the limit now is sent; the rest stays staked. To unstake without selling, use `alpha unstake` (instant, keeps the alpha).

Cost: the SILT transaction fee; a resting offer also holds a 0.01 SILT deposit, returned when it fills or is cancelled. Can't undo: fills are final trades. Takes: one block (about 3 s); a resting offer waits until someone trades against it or you cancel it (offers do not expire).

Verify afterwards: siltcli query offers

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose alpha is traded against SILT. (required) |
| `--amount-alpha,--amount` | str | Alpha to sell, or `all` (with --from-hotkey). Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--price` | str | Limit price in SILT per alpha, as a decimal (e.g. 0.25). A buy never pays more, a sell never takes less. The exact on-chain ratio n/d is shown before signing. |
| `--from-hotkey` | str | Hotkey the stake is held on (the validator backing the position). |
| `--rest` `--no-rest` | bool | Leave any unfilled part on the book as a resting offer (holds a refundable 0.01 SILT deposit). Off: the book is read first and only the part that fills within the limit now is sent; the rest is not sent and stays with you. [default: no-rest] |
| `--tolerance` | float | Used only without --price: how far past the best opposite offer the limit may go, as a fraction (0.05 = 5%). [default: 0.05] |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli tx update-offer`

Change an open offer's amount and price (Stellar's manage-offer).

If the new price crosses the book the offer trades first; what is left rests. An amount of 0 deletes the offer and refunds escrow and deposit. A larger amount or a new price sends the offer to the back of its price level; its id stays the same.

Cost: the SILT transaction fee; a larger amount moves more SILT or alpha into escrow. Can't undo: any part that trades is final. Takes: one block.

Verify afterwards: siltcli query offer

| Option | Type | What it does |
| --- | --- | --- |
| `--offer-id` | int | Id of your open offer (see `market orders`). (required) |
| `--price` | str | Limit price in SILT per alpha, as a decimal (e.g. 0.25). A buy never pays more, a sell never takes less. The exact on-chain ratio n/d is shown before signing. (required) |
| `--amount` | str | New remaining amount: SILT for a buy offer, alpha for a sell offer. Omit to keep what is left; 0 cancels. |

### `siltcli tx add-proxy`

Authorize a delegate key to sign calls on this account's behalf.

The foundation of the keep-the-coldkey-offline setup: sign this once from the coldkey, then let the delegate submit day-to-day calls with `proxy_for=<this account>`. The chain reserves a small deposit from the signer per delegation (returned on removal). The delegate can act within `proxy_type` immediately (or after announcing, if `delay` > 0) — grant only to keys you control or fully trust. `Validate` and `Weights` cover hotkey-signed calls, so by default the wallet's hotkey signs those grants and must hold the deposit and fee. Set `from_hotkey=False` to grant from the coldkey or a proxied account instead (for example, to preserve a pure account's existing grants). `from_hotkey=True` selects the hotkey for any proxy type.

| Option | Type | What it does |
| --- | --- | --- |
| `--delegate` | str | Key that will be allowed to sign for this account. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |
| `--proxy-type` | str | Scope of calls the delegation covers. One of: Any, Owner, NonCritical, NonTransfer, Senate, NonFungible, Triumvirate, Governance, Staking, Registration, Transfer, SmallTransfer, RootWeights, ChildKeys, SudoUncheckedSetCode, SwapHotkey, SubnetLeaseBeneficiary, RootClaim, BasketTrading, Validate, Weights, Lock, GammaSpend, Trading. Senate, Triumvirate, Governance, RootWeights, GammaSpend, SubnetLeaseBeneficiary, RootClaim, BasketTrading allow nothing on Silt. Any, NonCritical, Transfer and NonTransfer can move or destroy this account's funds (NonTransfer can burn alpha and spend SILT on registrations); granting one with no delay needs --allow-funds-access. Prefer the narrowest type that covers your use. Trading can also move value: the delegate can sell this account's staked alpha (it is unstaked instantly) and its free alpha at any price it picks, and stake what it buys. A dishonest delegate can trade your free and staked alpha away at a loss, so grant it only to someone you trust. [default: Staking] |
| `--delay` | int | Announcement delay in blocks: the delegate must announce each call and wait this long before executing it, giving you time to veto. 0 executes immediately. [default: 0] |
| `--from-hotkey` `--no-from-hotkey` | bool | Signing origin: true selects the hotkey; false selects the coldkey or proxied account. Omit to use the hotkey for Validate/Weights and the coldkey for other proxy types. |
| `--allow-funds-access` `--no-allow-funds-access` | bool | Required to grant Any, NonCritical, Transfer or NonTransfer with no delay: those let the delegate move or destroy this account's funds at once. --yes doesn't skip it. [default: no-allow-funds-access] |

### `siltcli tx announce-proxy-call`

Commit the hash of a future proxy call (delayed-proxy announce step).

A delegate whose grant has `delay` > 0 must publish the call hash here and wait before `execute_proxy_announced` can reveal and run it. The chain stores only the hash; keep the plaintext locally (the CLI's protected-account store does this). The deposit reserved for the announcement is returned when the call is executed, removed, or rejected.

Cost: the SILT transaction fee plus the refundable announcement deposit (read from the chain). Can't undo: the real account or the delegate can still reject or remove it before it runs. Takes: one block, then the grant's delay before it can be executed.

| Option | Type | What it does |
| --- | --- | --- |
| `--real` | str | Account the future call will execute as (the delegation's grantor). Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |
| `--call-hash` | str | Blake2-256 hash of the exact call bytes that will later be passed to execute_proxy_announced (0x-prefixed hex). (required) |

### `siltcli tx create-pure-proxy`

Create a pure proxy: a fresh keyless account controlled via delegation.

The chain derives a new address from the signer, `proxy_type`, `index`, and the creation block. Nobody holds its private key: the spawner controls it only through the proxy relationship, and only as far as `proxy_type` allows, forever. Use `Any` (or `NonCritical`) for an account that must be able to send SILT out and be closed; with `Staking` or another narrow type, SILT sent to the account can never leave it. For a role-scoped account, create it as `Any` and add narrower proxies on top. Record the creation block and extrinsic index (shown in the result): `kill_pure_proxy` needs them to close the account later. Losing the spawner key means losing the pure proxy and anything it holds.

Cost: the SILT transaction fee plus a refundable proxy deposit (read from the chain), returned by `kill_pure_proxy`. Can't undo: the account has no key; only its spawner can act for it. Takes: one block.

| Option | Type | What it does |
| --- | --- | --- |
| `--proxy-type` | str | Scope of calls the delegation covers. One of: Any, Owner, NonCritical, NonTransfer, Senate, NonFungible, Triumvirate, Governance, Staking, Registration, Transfer, SmallTransfer, RootWeights, ChildKeys, SudoUncheckedSetCode, SwapHotkey, SubnetLeaseBeneficiary, RootClaim, BasketTrading, Validate, Weights, Lock, GammaSpend, Trading. Senate, Triumvirate, Governance, RootWeights, GammaSpend, SubnetLeaseBeneficiary, RootClaim, BasketTrading allow nothing on Silt. Any, NonCritical, Transfer and NonTransfer can move or destroy this account's funds (NonTransfer can burn alpha and spend SILT on registrations); granting one with no delay needs --allow-funds-access. Prefer the narrowest type that covers your use. Trading can also move value: the delegate can sell this account's staked alpha (it is unstaked instantly) and its free alpha at any price it picks, and stake what it buys. A dishonest delegate can trade your free and staked alpha away at a loss, so grant it only to someone you trust. For a pure proxy this is permanent: only Any or NonCritical can send SILT out and close it. (required) |
| `--delay` | int | Announcement delay in blocks: the delegate must announce each call and wait this long before executing it, giving you time to veto. 0 executes immediately. [default: 0] |
| `--index` | int | Disambiguator so one signer can create several pure proxies in one block; also part of the derived address. Keep 0 unless batching. [default: 0] |
| `--account-mode` | str | Account derivation: legacy or safe; MS wallets default to safe. |

### `siltcli tx execute-proxy-announced`

Execute a proxy call that was announced and has passed its delay.

The delayed-proxy flow: a delegate added with `delay` > 0 first announces the call's hash, waits out the delay (during which the real account can veto), then anyone may dispatch the announced call with this intent. The inner call is given as an intent op name plus its arguments and must hash to exactly what was announced. Fails if the delay has not elapsed or no matching announcement exists. Fee payer can be any funded account — it need not be the multisig that announced.

Cost: the SILT transaction fee. Can't undo: the inner call runs as announced. Takes: one block once the delay has passed.

| Option | Type | What it does |
| --- | --- | --- |
| `--delegate` | str | Delegate that made the announcement. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |
| `--real` | str | Account the call executes as (the delegation's grantor). Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |
| `--inner-op` | str | Intent op name of the announced call (see siltcli tools for the catalog). (required) |
| `--inner-args` | str | Arguments of the announced call, as a JSON object. (required) |
| `--force-proxy-type` | str | Require the delegation to be exactly this proxy type instead of accepting any type that covers the call. |
| `--announced-call-data` | str | Exact SCALE bytes (0x-hex) of the announced call. Prefer this over rebuilding from inner_op/inner_args so the hash still matches after the order book or balances move. |
| `--expected-call-hash` | str | Expected on-chain Blake2-256 commitment for the saved call bytes. |
| `--announced-spec-version` | int | Runtime spec version under which the saved call was composed. |
| `--announced-call-semantics` | str | Decoded call recorded when the announcement was composed. |

### `siltcli tx kill-pure-proxy`

Close a pure proxy account and return its reserved deposit.

Must be signed *by the pure proxy itself* (i.e. dispatched through it with `proxy_for=<pure proxy>`), and the parameters must reproduce the exact creation: spawner, type, index, plus the block height and extrinsic index of the `create_pure_proxy` call. Irreversible — any funds left in the account become permanently inaccessible, so empty it first.

| Option | Type | What it does |
| --- | --- | --- |
| `--spawner` | str | Account that originally created the pure proxy. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |
| `--proxy-type` | str | Type the pure proxy was created with (must match exactly). [default: Staking] |
| `--index` | int | Index the pure proxy was created with (must match exactly). [default: 0] |
| `--height` | int | Block number of the creating create_pure_proxy call. [default: 0] |
| `--ext-index` | int | Extrinsic index of the creating call within that block. [default: 0] |
| `--account-mode` | str | Derivation mode used when the pure proxy was created. [default: legacy] |
| `--abandon-funds` `--no-abandon-funds` | bool | Kill the pure proxy even though it still holds SILT, stake, a bond or open offers (or they couldn't be read): all of it is lost for good. --yes doesn't skip this. [default: no-abandon-funds] |

### `siltcli tx reject-proxy-announcement`

Veto a delegate's pending announcement (real-account path).

Must be signed *as the real account*. For a keyless pure proxy that means dispatching through a proxy relationship that can reach this call — typically impractical during the same delay window, which is why protected-account cancel uses `remove_proxy_announcement` (delegate path) instead.

| Option | Type | What it does |
| --- | --- | --- |
| `--delegate` | str | Delegate that made the announcement. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |
| `--call-hash` | str | Hash previously announced by the delegate (0x-prefixed hex). (required) |

### `siltcli tx remove-proxies`

Revoke every proxy delegation for the signing account at once.

A cleanup/panic switch: all delegates lose access in one call and all proxy deposits are returned. Careful if this account spawned pure proxies — they are controlled *through* delegations, so removing everything can strand them permanently (there is no key to recover a pure proxy with). `Validate` and `Weights` grants are keyed by the hotkey, so revoking those needs a second call with `from_hotkey` set.

| Option | Type | What it does |
| --- | --- | --- |
| `--from-hotkey` `--no-from-hotkey` | bool | Sign with the hotkey to revoke its Validate/Weights grants. [default: no-from-hotkey] |

### `siltcli tx remove-proxy`

Revoke one proxy delegation.

The (delegate, proxy_type, delay) triple must match the original `add_proxy` exactly — a mismatch fails with NotFound rather than removing a different delegation. The proxy deposit reserved at add time is returned to the signer. `Validate` and `Weights` grants are revoked by the hotkey that granted them. Check current delegations with `siltcli query proxies`.

| Option | Type | What it does |
| --- | --- | --- |
| `--delegate` | str | Delegate whose authorization to revoke. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |
| `--proxy-type` | str | Type the delegation was granted with (must match exactly). [default: Staking] |
| `--delay` | int | Delay the delegation was granted with (must match exactly). [default: 0] |

### `siltcli tx remove-proxy-announcement`

Cancel one of your own pending proxy announcements (delegate path).

Signed by the delegate that announced the call. Returns the announcement deposit. Prefer this over `reject_proxy_announcement` when the real account is a keyless pure proxy (it has no key to sign a reject).

| Option | Type | What it does |
| --- | --- | --- |
| `--real` | str | Account the announcement targeted (the delegation's grantor). Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |
| `--call-hash` | str | Hash previously passed to announce_proxy_call (0x-prefixed hex). (required) |

### `siltcli tx set-validator-key`

Register or rotate your validator's ML-DSA-65 consensus key.

Make the key and its proof of possession on the validator node (`node-subtensor seat-key generate`, then the command printed by `siltcli validator pop-command`). The proof binds the key to this account and this chain. A new key takes effect from the next session in which the account is an elected validator.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |
| `--public-key` | str | Validator public key (hex, 1952 bytes ML-DSA-65), from `node-subtensor seat-key generate`. (required) |
| `--pop` | str | Proof of possession (hex, 3309 bytes), from `node-subtensor seat-key sign-pop` (see `siltcli validator pop-command`). (required) |

### `siltcli tx bond`

Bond SILT for staking (Silt NPoS); adds to the bond if one exists.

The bonded SILT stays in your account but cannot be spent while bonded. Bonding alone earns nothing: then `nominate` validators (at least 1 SILT bonded) or `validate` (at least 1,000 SILT). Rewards are paid per era (24 hours) to `payee`: `Staked` adds them to the bond (default), `Stash` pays them to the account unbonded, `Account` to another address, `None` nowhere. The payee is set by the first bond; adding to a bond keeps the stored payee: a different `payee` is refused, change it with `set_payee` (`siltcli stake set-payee`).

Cost: the transaction fee in SILT; the bonded SILT is held, not spent. Undo: `unbond`. A nominator gets it back at once; a validator's own bond (or one that validated recently) waits BondingDuration, 28 eras (about 28 days) on mainnet, and stays slashable until then. Takes: the bond is held at once; it earns from the next era after you `nominate` or `validate`.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |
| `--amount-silt,--amount` | str | SILT to bond. Or pass `--max`. (required) |
| `--payee` | str | Where rewards go: Staked, Stash, Account, None (Staked = compound; None = nobody, the rewards are lost). Account(ADDRESS) pays another Silt address. Only for a first bond (default Staked); adding to a bond keeps the stored payee (change it with `stake set-payee`). |
| `--payee-account` | str | Address that receives rewards when --payee Account. |
| `--max` | bool | Bond everything free except a fee reserve (0.01 SILT, plus the existential deposit), so the account can still pay to nominate, unstake or send. |

### `siltcli tx chill`

Stop validating or nominating, from the next era. The bond stays bonded.

A stash that validated still unbonds over 28 eras after chilling.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli tx nominate`

Nominate up to 16 validators with your bonded SILT.

Replaces any earlier nominations, from the next era's election. Your bond backs the elected validators you chose; rewards are shared per era by stake, after each validator's commission. Nominators are never slashed, and can unstake at once (`unbond`).

Cost: the transaction fee in SILT; nothing is spent or locked beyond your bond. Undo: nominate again (replaces the list) or `chill`. Takes: effective from the next era's election (eras last 24 hours).

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |
| `--validators` | str | Validator stash addresses (1 to 16). Comma-separated values (e.g. 1,2) or a JSON list. (required) |

### `siltcli tx payout-stakers`

Pay out a validator's era rewards to it and all its nominators.

Rewards are paid automatically; this pays an era now. Anyone may call it (it costs the caller the fee). Each era is paid once. Several eras go in one all-or-nothing batch.

| Option | Type | What it does |
| --- | --- | --- |
| `--validator` | str | Validator stash address. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |
| `--eras` | str | Era indexes to pay (see `siltcli stake rewards`). Comma-separated values (e.g. 1,2) or a JSON list. (required) |

### `siltcli tx rebond`

Cancel unbonding: put SILT that is still unbonding back to work (validators).

A validator's unbond takes 28 eras; until it finishes, `rebond` returns part or all of it to the active bond, newest unbonding first, so it earns and backs the validator again. It stays slashable, as before. Nominators unstake instantly, so they never have unbonding SILT to rebond.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |
| `--amount-silt,--amount` | str | Unbonding SILT to put back to work (siltcli: a number or `all`). (required) |

### `siltcli tx set-payee`

Change where this account's staking rewards go.

Pays each era's reward to `payee`: `Staked` adds it to the bond, `Stash` to the account unbonded, `Account` to another Silt address (checked like any destination), `None` to nobody (the reward is lost). The account must be bonded. The review shows the current payee and the new one.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |
| `--payee` | str | Where rewards go: Staked, Stash, Account, None (Staked = compound; None = nobody, the rewards are lost). Account(ADDRESS) pays another Silt address. (required) |
| `--payee-account` | str | Address that receives rewards when --payee Account. |

### `siltcli tx unbond`

Unstake bonded SILT: instant for nominators, 28 eras for validators.

A stash that is not a validator, and was not one within the chain's BondingDuration, gets the SILT back at once. Unstaking during an era forfeits that era's reward on the unstaked part. A validator's (or recent validator's) bond unbonds over BondingDuration and stays slashable; then `withdraw` frees it. Unbonding below the minimum bond needs `chill` first.

Cost: the transaction fee in SILT, plus this era's reward on the unstaked part. Can't be undone: the era's reward on that part is forfeited; bond again to restake. Takes: instant for nominators. For validators, BondingDuration eras: 28 eras (about 28 days, eras last 24 hours) on mainnet. `siltcli stake status` reads the chain's value and shows the eras left and an approximate date for each unbonding amount.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |
| `--amount-silt,--amount` | str | SILT to unstake, or `all`. Pass `all` for the entire available amount. (required) |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli tx validate`

Offer to validate, with a commission. Needs 1,000 SILT bonded and a key.

From the next election the stash is a validator candidate; the chain elects the most-backed candidates up to the validator count (1 at launch). Set the consensus key with `set_validator_key` before the election. Commission (0-100%) is taken from the validator's era reward before the rest is shared by stake; validators also earn on their own stake. A validator's own bond is slashable and unbonds over 28 eras.

Cost: the transaction fee in SILT. Risk: the validator's own bond can be slashed for misbehaviour (slashes wait 27 eras so the stewards can cancel a wrong one). Undo: `chill` from the next era; the bond then still unbonds over 28 eras (about 28 days) on mainnet.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |
| `--commission` | float | Commission in percent, 0 to 100. (required) |
| `--blocked` `--no-blocked` | bool | Refuse new nominations (existing ones stay). [default: no-blocked] |

### `siltcli tx withdraw-unbonded`

Free SILT whose unbonding has finished (validators; 28 eras on mainnet).

Nominator unstakes are instant and need no withdraw. `siltcli stake status` shows the eras left for each unbonding amount.

Verify afterwards: siltcli query staking-account

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli tx announce-coldkey-swap`

Notice: changing an account's main key (coldkey swap), including moving an account into a protected account, is temporarily unavailable. An upgrade will fix it. Don't announce a swap until then: an announcement would lock the account for about 6 days without completing. If you already announced one, you can clear it once that waiting period has passed (about 6 days after you announced).

Announce (commit to) a coldkey swap; executable after the chain's delay.

Step one of the two-step coldkey migration: publishes `new_coldkey_ss58` (validated before any fee — destination must not be a hotkey, must not hold active locks, and the combined swap work must fit one call) and starts the chain's announcement delay. After the delay, run the `swap_coldkey_announced` intent to move this coldkey's balance, stake and subnet ownership to the new key, merging with any assets the destination already holds. NOT moved: the staking bond, nominations, a chain-validator role, and open order-book offers and their deposits; they stay with the old coldkey (unbond and cancel them first). Check timing with the `coldkey_swap_announcement` read. Every announcement, including a re-announcement after the chain's reannouncement delay, charges the key-swap cost (0.1 SILT, recycled). While an announcement is pending, the chain blocks every other signed extrinsic from this coldkey — only the swap-related calls and shielded (encrypted) submission go through — so the account is operationally locked for the full delay. Before announcing, be certain you control the new coldkey and have its mnemonic backed up. A pending announcement can be cancelled with `clear_coldkey_swap_announcement`, and the legitimate holder can freeze an unauthorized one with `dispute_coldkey_swap`.

What does NOT move: the NPoS staking bond, your nominations and your open order-book offers stay with the old coldkey. Unbond, chill and cancel offers first if you want them on the new key.

Cost: 0.1 SILT key-swap cost (recycled) plus the fee, on every announcement. Takes: the announcement delay (5 days on mainnet; 1 day before a re-announcement), during which this coldkey can sign nothing else. Can't be undone once the swap executes.

| Option | Type | What it does |
| --- | --- | --- |
| `--new-coldkey` | str | Coldkey that takes over this coldkey's balance, stake and subnets once the swap executes (not its bond, nominations, validator role or open offers); validated and reserved before the announcement fee is charged. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |
| `--hashed-descriptor` | str | Public descriptor hex for a remote hashed destination's registration. |
| `--leave-behind-bond-and-offers` `--no-leave-behind-bond-and-offers` | bool | Swap even though a staking bond or open order-book offers (or ones that couldn't be read) stay on the OLD coldkey. After the announcement the old key can't unbond or cancel them. --yes alone never implies this. [default: no-leave-behind-bond-and-offers] |

### `siltcli tx associate-hotkey`

Associate a hotkey with the signing coldkey.

Records on chain that the signing coldkey owns the hotkey, without registering it on any subnet or staking anything. Useful when the pairing should be visible before the hotkey's first registration (registration and staking establish it as a side effect). The chain only associates hotkeys that are not already owned: if the hotkey already belongs to a coldkey the call succeeds but is silently a no-op — it does not error, and it does not take over the hotkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Hotkey to record as owned by the signing coldkey. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli tx burned-register`

Register a hotkey on a subnet by paying the registration cost.

Burns the subnet's current floating registration cost from the signing coldkey and assigns the hotkey a UID. The whole cost is burned; nothing is locked or refunded. The cost is read once before review and the call is sent as `register_limit`, so the chain refuses it (nothing burned) if the cost has risen above the reviewed cost plus a small margin. Fails with `SubNetRegistrationDisabled` while the subnet's `registration_allowed` toggle is off. On a full subnet, registering evicts the non-immune neuron with the lowest emission (ties broken by older registration block, then lower UID), and the new UID can itself be evicted once its immunity period ends.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to register on. (required) |
| `--hotkey` | str | Hotkey that receives the UID; defaults to the wallet's hotkey. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli tx clear-coldkey-swap-announcement`

Notice: changing an account's main key (coldkey swap), including moving an account into a protected account, is temporarily unavailable. An upgrade will fix it. Don't announce a swap until then: an announcement would lock the account for about 6 days without completing. If you already announced one, you can clear it once that waiting period has passed (about 6 days after you announced).

Cancel a pending coldkey swap announcement (after the reannouncement delay).

Withdraws this coldkey's own pending swap announcement so the swap can no longer be executed — use it if you announced to the wrong key or changed your mind. Only clearable once the current block reaches the swap's execute block plus the reannouncement delay — i.e. roughly the announcement delay (~5 days) PLUS the reannouncement delay (~1 day) after announcing — so it cannot be used to rapidly cycle announcements. Nothing moves; a fresh `announce_coldkey_swap` can be made afterwards. If the announcement was made by an attacker, `dispute_coldkey_swap` is the right call instead.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli tx commit-weight-hash`

Submit a legacy salt-based weight hash for one subnet mechanism.

Use this only with the legacy commit/reveal protocol, followed by `RevealWeights` with the same mechanism, uids, values, salt, and version key. Most validators should use `CommitWeights` for a timelocked commit or `SetWeights` to select the subnet's configured path automatically. With `for_hotkey`, the signing hotkey must be that validator's authorized delegate on this mechanism; the delegate pays the normal transaction fee.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose miners the weights score. (required) |
| `--commit-hash` | str | Legacy weight commit hash (0x-prefixed H256). (required) |
| `--mechid` | int | Mechanism index within the subnet. 0 is the default (and for most subnets the only) mechanism. [default: 0] |
| `--for-hotkey` | str | Validator hotkey to act for. Requires the hotkey to have authorized the signing hotkey as its weight delegate on this netuid and mechanism; normal transaction fees are paid by the delegate. |

### `siltcli tx commit-weights`

Timelock-encrypt and commit weights, forcing the commit-reveal path.

Encrypts the weights with drand timelock encryption and submits the ciphertext; the weights stay hidden until the chain auto-decrypts and applies them at the reveal round (no separate reveal call is needed). Hiding weights until the round closes prevents other validators from copying them. Signed by the hotkey, with the same preflight, conforming, and rate-limit behavior as `set_weights`. Use `set_weights` instead unless you need to force the commit path regardless of the subnet's commit-reveal setting.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose miners the weights score. (required) |
| `--uids` | str | Miner UIDs being weighted, as a list parallel to weights. Omit when weights is given as a uid-to-weight mapping. Comma-separated values (e.g. 1,2) or a JSON list. |
| `--weights` | str | Relative weight per miner: either a JSON object mapping uid to weight, or a list parallel to uids. Values are relative, not absolute; they are clipped to the subnet's max-weight limit, normalized, and quantized before submission. Comma-separated values (e.g. 1,2) or a JSON list. |
| `--mechid` | int | Mechanism index within the subnet. 0 is the default (and for most subnets the only) mechanism. [default: 0] |
| `--version-key` | int | Weights version key checked against the subnet's required version. Leave 0 unless the subnet owner requires a specific value. [default: 0] |
| `--for-hotkey` | str | Validator hotkey to act for. Requires the hotkey to have authorized the signing hotkey as its weight delegate on this netuid and mechanism; normal transaction fees are paid by the delegate. |
| `--raw-u16` `--no-raw-u16` | bool | Preserve exact u16 integer ratios on Null subnets; no scaling or clipping. [default: no-raw-u16] |
| `--commit-reveal-version` | int | Commit-reveal protocol version to tag the commit with. Keep the default unless the subnet requires an older protocol. [default: 4] |

### `siltcli tx decrease-take`

Decrease the delegate take of a hotkey.

The delegate take is the fraction of staking emissions a delegate hotkey keeps for itself before distributing the rest to its nominators. This call only moves the take downward — the chain rejects values at or above the current take — and unlike increases it is not rate limited, so lowering your take is always available. Signed by the coldkey that owns the hotkey. Use `set_take` to land on an absolute value without tracking direction.

| Option | Type | What it does |
| --- | --- | --- |
| `--take` | str | New take: a 0..1 fraction (e.g. 0.18 for 18 percent) or the raw u16 proportion (0..65535). The chain enforces its configured take bounds. (required) |
| `--hotkey` | str | Hotkey the operation applies to. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli tx disassociate-hotkey`

Release a hotkey owned by the signing coldkey so any coldkey can associate it.

The reverse of `AssociateHotkey`. The chain refuses while anything still refers to the hotkey: stake, a registration, delegate status, a child or parent link or child take, an auto-stake route, subnet ownership, a pending child change, a service, a lock, swap lineage or voting power.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Hotkey to release from the signing coldkey. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli tx dispute-coldkey-swap`

Freeze this coldkey entirely; only the stewards can lift a dispute.

The recovery path for a compromised coldkey: if a swap was announced on your coldkey that you did not initiate, disputing freezes the account entirely — the chain rejects ALL signed extrinsics from it, including executing the swap, clearing the announcement, or disputing again — until the stewards clear it with `reset_coldkey_swap` (see below). Sign it from the affected coldkey itself. It does not cancel the announcement or move anything — it locks the situation so an attacker cannot complete the takeover while the stewards investigate. Use `clear_coldkey_swap_announcement` instead to withdraw an announcement you made yourself.

Who can lift it: only the stewards (the chain's sudo, a 2-of-3 multisig), and only until block 2,592,000 (about day 90; Siltapp shows it as #2,992,000), when the stewards' powers end. After that block no call in this runtime can lift a dispute: dispute only a swap you did not start.

Cost: the fee in SILT. Can't be undone by you.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli tx increase-take`

Increase the delegate take of a hotkey.

The delegate take is the fraction of staking emissions a delegate hotkey keeps for itself before distributing the rest to its nominators. This call only moves the take upward: the chain rejects values at or below the current take, values above the configured maximum, and increases made sooner than the take rate limit allows. Signed by the coldkey that owns the hotkey. Use `set_take` if you just want to land on an absolute value without tracking the direction yourself.

| Option | Type | What it does |
| --- | --- | --- |
| `--take` | str | New take: a 0..1 fraction (e.g. 0.18 for 18 percent) or the raw u16 proportion (0..65535). The chain enforces its configured take bounds. (required) |
| `--hotkey` | str | Hotkey the operation applies to. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli tx lock-stake`

Lock alpha stake on a subnet, building conviction toward a hotkey (not part of Silt).

Not part of Silt: siltcli refuses it before signing.

Commits part of the signing coldkey's alpha on the subnet as locked stake: the locked amount builds conviction the longer it stays locked. The lock acts as a subnet-wide floor on unstaking, not a hold on a specific position — the coldkey can freely unstake anything above the locked mass, and the locked amount itself keeps earning normally. The coldkey's total alpha on the subnet, summed across all hotkeys, must cover the locked amount; conviction can be pointed at one hotkey while the stake sits on another. If a lock already exists on the subnet, the hotkey must match the existing lock's hotkey or the call fails with `LockHotkeyMismatch` — repeat calls only top up the lock; use `move_lock` to change hotkeys. Whether the lock decays over time or persists is controlled per coldkey per subnet with `set_perpetual_lock`. Pass `all` to lock every unlocked alpha the coldkey holds on the subnet (a top-up of the remaining free mass).

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet the locked stake lives on. (required) |
| `--amount-alpha,--amount` | str | How much of the existing unlocked stake to lock, or `all`. Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--hotkey` | str | Hotkey the lock's conviction is credited to. Defaults to the wallet hotkey. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli tx move-lock`

Move an existing lock from one hotkey to another on a subnet (not part of Silt).

Not part of Silt: siltcli refuses it before signing.

Re-points the signing coldkey's entire stake lock on the subnet at the destination hotkey, carrying the locked mass with it. Accrued conviction is preserved only when the origin and destination hotkeys are owned by the same coldkey (e.g. rotating your own validator hotkeys); if the destination hotkey belongs to a different coldkey, conviction resets to zero and matures again from scratch. The destination hotkey must exist on chain (fails with `HotKeyAccountNotExists`). Fails if there is no existing lock on the subnet to move.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet the lock lives on. (required) |
| `--destination-hotkey` | str | Hotkey the lock is moved to. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). (required) |

### `siltcli tx move-stake`

Move staked alpha from one hotkey to another on the same subnet.

Re-delegates an existing position without passing through free alpha: the stake leaves the origin hotkey and lands on the destination hotkey, on the same subnet. Ownership stays with the signing coldkey; use `transfer_stake` to hand the position to another coldkey. Pass `all` to move the entire origin position.

Silt has no pools, so a move to another subnet would be a trade: sell on one subnet's order book and buy on the other's (`siltcli market`). The chain rejects a cross-subnet move with `CrossSubnetStakeMoveDisabled`.

| Option | Type | What it does |
| --- | --- | --- |
| `--origin-hotkey` | str | Hotkey the stake moves away from. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). (required) |
| `--dest-hotkey` | str | Hotkey the stake moves to. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). (required) |
| `--netuid` | int | Subnet the stake lives on. (required) |
| `--amount-alpha,--amount` | str | How much of the origin position to move, or `all`. Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli tx register-subnet`

Create a new subnet owned by the signing coldkey. Burns SILT.

Registers a new subnet with the signing coldkey as owner and the wallet's hotkey as the subnet-owner hotkey. The cost is **burned**: nothing is locked and nothing is ever refunded. The price starts at twice the last burn and falls linearly by the last burn every `NetworkBurnDecayInterval` blocks (201,600, about 7 days, on mainnet), never below the floor (1 SILT on mainnet). Read the current cost first with the `network_burn_cost` read (`siltcli subnets burn-cost`).

One subnet registration per `NetworkRegistrationCooldown` blocks across the whole network (28,800, about one day at 3-second blocks, on mainnet); `siltcli subnets create` reads the next open block from the chain. Subnets are permanent: there is no subnet limit, no pruning and no dissolution. Registration opens at `SubnetRegistrationStartBlock` (the consensus switch); earlier calls fail with `SubnetRegistrationNotOpen`. The new subnet starts with no alpha and inactive: call `start_call` once the activation delay has passed to start epochs and emission.

Cost: the burn (shown before you sign) plus the fee, in SILT. Can't be undone: the burn is never refunded and the subnet can't be deleted. Takes: one block; the subnet starts emitting after `start_call`.

| Option | Type | What it does |
| --- | --- | --- |
| `--hotkey` | str | Subnet-owner hotkey for the new subnet; defaults to the wallet's hotkey. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--ticker` | str | Optional ticker for the subnet's alpha: 1 to 8 capital letters or digits, starting with a letter. SILT is reserved. |

### `siltcli tx release-own-coldkey-swap-destination-reservation`

Free a coldkey-swap destination reservation that names this account.

Announce exclusively reserves its destination so a third party cannot register that address as a hotkey during the delay. If someone else announced a swap into your coldkey (or you no longer want the hold), sign this from the reserved destination to drop exclusivity. The announcer's announcement may still exist; reservations also expire after `when + reannouncement delay`.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli tx reset-axon`

Reset (stop serving) this hotkey's axon endpoint on a subnet.

Republishes the axon record as a placeholder (ip 0, port 1, protocol 4) so validators stop routing traffic to the old address; the storage entry is not removed. Signed by the hotkey. Use this when taking a miner offline or before moving it, then publish the new address with `serve_axon` when it is back up.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose published axon endpoint to clear. (required) |

### `siltcli tx reveal-weights`

Reveal previously committed weights (legacy salt-based commit-reveal).

Completes the old two-step commit-reveal flow: the uids, weights, salt, and version key must hash to exactly what was committed earlier. The reveal is valid on exactly one epoch — the commit's epoch plus the subnet's reveal period; revealing earlier fails, and once that epoch has passed the commit is expired and dropped. The chain hashes the quantized u16 values, so the inputs here must be the same values passed at commit time (`build()` re-normalizes floats: identical proportions produce identical u16s). Signed by the hotkey that made the commit. Only needed for legacy salt-based commits — the timelocked path used by `set_weights` and `commit_weights` is auto-revealed by the chain and never needs this call.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose miners the weights score. (required) |
| `--uids` | str | Miner UIDs exactly as committed, as a list parallel to weights. Comma-separated values (e.g. 1,2) or a JSON list. (required) |
| `--weights` | str | Weights exactly as committed, as a list parallel to uids. Comma-separated values (e.g. 1,2) or a JSON list. (required) |
| `--salt` | str | Salt used when the commit was made; must match to reveal. Comma-separated values (e.g. 1,2) or a JSON list. (required) |
| `--version-key` | int | Version key used when the commit was made. [default: 0] |
| `--mechid` | int | Mechanism index within the subnet. 0 is the default (and for most subnets the only) mechanism. [default: 0] |
| `--for-hotkey` | str | Validator hotkey to act for. Requires the hotkey to have authorized the signing hotkey as its weight delegate on this netuid and mechanism; normal transaction fees are paid by the delegate. |

### `siltcli tx serve-axon`

Publish this hotkey's axon endpoint (ip:port) for a subnet.

Writes the connection info to chain storage so validators on the subnet know where to reach this miner or validator; it does not start any server — running the actual axon service is up to the caller. Signed by the hotkey, which must be registered on the subnet, and subject to the chain's serving rate limit (re-publishing too soon fails). Use `serve_axon_tls` if peers should verify a TLS certificate, and `reset_axon` to stop advertising the endpoint.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet on which to publish the endpoint. (required) |
| `--ip` | str | Public IPv4 or IPv6 address of the endpoint, in standard dotted or colon notation. (required) |
| `--port` | int | TCP port the endpoint listens on. (required) |
| `--protocol` | int | Application protocol tag stored alongside the endpoint; its meaning is subnet-defined. [default: 4] |
| `--version` | int | Version number of the serving neuron's software, stored with the endpoint. [default: 1] |

### `siltcli tx serve-axon-tls`

Publish this hotkey's axon endpoint with a neuron certificate.

Same as `serve_axon` plus a compact neuron certificate stored on chain: one algorithm byte followed by up to 64 bytes of public key — not an X.509 TLS certificate blob (anything else fails to decode). The chain only publishes the key for peers to fetch; there is no chain-side TLS handshake, and running any TLS endpoint is up to the caller. Signed by the hotkey, which must be registered on the subnet. Use plain `serve_axon` when peers do not need a published key.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet on which to publish the endpoint. (required) |
| `--ip` | str | Public IPv4 or IPv6 address of the endpoint, in standard dotted or colon notation. (required) |
| `--port` | int | TCP port the endpoint listens on. (required) |
| `--certificate` | str | Neuron certificate as 0x-prefixed hex: 1 algorithm byte followed by up to 64 bytes of public key. Not an X.509 certificate; other formats fail to decode on chain. (required) |
| `--protocol` | int | Application protocol tag stored alongside the endpoint; its meaning is subnet-defined. [default: 4] |
| `--version` | int | Version number of the serving neuron's software, stored with the endpoint. [default: 1] |

### `siltcli tx serve-prometheus`

Publish this hotkey's prometheus metrics endpoint (ip:port) for a subnet.

Advertises where this neuron's prometheus metrics can be scraped, separate from the axon endpoint used for inter-neuron traffic. Signed by the hotkey, which must be registered on the subnet, and subject to the same serving rate limit as `serve_axon`. Like the axon calls, this only writes chain data — running the metrics server is up to the caller.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet on which to publish the endpoint. (required) |
| `--ip` | str | Public IPv4 or IPv6 address of the endpoint, in standard dotted or colon notation. (required) |
| `--port` | int | TCP port the endpoint listens on. (required) |
| `--version` | int | Version number of the serving neuron's software, stored with the endpoint. [default: 1] |

### `siltcli tx set-auto-stake`

Auto-stake future mining rewards on a subnet to a chosen hotkey.

Sets the coldkey's autostake destination for the subnet: all future rewards earned there are automatically staked to the chosen hotkey (defaulting to the wallet's own hotkey) instead of accumulating unstaked. A configuration change only — it moves no funds by itself and applies just to that subnet. The hotkey must be registered on the subnet (`HotKeyNotRegisteredInSubNet`), and setting the hotkey that is already the destination fails (`SameAutoStakeHotkeyAlreadySet`). Call it again with a different hotkey to redirect; read the current setting back with the `auto_stake` read.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose future rewards are auto-staked. (required) |
| `--hotkey` | str | Hotkey the rewards are staked to. Defaults to the wallet's own hotkey. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli tx set-childkey-take`

Set the childkey take for a hotkey on a subnet (not part of Silt).

Not part of Silt: siltcli refuses it before signing.

The childkey take is the fraction of emissions a child hotkey keeps from the stake weight its parents delegate to it, before passing the remainder through. It is set per subnet, unlike the global delegate take. Signed by the coldkey that owns the child hotkey. The chain enforces both its minimum and maximum childkey take bounds, and rate-limits only increases — decreases apply immediately, so lowering the take is always available.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet the childkey take applies to. (required) |
| `--take` | str | New take: a 0..1 fraction (e.g. 0.18 for 18 percent) or the raw u16 proportion (0..65535). The chain enforces its configured take bounds. (required) |
| `--hotkey` | str | Hotkey the operation applies to. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli tx set-children`

Assign child hotkeys with stake-weight proportions on a subnet (not part of Silt).

Not part of Silt: siltcli refuses it before signing.

Childkeys let a parent hotkey delegate a fraction of its stake weight to other hotkeys on one subnet — commonly used to split validation duties or point stake at a separate validating key without moving the stake itself. Each entry in `children` is a pair of proportion and hotkey address. A proportion with a decimal point is the human 0..1 fraction of the parent's stake weight (e.g. 0.5); a plain integer is the raw u64 share of u64::MAX. The proportions must not sum past the whole. The call replaces the full child set, so pass an empty list to revoke all children. Signed by the coldkey that owns the parent hotkey, and subject to the chain's childkey rate limit.

Chain guards: not allowed on the root subnet; at most 5 children per hotkey per subnet; duplicate children are rejected; a hotkey that is a parent of this hotkey cannot be added as its child (relations stay bipartite); and the parent hotkey needs a minimum own stake (StakeThreshold) unless it is the subnet-owner hotkey. Changes take effect after a chain-defined cooldown, except on subnets whose subtoken is not yet enabled, where they apply immediately.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet on which the child relationships apply. (required) |
| `--children` | str | JSON list of proportion-and-hotkey pairs; each proportion is a 0..1 fraction (e.g. 0.5) or a raw u64 share of u64::MAX of the parent's stake weight delegated to that child. An empty list revokes all children. (required) |
| `--hotkey` | str | Hotkey the operation applies to. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli tx set-identity`

Publish an on-chain identity (name, links, description) for the coldkey.

Stores public, human-readable metadata against the signing coldkey so explorers, wallets, and delegators can recognize it — useful for validator operators and subnet owners who want a public face. The signing coldkey must own at least one hotkey registered on some subnet, else the call fails with `HotKeyNotRegisteredInNetwork`. Everything submitted is public and permanent history on chain, so include nothing sensitive. Calling again overwrites the whole identity (empty fields clear their previous values); the chain enforces length limits on each field. Purely cosmetic: no effect on balances, stake, or permissions.

| Option | Type | What it does |
| --- | --- | --- |
| `--name` | str | Display name shown for this coldkey. (required) |
| `--url` | str | Website associated with this identity. |
| `--github-repo` | str | GitHub repository URL. |
| `--image` | str | Avatar or logo image URL. |
| `--discord` | str | Discord handle or server invite. |
| `--description` | str | Short free-text description of who this key belongs to. |
| `--additional` | str | Any extra free-text information to publish. |

### `siltcli tx set-mech-weight-delegate`

Authorize or revoke one hotkey's weight delegate on one subnet mechanism.

Signed by the registered validator hotkey. The delegate may submit direct, legacy commit/reveal, or timelocked weight calls *for* this hotkey and mechanism only, paying normal transaction fees itself. Authorization does not transfer stake or ownership and is independent on every mechanism. Pass `delegate=None` (or use the CLI's `weights delegate revoke`) to revoke it. Existing delegated calls remain subject to the validator's registration, permit, stake, rate-limit, and weight rules.

Verify afterwards: siltcli query mech-weight-delegate

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet containing the validator hotkey. (required) |
| `--mechid` | int | Mechanism index within the subnet. 0 is the default (and for most subnets the only) mechanism. [default: 0] |
| `--delegate` | str | Account authorized to submit weights for this hotkey; null revokes. The runtime accepts any account, but delegated intents sign with a hotkey. |

### `siltcli tx set-perpetual-lock`

Enable or disable perpetual lock mode for a coldkey on a subnet (not part of Silt).

Not part of Silt: siltcli refuses it before signing.

Switches how the signing coldkey's stake lock on the subnet behaves over time: perpetual mode keeps the lock (and its conviction) in force indefinitely, while decaying mode lets it wind down over time so the stake eventually becomes liquid again. A per-coldkey, per-subnet setting that moves no funds by itself — it changes the behavior of locks created with `lock_stake`. Enabling perpetual mode means the locked stake stays illiquid until you switch back to decaying and the lock runs off.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose lock mode is changed. (required) |
| `--enabled` `--no-enabled` | bool | True for perpetual mode (lock never decays), false for decaying mode. (required) |

### `siltcli tx set-reject-locked-alpha`

Opt the signing coldkey in or out of receiving locked alpha.

Coldkeys reject incoming locked alpha by default, so a locked-stake transfer (`transfer_stake` of conviction-locked alpha, or a coldkey swap that carries locks) to a coldkey that has not opted in fails with `AccountRejectsLockedAlpha`. Pass `enabled=False` to opt in and accept locked alpha, or `enabled=True` to restore the default and reject it again. A per-coldkey account flag that moves no funds by itself.

| Option | Type | What it does |
| --- | --- | --- |
| `--enabled` `--no-enabled` | bool | True to reject incoming locked alpha (the chain default), false to accept it. (required) |

### `siltcli tx set-reject-staking-hotkey-growth`

Refuse new staking hotkeys introduced by other accounts.

Off by default. Incoming transfers can still use hotkeys already listed or owned by the receiver. A subnet hotkey swap renames an existing entry when possible; otherwise the receiver's stake stays on the old hotkey. The flag follows a coldkey swap and does not move funds. The coldkey's own staking actions remain subject to the overall 256-entry cap.

| Option | Type | What it does |
| --- | --- | --- |
| `--enabled` `--no-enabled` | bool | True to refuse third-party staking-list growth; false to allow it up to the third-party cap. (required) |

### `siltcli tx set-service`

Publish this hotkey's service on a subnet, with the url where it describes its services.

The chain stores the url only; the document the url points to (the services and their interfaces) is the publisher's. Signed by the coldkey; the hotkey must hold a validator permit on the subnet, or be the subnet owner's hotkey with the subnet owner signing. An empty url removes the service.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet on which to publish the service. (required) |
| `--url` | str | An http(s) url of the services document, up to 256 bytes; empty removes it. (required) |
| `--hotkey` | str | Hotkey whose service it is; defaults to the wallet's. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli tx set-take`

Set the delegate take to an absolute value.

The delegate take is the fraction of staking emissions a delegate hotkey keeps before distributing the rest to its nominators. This is sugar over the chain's directional `increase_take` / `decrease_take`: it reads the current take and dispatches whichever call moves it to `take`, so you do not need to know the current value. Signed by the coldkey that owns the hotkey. If the move is upward it inherits the increase path's constraints (take maximum and rate limit on increases).

| Option | Type | What it does |
| --- | --- | --- |
| `--take` | str | New take: a 0..1 fraction (e.g. 0.18 for 18 percent) or the raw u16 proportion (0..65535). The chain enforces its configured take bounds. (required) |
| `--hotkey` | str | Hotkey the operation applies to. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |

### `siltcli tx set-weights`

Set validator weights, auto-selecting plaintext or commit-reveal.

The one entry point validators need for scoring miners: it conforms the weights to the subnet's hyperparameters (max-weight clip, u16 quantization, minimum weight count) and submits via whichever path the subnet runs — a plain `set_weights` when commit-reveal is off, or a timelock-encrypted commit (auto-revealed by the chain at the drand reveal round) when it is on. Signed by the hotkey, which must be registered on the subnet. Before signing it preflights registration and the rate limit, so those failures are caught fast with the same error the chain would return; the rate-limit error says how many blocks to wait. The chain additionally enforces checks that are not preflighted: the hotkey must hold the minimum stake to set weights and a validator permit. Null has one permit holder, the highest-stake UID; self weights and subnet ownership do not bypass that permit. Yuma retains its owner and self-weight exceptions. On a Null subnet one row holds at most `max(1, 2500 // mechanism_count)` weights (2,500 with one mechanism, 156 with sixteen); a longer row is refused before it is signed or encrypted. `version_key` must not be older than the subnet's required version. Prefer this over `commit_weights`/`reveal_weights` unless you specifically need to force one path.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose miners the weights score. (required) |
| `--uids` | str | Miner UIDs being weighted, as a list parallel to weights. Omit when weights is given as a uid-to-weight mapping. Comma-separated values (e.g. 1,2) or a JSON list. |
| `--weights` | str | Relative weight per miner: either a JSON object mapping uid to weight, or a list parallel to uids. Values are relative, not absolute; they are clipped to the subnet's max-weight limit, normalized, and quantized before submission. Comma-separated values (e.g. 1,2) or a JSON list. |
| `--mechid` | int | Mechanism index within the subnet. 0 is the default (and for most subnets the only) mechanism. [default: 0] |
| `--version-key` | int | Weights version key checked against the subnet's required version. Leave 0 unless the subnet owner requires a specific value. [default: 0] |
| `--for-hotkey` | str | Validator hotkey to act for. Requires the hotkey to have authorized the signing hotkey as its weight delegate on this netuid and mechanism; normal transaction fees are paid by the delegate. |
| `--raw-u16` `--no-raw-u16` | bool | Preserve exact u16 integer ratios on Null subnets; no scaling or clipping. [default: no-raw-u16] |

### `siltcli tx stake-alpha`

Stake free alpha to a validator hotkey on the same subnet.

Moves alpha the coldkey already holds as free alpha onto `hotkey` so it earns dividends. No SILT changes hands and no trade happens. Pass `all` to stake every free alpha on the subnet. Fails with `NotEnoughFreeAlpha` when the coldkey holds less free alpha than asked.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet the stake lives on. (required) |
| `--amount-alpha,--amount` | str | Free alpha to stake, or `all`. Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--hotkey` | str | Validator hotkey to stake to. Defaults to the wallet's own hotkey. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli tx swap-coldkey-announced`

Notice: executing a coldkey swap is temporarily unavailable. The command fails for every account until an upgrade fixes it. Your balance and stake stay where they are. If you already announced a swap, wait for the upgrade, then run this command. Until then this account can sign only swap calls; if you'd rather not wait, you can clear the announcement about 6 days after you made it.

Execute a previously announced coldkey swap (after the delay has passed).

Step two of the two-step migration: confirms the new coldkey and moves the signing coldkey's balance, stake and subnet ownership to it (merging with any assets already on the destination). NOT moved: the staking bond, nominations, a chain-validator role, and open order-book offers and their deposits; they stay with the old coldkey. Irreversible once included. The revealed key must hash to exactly what `announce_coldkey_swap` committed to, and the call fails if the announcement delay has not elapsed, no announcement exists, or the swap is frozen by a dispute. After it succeeds, the old coldkey still holds whatever did not move (see above); everything that moved signs with the new coldkey.

Cost: the fee in SILT.

| Option | Type | What it does |
| --- | --- | --- |
| `--new-coldkey` | str | Coldkey receiving the balance, stake and subnets; must match the previously announced hash exactly. Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name (uses its coldkey). (required) |
| `--leave-behind-bond-and-offers` `--no-leave-behind-bond-and-offers` | bool | Swap even though a staking bond or open order-book offers (or ones that couldn't be read) stay on the OLD coldkey. After the announcement the old key can't unbond or cancel them. --yes alone never implies this. [default: no-leave-behind-bond-and-offers] |

### `siltcli tx swap-hotkey`

Swap a hotkey for a new one (all subnets, or one netuid).

Re-keys the neuron identity: the old hotkey's registrations, stake, and history move to `new_hotkey_ss58`, either everywhere (`netuid` omitted) or on a single subnet. The all-subnets swap recycles 0.1 SILT from the coldkey; the per-subnet swap recycles 0.001 SILT. Both respect a one-day (28,800 blocks on mainnet) per-(subnet, coldkey) cooldown — the all-subnets swap checks and records it on every subnet the old hotkey participates in. The old hotkey stops earning immediately, so update running miners/validators to sign with the new key at the same time. The new hotkey must not already be registered where the swap applies, so plan the change rather than iterating. This wraps the legacy `swap_hotkey` extrinsic, deprecated on chain in favor of `swap_hotkey_v2`; behavior is identical to `swap_hotkey_v2` with `keep_stake=false` (stake moves to the new hotkey). This rotates a leaked hotkey without touching the coldkey; a compromised coldkey needs a coldkey swap instead.

| Option | Type | What it does |
| --- | --- | --- |
| `--new-hotkey` | str | Replacement hotkey that takes over the old hotkey's registrations and stake. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). (required) |
| `--hotkey` | str | Hotkey being replaced; defaults to the wallet's hotkey. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--netuid` | int | Limit the swap to this subnet; omit to swap across all subnets. |

### `siltcli tx transfer-alpha`

Send free alpha to another coldkey on the same subnet.

Irreversible: the destination coldkey owns the alpha afterwards. Only free alpha moves; unstake first (`unstake_alpha`) to send staked alpha, or use `transfer_stake` to hand over a staked position as is.

| Option | Type | What it does |
| --- | --- | --- |
| `--dest-coldkey,--dest` | str | Coldkey that receives the alpha. Destination account (a coldkey, not a hotkey): Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name. Omit this flag on a terminal to pick from the address book. (required) |
| `--netuid` | int | Subnet the stake lives on. (required) |
| `--amount-alpha,--amount` | str | Free alpha to send, or `all`. Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli tx transfer-stake`

Transfer stake ownership to another coldkey.

Hands the position itself to the destination coldkey: after this call that coldkey — not you — controls and can unstake those funds, so this is a transfer of value and is irreversible. Double-check the destination address. The stake stays on the same hotkey by default; pass a destination hotkey to re-delegate it in the same call (dispatched as `transfer_stake_and_hotkey`).

Conviction locks: a lock is a coldkey-wide floor (stake hotkey and lock hotkey may differ). Amounts at or below free (unlocked) alpha transfer without moving the lock. Amounts above free pull locked mass with the stake — that locked portion must land on the **receiver's** existing lock hotkey or the call fails with `LockHotkeyMismatch`. Fix: keep `hotkey_ss58` as the hotkey that holds the stake and set `dest_hotkey_ss58` to the receiver's lock hotkey (see `siltcli stake list` / `siltcli conviction show`). Pulling from the lock hotkey when the stake still sits elsewhere fails with `NotEnoughStakeToWithdraw`. See the conviction guide's "Transferring locked stake" section.

Silt: the stake stays on the same subnet. Moving value to another subnet is a trade and goes through the order book. Fails with `TransferDisallowed` when the subnet owner has disabled stake transfers on the origin or destination subnet. A spend-cap policy treats this as an unbounded spend and blocks it until the cap is raised. Use `move_stake` to re-delegate without changing owners. Pass `all` to hand over the entire origin position; on chain (spec 469+) `alpha_amount = u64::MAX` means the same and is resolved against the live position at execution, so a figure copied from a `StakeAdded` event — which can read one rao above the position — is not needed. A call that fails is charged the work it did, not its declared weight.

| Option | Type | What it does |
| --- | --- | --- |
| `--dest-coldkey,--dest` | str | Coldkey that becomes the new owner of the stake. Destination account (a coldkey, not a hotkey): Silt address, address-book or proxy-book name, saved multisig name, or a local wallet name. Omit this flag on a terminal to pick from the address book. (required) |
| `--hotkey` | str | Hotkey the stake is held on (the validator backing the position). Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--netuid` | int | Subnet the stake lives on. (required) |
| `--amount-alpha,--amount` | str | How much of the position to hand over, or `all`. Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--dest-hotkey` | str | Hotkey the stake lands on. Defaults to the origin hotkey. Required when the transfer moves locked alpha and the receiver already locks to a different hotkey — pass their lock hotkey (see `siltcli stake list` / `siltcli conviction show`). Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli tx unstake-alpha`

Unstake alpha from a hotkey into free alpha, instantly.

The alpha stays yours on the same subnet; it just stops earning dividends. Nothing is sold: to turn alpha into SILT, sell it on the order book (`siltcli market sell` or `siltcli stake remove`). There is no cooldown. Conviction locks and the minimum-stake rule still apply.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet the stake lives on. (required) |
| `--amount-alpha,--amount` | str | Staked alpha to unstake, or `all`. Amount in the subnet's alpha (the origin subnet for cross-subnet moves; SILT if that netuid is 0). Pass `all` for the entire available amount. (required) |
| `--hotkey` | str | Hotkey the stake is held on (the validator backing the position). Defaults to the wallet's own hotkey. Silt address, address-book or proxy-book name, or a local hotkey name (HOTKEY or WALLET/HOTKEY). Defaults to your wallet's hotkey. |
| `--all` | bool | Use the entire available amount (same as passing `all` to the amount option). The concrete value is read from chain state at build time, so you do not guess fees. |

### `siltcli tx set-subnet-identity`

Publish identity metadata for a subnet (signer must be the subnet owner).

Stores the subnet's public profile — name, links, contact, logo — so explorers and participants can identify it. Owner-only: the signing coldkey must own the subnet. Everything submitted is public and permanent history on chain. Calling again overwrites the whole record (empty fields clear their previous values); the chain enforces length limits on each field. Purely cosmetic — for the token ticker use `update_symbol`, and for economics use `set_hyperparameter`.

Requires: the subnet's owner coldkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet the identity is for; the signer must be its owner. (required) |
| `--subnet-name` | str | Display name shown for the subnet. (required) |
| `--github-repo` | str | GitHub repository URL for the subnet's code. |
| `--subnet-contact` | str | Contact address for the subnet operators. |
| `--subnet-url` | str | Website for the subnet. |
| `--discord` | str | Discord handle or server invite. |
| `--description` | str | Short free-text description of what the subnet does. |
| `--logo-url` | str | Logo image URL for the subnet. |
| `--additional` | str | Any extra free-text information to publish. |

### `siltcli tx start-call`

Activate a subnet (alpha trading, epochs) as its owner.

Flips a freshly registered subnet from inactive to active: its alpha can be traded on the order book and alpha emission into the subnet's epochs begins. Owner-only, callable once per subnet, and only after the chain's minimum delay since registration (`siltcli hparams check-start` shows when) — calling too early fails. Until this is called the subnet earns nothing, so run it as soon as the delay allows.

Cost: the transaction fee in SILT. Can't be undone: a started subnet stays started (subnets are permanent).

Requires: the subnet's owner coldkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet to activate; the signer must be its owner. (required) |

### `siltcli tx update-symbol`

Update a subnet's symbol (from the chain's fixed catalog).

Cosmetic call for the subnet owner (or root): changes the short ticker shown for the subnet's alpha token in wallets, explorers, and CLIs. Symbols are not arbitrary strings — the chain keeps a fixed catalog of roughly 439 predefined symbols, and anything outside it is rejected with `SymbolDoesNotExist`. A symbol already taken by another subnet is rejected with `SymbolAlreadyInUse`. No economic effect — balances, stake, and emissions are untouched.

Requires: the subnet's owner coldkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose symbol to change; the signer must be its owner. (required) |
| `--symbol` | str | New token symbol; must be one of the chain's predefined symbols and not in use by another subnet. (required) |

### `siltcli tx batch`

Execute several intents atomically in one extrinsic (all-or-nothing).

Wraps the child calls in `Utility.batch_all`: they run in order and if any one fails the whole extrinsic reverts, so there is never a partially-applied result. Use it for multi-step operations that must land together (e.g. move funds then act on them) instead of submitting the steps separately and risking a half-done state. All children must share one signer — an extrinsic has a single signature — and batches cannot contain other batches. Spend limits and policy checks aggregate across every child, and the transaction plan lists each child's effects.

| Option | Type | What it does |
| --- | --- | --- |
| `--intents` | str | The calls to execute, in order, as a JSON list of objects {"op": <intent name>, ...args}. At least one; all must share a signer; batches cannot nest. (required) |

## `siltcli call`

Submit any raw chain call (escape hatch; use `tx` for wrapped intents).

Reaches every Pallet.function the chain exposes, including ones no intent wraps; the call can be wrapped in Sudo.sudo or Proxy.proxy, or dispatched through a multisig. Prefer `tx` for day-to-day operations: intents preview effects and validate arguments, while `call` submits exactly what you pass.

Example: siltcli call System.set_code --args-file runtime.json --sudo --yes

To pin a multisig approval, first compute the call hash yourself, offline: siltcli call hash System.set_code --args-file runtime.json --sudo --spec 510 (`--dry-run` also prints the composed hash, for comparison only).

| Option | Type | What it does |
| --- | --- | --- |
| `--args` | str | Call parameters as a JSON object, e.g. '{"code": "0x.."}'. |
| `--args-file` | str | Read the JSON parameters from a file (for large payloads). |
| `--sudo` | bool | Wrap the call in Sudo.sudo (the signing key must be sudo). |
| `--multisig` | str | Named multisig wallet (see `siltcli multisig list`). |
| `--multisig-account-mode` | str | Account derivation: legacy or safe; must match the existing group. |
| `--multisig-threshold` | int | Dispatch via a multisig: approvals needed before the call executes. |
| `--signatories` | str | Full signer set: wallet names, address-book names, or Silt addresses (comma/space-separated; include yourself). |
| `--other-signatories` | str | Other signers only: wallet names, address-book names, or Silt addresses (comma/space-separated); your -w wallet coldkey is added. |
| `--expected-call-hash` | str | Refuse to sign unless the composed call matches this reviewed hash. Required (with --expected-spec-version) on every approval of a threshold-2-or-more multisig. |
| `--expected-spec-version` | int range | [0<=x<=4294967295]  Refuse to sign unless the chain runs this spec version at signing. Required (with --expected-call-hash) on every approval of a threshold-2-or-more multisig. |
| `--multisig-operation` | str | Pin one clear approval to open or to HEIGHT:INDEX. |
| `--era-period` | int range | [256<=x<=1024]      Blocks the signature stays valid: 256 to 1,024 (default 512, about 25 minutes). Raise it when a co-signer or offline signer needs longer. |
| `--immortal` | bool | Sign with no era (era 00): valid until your nonce moves, so it can be submitted much later. Only on purpose. |
| `--signer,--key` | str | Which key signs the raw call: 'coldkey' or 'hotkey'. Also accepts a signing backend (vault, ledger, extension) because this command owns --signer; the tx-global --signer is not added. [default: coldkey] |

## `siltcli tools`

Print the machine-readable operation catalog (JSON) for agents.

| Option | Type | What it does |
| --- | --- | --- |

## `siltcli explain`

Long-form explanation of an error code (like `rustc --explain`).

| Argument | Type | What it does |
| --- | --- | --- |
| `code` | str | Error code from a diagnostic (e.g. insufficient_balance) or an exact chain error name (e.g. SettingWeightsTooFast). With --chain: a pallet filter. |

| Option | Type | What it does |
| --- | --- | --- |
| `--chain` | bool | List every chain error with its code and description. |

## `siltcli config`

Read and write persistent CLI config.

### `siltcli config set`

Set a persistent default, e.g. `siltcli config set network test`.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli config get`

Show one stored value, or the entire config.

| Argument | Type | What it does |
| --- | --- | --- |
| `key` | str | Key to read; omit to show the whole config. |

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli config unset`

Remove a stored value.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli config clear`

Clear all stored config values.

Removes every key from the config file. Subsequent commands fall back to environment variables and built-in defaults.

| Option | Type | What it does |
| --- | --- | --- |

### `siltcli config path`

Print the config file path.

| Option | Type | What it does |
| --- | --- | --- |

## `siltcli misc`

Helpers and less-used command groups.

### `siltcli misc convert`

Convert between a display amount and rao (SILT when netuid is 0, else subnet alpha).

Exact both ways: 1 SILT = 1,000,000,000 rao. A fractional rao, or a display amount with more than 9 decimal places, is refused rather than rounded. JSON carries the exact values as strings (`rao`, `amount_exact`).

| Option | Type | What it does |
| --- | --- | --- |
| `--rao` | bool | Treat the amount as rao and output the display amount. |
| `--netuid` | int | Denomination subnet: 0 = SILT (default), else that subnet's alpha token. [default: 0] |

### `siltcli misc latency`

Measure websocket connection latency to the -n network (or --all).

| Option | Type | What it does |
| --- | --- | --- |
| `--networks` | str | Comma-separated network names to test (default: the -n network only). |
| `--all` | bool | Test every named network siltcli knows, not just -n. |

### `siltcli misc weights`

Validator weight commands.

#### `siltcli misc weights set`

Set validator weights (auto-selects plaintext or commit-reveal).

Signed by the hotkey, which must be registered on the subnet. Weights are conformed to the subnet's hyperparameters, and the submission path (plaintext or timelocked commit) follows the subnet's on-chain configuration; registration and rate limits are checked before signing.

Example: siltcli misc weights set --netuid 1 --uids 0,1,2 --weights 0.5,0.3,0.2

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose miners the weights score. *(required)* |
| `--uids` | str | Comma-separated miner UIDs, parallel to --weights. |
| `--weights` | str | Comma-separated relative weights, parallel to --uids. Clipped to the subnet's max-weight limit, normalized, and quantized before submission. |
| `--raw-u16` | bool | Preserve exact integer weights (Null consensus only). |
| `--weights-file` | path | JSON object mapping UID to weight; supports full Null rows (2,500 UIDs with one mechanism, 2500 // mechanism count with more). |
| `--mechid` | int | Mechanism index within the subnet. 0 is the default (and for most subnets the only) mechanism. [default: 0] |
| `--version-key` | int | Weights version key checked against the subnet's required version. Leave 0 unless the subnet owner requires a specific value. [default: 0] |
| `--for-hotkey` | str | Validator hotkey to act for. Requires the hotkey to have authorized the signing hotkey as its weight delegate on this netuid and mechanism; normal transaction fees are paid by the delegate. |

#### `siltcli misc weights commit`

Commit timelock-encrypted weights (forces the commit-reveal path).

Unlike `weights set`, this always submits a timelocked commit even if the subnet runs plaintext weights. The chain auto-reveals the commit at the drand reveal round; no manual reveal is needed.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose miners the weights score. *(required)* |
| `--uids` | str | Comma-separated miner UIDs, parallel to --weights. |
| `--weights` | str | Comma-separated relative weights, parallel to --uids. |
| `--raw-u16` | bool | Preserve exact integer weights (Null consensus only). |
| `--weights-file` | path | JSON object mapping UID to weight; supports full Null rows (2,500 UIDs with one mechanism, 2500 // mechanism count with more). |
| `--mechid` | int | Mechanism index within the subnet. 0 is the default (and for most subnets the only) mechanism. [default: 0] |
| `--version-key` | int | Weights version key checked against the subnet's required version. Leave 0 unless the subnet owner requires a specific value. [default: 0] |
| `--for-hotkey` | str | Validator hotkey to act for. Requires the hotkey to have authorized the signing hotkey as its weight delegate on this netuid and mechanism; normal transaction fees are paid by the delegate. |

#### `siltcli misc weights reveal`

Reveal previously committed weights.

Legacy salt-based commit-reveal: the uids, weights, salt, and version key must reproduce the earlier commit exactly or the reveal fails. Timelocked commits made by `weights set`/`weights commit` reveal automatically and do not need this command.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose miners the weights score. *(required)* |
| `--uids` | str | Comma-separated miner UIDs, exactly as committed. *(required)* |
| `--weights` | str | Comma-separated weights, exactly as committed. *(required)* |
| `--salt` | str | Comma-separated salt values used at commit time. *(required)* |
| `--version-key` | int | Version key used when the commit was made. [default: 0] |
| `--mechid` | int | Mechanism index within the subnet. 0 is the default (and for most subnets the only) mechanism. [default: 0] |
| `--for-hotkey` | str | Validator hotkey to act for. Requires the hotkey to have authorized the signing hotkey as its weight delegate on this netuid and mechanism; normal transaction fees are paid by the delegate. |

#### `siltcli misc weights hash`

Commit an explicit legacy weight hash (timelock users need only `commit`).

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose miners the weights score. *(required)* |
| `--hash` | str | Legacy weight commit hash (0x-prefixed H256). *(required)* |
| `--mechid` | int | Mechanism index within the subnet. 0 is the default (and for most subnets the only) mechanism. [default: 0] |
| `--for-hotkey` | str | Validator hotkey to act for. Requires the hotkey to have authorized the signing hotkey as its weight delegate on this netuid and mechanism; normal transaction fees are paid by the delegate. |

#### `siltcli misc weights delegate`

Authorize a hotkey to submit weights for one validator mechanism.

#### `siltcli misc weights delegate set`

Authorize a weight delegate for the signing hotkey on one mechanism.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet containing the signing validator hotkey. *(required)* |
| `--delegate` | str | Account authorized to submit weights for this hotkey. *(required)* |
| `--mechid` | int | Mechanism on which to authorize the delegate. [default: 0] |

#### `siltcli misc weights delegate revoke`

Revoke the signing hotkey's weight delegate on one mechanism.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet containing the signing validator hotkey. *(required)* |
| `--mechid` | int | Mechanism whose delegate to revoke. [default: 0] |

#### `siltcli misc weights delegate show`

Show the weight delegate for a validator hotkey and mechanism.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet containing the validator hotkey. *(required)* |
| `--mechid` | int | Mechanism whose delegate to inspect. [default: 0] |
| `--hotkey` | str | Validator hotkey; defaults to the configured wallet hotkey. |

### `siltcli misc axon`

Axon serving commands.

#### `siltcli misc axon set`

Publish an axon endpoint for the wallet hotkey.

This records connection info as chain data only; it does not start a server. Signed by the hotkey, which must be registered on the subnet.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet on which to publish the endpoint. *(required)* |
| `--ip` | str | Public IPv4 or IPv6 address of the endpoint, in standard dotted or colon notation. *(required)* |
| `--port` | int | TCP port the endpoint listens on. *(required)* |
| `--tls` | bool | Also publish a TLS certificate for inter-neuron TLS. |
| `--certificate` | str | Neuron certificate as 0x-prefixed hex: 1 algorithm byte followed by up to 64 bytes of public key. Not an X.509 certificate; other formats fail to decode on chain. |

#### `siltcli misc axon reset`

Reset (stop serving) the wallet hotkey's axon on a subnet.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose published axon endpoint to clear. *(required)* |

### `siltcli misc timelock`

Timelock encryption: seal data anyone can open at a set future time.

#### `siltcli misc timelock encrypt`

Seal text or a file until a future moment; prints the ciphertext hex.

The reveal round is embedded in the ciphertext, so the hex is all anyone needs to decrypt later -- no key, no metadata, no account.

| Argument | Type | What it does |
| --- | --- | --- |
| `data` | str | Text to seal, or a path to a file whose contents to seal. |

| Option | Type | What it does |
| --- | --- | --- |
| `--in` | str | Duration until the reveal: '30s', '15m', '1h30m', '2d', or plain seconds. |
| `--at` | str | Absolute reveal moment, ISO-8601: '2026-07-08T12:00Z' (no offset = UTC). |
| `--round` | int | Explicit drand quicknet round number to encrypt to. |
| `--file` | str | Read the payload from this file instead of the argument. |
| `--out` | str | Write raw ciphertext bytes here instead of printing hex. |

#### `siltcli misc timelock decrypt`

Open a timelocked ciphertext once its reveal moment has passed.

| Argument | Type | What it does |
| --- | --- | --- |
| `data` | str | Ciphertext hex (from encrypt), or a path to a ciphertext file. |

| Option | Type | What it does |
| --- | --- | --- |
| `--file` | str | Read the ciphertext from this file (raw bytes or hex). |
| `--wait` | bool | Sleep until the reveal moment instead of failing early. |
| `--timeout` | float | Give up after this many seconds (with --wait). |
| `--out` | str | Write the decrypted bytes here instead of printing. |

#### `siltcli misc timelock show`

Show when a ciphertext unlocks, without decrypting it.

| Argument | Type | What it does |
| --- | --- | --- |
| `data` | str | Ciphertext hex (from encrypt), or a path to a ciphertext file. |

| Option | Type | What it does |
| --- | --- | --- |
| `--file` | str | Read the ciphertext from this file (raw bytes or hex). |

### `siltcli misc commitments`

Publish independent channel commitments.

#### `siltcli misc commitments commit`

Publish a channel commitment signed and paid for by the coldkey.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet containing the target hotkey. *(required)* |
| `--data` | str | UTF-8 text, hex with --hex, or empty text to clear. *(required)* |
| `--mechid` | int | Mechanism whose channel to publish on. [default: 0] |
| `--channel` | int | Independent channel index (0..255). [default: 0] |
| `--hotkey` | str | Hotkey publishing the commitment; defaults to the wallet hotkey. |
| `--max-burn` | str | Maximum current SILT burn accepted (exact decimal). [default: 0] |
| `--hex` | bool | Interpret --data as hexadecimal instead of UTF-8. |
| `--reveal-round` | int | Future drand round for a timelocked commitment. |

#### `siltcli misc commitments price`

Show the live decayed burn price and stored channel configuration.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet whose commitment channel to inspect. *(required)* |
| `--mechid` | int | Mechanism whose channel to inspect. [default: 0] |
| `--channel` | int | Independent channel index (0..255). [default: 0] |

#### `siltcli misc commitments show`

Show a hotkey's independent channel commitment.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet containing the target hotkey. *(required)* |
| `--hotkey` | str | Hotkey whose commitment to show; defaults to the wallet hotkey. |
| `--mechid` | int | Mechanism whose channel to inspect. [default: 0] |
| `--channel` | int | Independent channel index (0..255). [default: 0] |

#### `siltcli misc commitments burn-config`

Set one owner-controlled commitment burn parameter.

| Option | Type | What it does |
| --- | --- | --- |
| `--netuid` | int | Subnet owned by the signing coldkey. *(required)* |
| `--name` | str | Burn parameter: enabled, min_burn, max_burn, half_life, or increase_mult. *(required)* |
| `--value` | str | Enabled flag, SILT min/max, half-life in blocks, or decimal in 1..3. *(required)* |
| `--mechid` | int | Mechanism whose channel to configure. [default: 0] |
| `--channel` | int | Independent channel index (0..255). [default: 0] |

### `siltcli misc extension`

Browser extension signing (auto-started by --signer extension).

#### `siltcli misc extension bridge`

Run the bridge in the foreground (usually not needed; use --signer extension).

| Option | Type | What it does |
| --- | --- | --- |
| `--host` | str | Bridge bind address. [default: 127.0.0.1] |
| `--port` | int | Bridge listen port. [default: 39295] |
| `--no-open` | bool | Do not open the bridge page. |

#### `siltcli misc extension stop`

Stop the background extension bridge daemon.

| Option | Type | What it does |
| --- | --- | --- |

#### `siltcli misc extension accounts`

List accounts exposed by connected browser extensions.

Starts the local bridge if it is not already running and may open the bridge page in your browser so the extension can connect.

| Option | Type | What it does |
| --- | --- | --- |
| `--host` | str | Bridge bind address, used if the bridge is started. [default: 127.0.0.1] |
| `--port` | int | Bridge listen port, used if the bridge is started. [default: 39295] |

### `siltcli misc upgrade`

Not available in siltcli: these commands only handle Bittensor's CI deployment pattern (sudo_unchecked_weight through a SudoUncheckedSetCode proxy), which is not part of Silt. Silt's stewards upgrade with a 2-of-3 Multisig.as_multi_safe(Sudo.sudo(System.set_code)). Every upgrade command stops before signing.

#### `siltcli misc upgrade pending`

List pending runtime-upgrade proposals, discovered from chain state.

Walks sudo.key() -> its SudoUncheckedSetCode proxy -> pending multisig operations, then matches each against the repo's release manifests to show the spec version, source commit, both approval layers, and the exact sign command.

Not available in siltcli: stops before reading anything.

| Option | Type | What it does |
| --- | --- | --- |
| `--repo` | str | GitHub repo (OWNER/REPO) whose releases carry the upgrade manifests. No default; without it only chain state is shown. |

#### `siltcli misc upgrade check`

Verify a proposed runtime upgrade end to end without signing anything.

Checks that the call data is exactly proxy.proxy(sudo_key, None, sudoUncheckedWeight(setCode(wasm), <pinned weight>)), that re-encoding it against live chain metadata reproduces it byte-for-byte, that the embedded runtime matches the wasm and srtool digest, that the proxied account is the chain's sudo key, and that a pending on-chain proposal carries its exact call hash.

Not available in siltcli: stops before reading anything.

Example: siltcli misc upgrade check --url https://github.com/OWNER/REPO/releases/tag/TAG --wasm ./my-srtool-build.wasm

| Option | Type | What it does |
| --- | --- | --- |
| `--url` | str | Proposal release page (https://github.com/O/R/releases/tag/TAG or O/R@TAG). |
| `--hex-url` | str | URL of the raw call-data hex (proxy_proxy_blob.hex). |
| `--hex-file` | str | Local path to the call-data hex file. |
| `--wasm` | str | Runtime wasm you built yourself (srtool); pins the call data to your build. |

#### `siltcli misc upgrade sign`

Verify a proposed runtime upgrade, then submit your multisig approval.

Runs every `upgrade check` verification first and refuses to sign on any mismatch. Your position is read from chain state: if the sudo multisig has not acted yet you open the operation (first approval), if it is underway you approve, and if yours is the final approval the upgrade executes in the same extrinsic.

Not available in siltcli: stops before anything is signed.

Example: siltcli misc upgrade sign --url https://github.com/OWNER/REPO/releases/tag/TAG --wasm ./my-srtool-build.wasm -w steward-a

| Option | Type | What it does |
| --- | --- | --- |
| `--url` | str | Proposal release page (https://github.com/O/R/releases/tag/TAG or O/R@TAG). |
| `--hex-url` | str | URL of the raw call-data hex (proxy_proxy_blob.hex). |
| `--hex-file` | str | Local path to the call-data hex file. |
| `--wasm` | str | REQUIRED: the runtime wasm you built yourself (srtool). The call data must embed exactly this runtime, and its spec version is read from it. |
| `--multisig` | str | Saved sudo-multisig name (see `siltcli multisig list`). |
| `--multisig-account-mode` | str | Sudo group derivation: legacy or safe. |
| `--multisig-threshold` | int | Sudo multisig threshold (with --signatories). |
| `--signatories` | str | Full sudo signer set: Silt addresses, address-book names, or wallet names. |
| `--other-signatories` | str | Other sudo signers only; your -w wallet coldkey is added. |

