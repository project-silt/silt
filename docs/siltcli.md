# Use siltcli

Use the released CLI to create a spending account, mine to a receiving address or inspect your balance. It also supports the founding release’s nominated proof-of-stake (NPoS) commands and subnet alpha staking. Permanent SCP registration will require an updated client. [Planned SCP rewards](tokenomics.md#how-votes-and-block-rewards-work) · [Browser wallet](browser-wallet.md)

## Install and create an account

On an Apple Silicon Mac, choose the newest published Mac CLI version, including release candidates. Download its wheel, `release.json`, `release.sig` and `release-public.pem` into a new, empty directory. Compare the release-key fingerprint with an independently trusted copy and run that release’s **Verify the Mac download** check with Node.js 26.5 or later. Continue when it prints `Verified` for your wheel. [Mac CLI releases for Apple Silicon](https://github.com/project-silt/silt/releases?q=siltcli)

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

`siltcli wallet` shows the selected account, wallet directory and local receiving addresses offline. Use `siltcli wallet --help` to see the actions or `siltcli wallet --json` to get the list as JSON. The default wallet home is `~/.siltcli`. An existing operator wallet at `~/silt-mainnet/keys` is used when `~/.siltcli` is absent. Override the path with `--wallet-path` or `SILTCLI_HOME`. Client options work before or after an action, so `siltcli wallet show --account miner --home PATH` reads the same account as `siltcli --home PATH --account miner wallet show`.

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

These commands default to Silt mainnet and the local `operator` wallet. Use `--wallet NAME` or `-w NAME` to choose another wallet. The destination can be a full receiving address or a local wallet name. The confirmation lists the network, both addresses, the fee and the total debit before unlocking the sender. Use `--dry-run` to see the quote without unlocking and `--yes` for an explicitly approved scripted transfer. For a custom chain, supply its RPC and verified genesis. On macOS, use a Python build with TLS 1.3 support to reach the public mainnet RPC.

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

During early mining the best height can increase while finalized height stays at zero. The CLI labels provisional observations. After the handoff, use finalized height and the signing status to check progress.

## Mine during the PoW window

Obtain the shared raw specification and bootnode address from the release. Set `SILT_RAW_SPEC` and `SILT_BOOTNODE` accordingly. Run a node with a persistent data directory. The first operator creates and announces a bootnode using the [launch procedure](launch.md).

```sh
siltcli --account miner mine --chain "$SILT_RAW_SPEC" \
  --base-path "$HOME/silt-node" -- --bootnodes "$SILT_BOOTNODE"
```

The miner tries proofs continuously. A winning block pays 0.25 SILT initially. The reward becomes spendable after the mining maturity set at genesis. The miner needs the public payout address. Spending or bonding those coins requires the encrypted wallet. If you stop the miner, restart with the same specification and data directory. Another miner can continue while yours is offline.

Use `siltcli status --address YOUR_PUBLIC_ADDRESS` on the selected network to see your free balance, your total pending mining rewards, and the amount and block of your next unlock. Add `--json` to see every pending reward and its unlock height. Each reward moves automatically into your free balance at maturity. During PoW these balances follow the current best chain.

## Become a chain validator

These commands register an NPoS candidate on the founding software. The planned SCP system will have its own registration process. In a second terminal, point the CLI at the running node and check `status`. Once you have the minimum **spendable** self-bond plus the fee, set `SELF_BOND` to your amount in SILT.

```sh
siltcli --account miner bond "$SELF_BOND"
siltcli --account miner election
siltcli --account miner status
```

Bonding makes the account a candidate. The first bond from an encrypted account authorizes a separate online session key. The spending key can stay offline while the session key signs. When the funded election appears, compare its height and hash with the other operators. Only after agreeing, set `SILT_ANCHOR` to the full `HEIGHT:0xHASH` value. Stop your mining process cleanly and restart it with the same database:

```sh
siltcli --account miner mine --as-validator --election-anchor "$SILT_ANCHOR" \
  --chain "$SILT_RAW_SPEC" --base-path "$HOME/silt-node" -- --bootnodes "$SILT_BOOTNODE"
```

This runs both jobs during the overlap. The node ends mining when the chain's handoff completes. Check `status` for NPoS, increasing finalized height and a recent signature. The founding NPoS release requires four funded seats to start its transition. With four elected seats, three can finalize. A two-and-two split waits for a quorum. Keep one active process per signing key and retain its database and signing journal together. [Founding-release election procedure](launch.md#bond-compare-the-election-and-switch-to-staking)

## Nominate and unstake SILT

The following commands apply to NPoS. The SCP design pays accounts for running a node and participating in each block. An NPoS nominator needs a funded Silt account and a connected CLI. Read the elected list, choose the validator's **staking address**, and leave enough SILT for the fee. In this example `backer` is an account you have already created and funded. The amounts are in whole SILT.

```sh
siltcli --account backer validators
siltcli --account backer nominate 1 "$VALIDATOR_ADDRESS"
siltcli --account backer stake
siltcli --account backer rewards
siltcli --account backer unstake 1
```

An accepted unstake makes that SILT spendable in the same transaction. New backing may take an election to earn rewards. A validator missing from the rewarded proof earns nothing for that checkpoint, and its nominators keep their principal. A validator removing its own backing uses `unstake AMOUNT --self-bond`. An exit that would leave too little eligible backing can be refused. Wait for another candidate to qualify before retrying.

## Hold or stake alpha

The founding software opens registration after its first finalized NPoS block. These commands can be tried on a practice network that has reached that point. Each subnet has a numeric ID, a ticker and its own alpha balances. If you created a practice subnet with the example ticker GAMMA, the following commands read your free balance, list subnet validators and inspect your position. Staking and unstaking require signatures.

```sh
siltcli --account backer subnet balance GAMMA
siltcli subnet validators GAMMA
siltcli --account backer subnet stake GAMMA "$SUBNET_VALIDATOR" 1
siltcli --account backer subnet position GAMMA "$SUBNET_VALIDATOR"
siltcli --account backer subnet unstake GAMMA "$SUBNET_VALIDATOR" all
siltcli --account backer subnet balance GAMMA
```

Redemption returns the same alpha to your free balance, including when the order book is empty. The transaction still needs a fee source. A fee paid by selling alpha needs funded bids. See the [Alpha Market](alpha-markets.md) for prices, lot sizes and fees, and the [subnet migration guide](bittensor-pilot.md) for a complete worked example.

For a disposable practice network, use the [personal Docker guide](../packages/silt-testnet/PERSONAL-LOCALNET.md). Keep practice wallets and chain data in their own directory.
