# Archive: siltcli for Silt v1

> **Archive.** This is the founding command-line tool for the v1 chain. A command-line tool for Silt v2, with staking commands, is being built. New users: see [Stake on day one](stake-day-1.md). [All archived v1 pages](archive-v1.md)

> **Founding practice software.** This guide uses the founding practice software; it will be rewritten for Silt Wallet and siltcli before launch. Features marked *founding software only* are not in Silt v2 at launch. In Silt v2, every network fee is paid in SILT.

Use the released CLI to create an account, check your balance and mining rewards, and send SILT on mainnet. On a local practice network, it also covers subnets, alpha staking and trading. Silt v2 will bring an updated CLI with staking and nomination commands (being built). [The plan](roadmap.md) · [Browser wallet](browser-wallet.md)

## Install and create an account

On an Apple Silicon Mac, choose the newest published Mac CLI version, including release candidates. Download its wheel, `release.json`, `release.sig` and `release-public.pem` into a new, empty directory. Compare the release-key fingerprint with an independently trusted copy and run that release’s **Verify the Mac download** check with Node.js 26.5 or later. Continue when it prints `Verified` for your wheel. [Mac CLI releases for Apple Silicon](https://github.com/project-silt/silt/releases?q=siltcli)

On Linux (x86-64 or ARM64), use siltcli 1.0.0rc5 or later, which includes Linux wheels. The mining guide has a tested script that picks the right wheel, verifies it with OpenSSL and installs it. [Download, verify and install siltcli on Linux](join.md#install-siltcli-optional)

From that directory, use Python 3.9 or later to install the verified wheel and activate its environment for this terminal.

```sh
python3 -m venv silt-env
source silt-env/bin/activate
python -m pip install --no-index --no-deps ./project_silt_cli-*-py3-none-macosx_*_arm64.whl
```

The wheel includes the native wallet tools. Mining and validating also require the separate `silt-sdk-node` executable. If you use a verified source checkout, run the examples with `./siltcli` from the repository root and put `silt-wallet` and `silt-custody` on your path. [Node setup](join.md) · [CLI packaging and source setup](../packages/silt-cli/README.md)

```sh
siltcli wallet
siltcli --account miner wallet create
siltcli --account miner wallet show
siltcli --account miner wallet verify-backup
```

`siltcli wallet` shows the selected account, wallet directory and local Silt addresses offline. Use `siltcli wallet --help` to see the actions or `siltcli wallet --json` to get the list as JSON. The default wallet home is `~/.siltcli`. An existing operator wallet at `~/silt-mainnet/keys` is used when `~/.siltcli` is absent. Override the path with `--wallet-path` or `SILTCLI_HOME`. Client options work before or after an action, so `siltcli wallet show --account miner --home PATH` reads the same account as `siltcli --home PATH --account miner wallet show`.

Choose a password at the hidden prompt when you create the account. Save the account directory, including its encrypted key and public account file, in an offline backup. Test that a restored copy opens with the password and gives the same full address. `miner` is a local account name. On Silt the account uses ML-DSA-65, including for people coming from Bittensor.

## Use guided commands

Run a specific action in a terminal and leave out details you want the CLI to ask for. It uses the same argument rules as the scripted form and asks whether to use a ticker or a numeric subnet ID where both are accepted.

```sh
siltcli wallet transfer
siltcli subnet buy-stake
siltcli subnet prepare-reveal
siltcli mine
```

Transactions show a fee preview before signing. File, wallet, and node operations show what they are about to change or start. At a confirmation, Enter cancels. Read-only commands run once they have the inputs they need. For a shell script, supply the arguments explicitly. `--json` skips guided prompts, and `--yes` skips interactive confirmation. Transaction commands that support `--dry-run` stop after the quote. A long-running job can involve several transactions with fees that depend on the chain state when each one runs.

## Check a balance or send SILT

```sh
siltcli wallet balance
siltcli wallet transfer
siltcli wallet transfer --dest ADDRESS --amount 1 --dry-run
siltcli wallet transfer --dest ADDRESS --amount 1
```

These commands default to Silt mainnet and the local `operator` wallet. Use `--wallet NAME` or `-w NAME` to choose another wallet. The destination can be a full Silt address (starting with `5`) or a local wallet name. Only send to Silt addresses: SILT sent to a Bittensor, Polkadot or exchange address is lost for good. siltcli will require `--expect-new-address <5…>` (the same address) to send to an address that Silt has never seen, even with `--yes` (being built). The confirmation lists the network, both addresses, the fee and the total debit before unlocking the sender. Use `--dry-run` to see the quote without unlocking and `--yes` for an explicitly approved scripted transfer. For a custom chain, supply its RPC and verified genesis. On macOS, use a Python build with TLS 1.3 support to reach the public mainnet RPC.

When you run `siltcli wallet transfer` from a terminal, it asks for the destination, amount, and wallet if those details are missing. Press Enter to accept the displayed wallet. Review the transaction and answer `y` to submit. Press Enter at the confirmation to cancel.

## Save your defaults

```sh
siltcli config set wallet operator
siltcli config set network mainnet
siltcli config get
```

You can also save `wallet-path`. Use `config unset KEY` to remove a saved value. Command flags and environment settings take priority over saved defaults. The Docker launchers use their own wallet and network.

To reuse a destination, save it as a name and review the resolved address before authorizing a payment.

```sh
siltcli addresses add secondary ADDRESS
siltcli wallet transfer --dest secondary --amount 1
```

## Review staking and alpha transactions

The `stake` commands below nominate SILT to a chain validator, which is *founding software only*. The `subnet` commands stake alpha, which Silt v2 keeps.

```sh
siltcli stake list
siltcli stake add
siltcli stake add --amount 1 --validator ADDRESS --dry-run
siltcli stake remove --amount 1
siltcli subnet list
siltcli subnet stake TICKER VALIDATOR 1 --dry-run
```

Grouped staking actions share the transfer confirmation flow. They show the validator, amount and fee where applicable. Use `--yes` in scripts that already approved the transaction. The existing top-level staking commands remain available for automation. Subnet transfers, alpha staking, stake moves, and combined market and stake operations show a review in a terminal and support `--dry-run` and `--yes`. Long-running node, grading, and relay commands keep their task-specific workflows.

## Connect to the right network

Wallet payments, grouped staking, status, and common subnet and market commands use mainnet by default. To connect to another chain, set `SILT_RPC` to your node's endpoint and `SILT_GENESIS` to the block-zero hash in the authenticated release. Check the whole hash. The address prefix and the name shown by an RPC server can be the same on two different networks.

```sh
siltcli --account miner status
```

During mining, the best height increases while the finalized height stays at zero. The CLI labels these observations as provisional. After block 400,000, check the finalized height instead.

## Mine and check rewards

To mine on mainnet, use the v47 launcher. It is the tested path, and it runs on Linux x86-64 and ARM64 or under Docker. [Mine SILT step by step](join.md)

The CLI can show what you have earned. Run `siltcli status --address YOUR_PUBLIC_ADDRESS` to see your free balance, your total pending mining rewards, and the amount and block of your next unlock. Add `--json` to list every pending reward and its unlock height. Each reward moves into your free balance automatically 100 blocks after the block that earned it.

## Chain validators and staking SILT

Mainnet doesn't accept new chain validators or SILT nominations. In v47, joining the validator set is closed at the handoff, and bonding doesn't add a vote. Silt v2 uses **nominated proof of stake**: chain validators bond SILT, anyone can nominate them, and new SILT is shared by stake. Don't use `siltcli participate` on the current chain. Staking commands for Silt v2 are being built. [Silt v2 consensus](silt-consensus.md) · [The plan](roadmap.md)

The CLI's `bond`, `election`, `nominate`, `validators` and `unstake` commands, and `stake add --validator`, belong to the founding software's NPoS elections (*founding software only*). They work only on local practice networks running that software. Silt has its own elections and nominations, but this old tool can't use them.

## Hold or stake alpha

Subnet registration opens on mainnet with Silt v2. Until then, try these commands on a local practice network. On the founding software, registration opens after the practice chain's first finalized block. Each subnet has a numeric ID, a ticker and its own alpha balances. If you created a practice subnet with the example ticker GAMMA, the following commands read your free balance, list subnet validators and inspect your position. Staking and unstaking require signatures.

```sh
siltcli --account backer subnet balance GAMMA
siltcli subnet validators GAMMA
siltcli --account backer subnet stake GAMMA "$SUBNET_VALIDATOR" 1
siltcli --account backer subnet position GAMMA "$SUBNET_VALIDATOR"
siltcli --account backer subnet unstake GAMMA "$SUBNET_VALIDATOR" all
siltcli --account backer subnet balance GAMMA
```

Redemption returns the same alpha to your free balance, including when the order book is empty. The transaction still pays its network fee in SILT, so keep a little SILT in the account. See the [Alpha Market](alpha-markets.md) for prices and fees, and the [subnet migration guide](bittensor-pilot.md) for a complete worked example.

To start your own local network, use the [personal Docker guide](../packages/silt-testnet/PERSONAL-LOCALNET.md). Keep practice wallets and chain data in their own directory.
