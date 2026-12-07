# Use siltcli as a holder, miner or validator

`siltcli` runs the native Silt wallet and node. Each wallet has a name and one public address. Wallets created by this version use quantum-resistant ML-DSA-65 signing and generic Substrate prefix 42.

Bittensor operators create fresh Silt custody and work accounts. Each chain operation on the new network requires an ML-DSA-65 signature. [Bittensor operator walkthrough](SUBTENSOR-COMPAT.md)

## Check private v43 bonded voting

With the private v43 native helper, `siltcli status --address ADDRESS` reports the account’s permanent bond, eligibility for the next block, quorum size and most recent gross vote payment. An account can receive a payment after going offline because its earlier vote earned that reward. To check the same figures independently, run `siltcli --json verify-scp-finality --anchor ANCHOR --height HEIGHT --address ADDRESS` against the private archive. The anchor must come from an independently trusted source. The command checks the header history, voting certificates and an account-state proof. [Private verifier setup](SDK-WALLET.md#bonded-scp-finality-on-private-v43)

## Private SCP v41

Run `siltcli status` against your pinned private node to see its consensus phase. On an activated SCP chain, the native SILT controls work as follows.

| Intent | Command | Effect |
| --- | --- | --- |
| Check attendance enrollment | `siltcli stake list` | Shows your enrollment and any old native position you can recover. |
| Enroll for attendance | `siltcli participate --dry-run` | Previews a permanent 10 SILT bond plus a 0.0001 SILT transaction fee. Run `siltcli participate` to authorize. Earning also requires an eligible signed attendance receipt. The founding quorum authorizes block signers separately. |
| Use part of future attendance earnings to buy a subnet token | `siltcli subnet set-buy-plan SCPT 25 --max-price 3 --max-spend 0.1 --dry-run` | Previews a 25% allocation to SCPT with a price limit and a 0.1 SILT purchase cap. Run without `--dry-run` to opt in. Actual fills require liquidity at the specified limit. |
| Inspect or stop the plan | `siltcli subnet buy-plan`, `siltcli subnet cancel-buy-plan` | Inspect its funding source and reserved SILT. Cancellation refunds the remaining reserve. |

Native nominations, session-key rotation for elections, new validator self-bonds and native auto-restaking close on SCP. Existing NPoS balances on a migrated chain retain their exit path. Old purchase plans can settle funds already reserved. The account owner must authorize a new plan before it can use attendance income. Subnet token staking, validator permits and work grading continue within each subnet. The following mining and NPoS instructions also cover historical networks. [v41 command and runtime inventory](../localnet/parity_catalog/silt41-summary.json)

In the SDK image, use `siltcli` from any directory. In a source checkout, run `./siltcli` from the project root with Python 3.9 or later and the SDK’s `silt-wallet` and `silt-sdk-node` on your path. The checkout launcher also finds locally installed binaries in `.runs/siltcli/bin/`. To build the binaries yourself, use the locked manifests in `substrate/clients/wallet` and `substrate/sdk-node`. [SDK build instructions](../../packages/silt-testnet/SDK-OPERATORS.md)

If an older helper rejects `keygen-encrypted` or a staking query such as `StakePayee`, build the wallet and custody tools from the same checkout as the CLI. With Cargo's default target directory, these commands select the new binaries in your shell.

```sh
cargo build --locked --release --bins --manifest-path substrate/clients/wallet/Cargo.toml
export PATH="$PWD/substrate/clients/wallet/target/release:$PATH"
./siltcli wallet
```

For standalone mining or validation, build the matching node with `cargo build --locked --release --manifest-path substrate/sdk-node/Cargo.toml --features steward-wire`. With the default target directory, set `SILT_NODE_BIN="$PWD/substrate/sdk-node/target/release/silt-sdk-node"` and export it in the shell that runs `siltcli`.

### Use the personal Docker localnet from any directory

The checkout's `siltcli localnet` commands use private v42, the saved wallet directory and a pinned HTTPS endpoint. New homes default to `~/.silt/localnet-v42`. [Personal launcher and certificate](../../packages/silt-testnet/PERSONAL-LOCALNET.md) Place the checkout launchers in a directory on your shell's `PATH`. For example, from the checkout on a Mac or Linux system that uses `~/.local/bin`, make these links once:

```sh
mkdir -p "$HOME/.local/bin"
ln -s "$PWD/siltcli" "$HOME/.local/bin/siltcli"
ln -s "$PWD/silt-localnet" "$HOME/.local/bin/silt-localnet"
```

In a new terminal, use the command names directly:

```sh
siltcli localnet status
siltcli localnet wallet show
siltcli localnet validators
siltcli localnet --account backer stake
siltcli localnet --account backer rewards
```

For the persistent four-validator network, run `siltcli testnet status`. Its observer listens on a separate local RPC port and uses the testnet’s own genesis. [Private testnet and wallet setup](../../packages/silt-testnet/PRIVATE-NETWORK.md)

`siltcli localnet --help` lists wallet, staking, subnet and node commands. `silt-localnet status` is equivalent to `siltcli localnet status`. The `./` prefix tells the shell to look for a file in your current directory. The standalone `siltcli status` uses the native client's wallet settings, whose default wallet directory is `~/.siltcli`. [Start and use a personal localnet](../../packages/silt-testnet/PERSONAL-LOCALNET.md)

## Rehearse without creating a personal wallet

With Docker running, the following commands build an image and start a fresh five-node localnet. Run them from the project root. Choose a fresh output filename for each run.

```sh
docker build -t silt-sdk:operator-cli -f packages/silt-testnet/docker/SDK.Dockerfile .
python3 substrate/localnet/sdk_cli_rehearsal.py --image silt-sdk:operator-cli \
  --verify-retention --output /tmp/siltcli-rehearsal.json
```

The rehearsal creates disposable wallets, mines to them, bonds with all four operators, and prints real status before and after the switch. A fifth node checks the fees, election and first staking reward. The longer run also measures how much journal data the validator removes, restarts the signer and checks for a new finalized signature. The harness removes its test containers and volumes when it finishes. To run the handoff only, replace `--verify-retention` with `--packaged`.

The same account went through three observable states in a packaged test.

| Block | Phase | CLI observation |
| ---: | --- | --- |
| 3 | Mining | 0.5 SILT spendable, 0.25 SILT maturing at block 4, no bond or seat |
| 20 | Mining | 0.15 SILT bonded, elected to one of four seats, first certificate pending |
| 34 | Staking | Elected, with prepare and commit signatures in finalized block 34 |

All five nodes agreed on the last mining block at 32. Block 33 added the first 0.25 SILT staking subsidy once. [Full terminal output and receipts](../localnet/verified-siltcli-handoff.json)

## Set up your own account

These commands run inside the SDK image or in a shell with the native binaries. On a source checkout, substitute `./siltcli` for `siltcli`.

```sh
siltcli wallet
siltcli wallet create
siltcli wallet show
siltcli status
```

Run `siltcli wallet` to see the selected account, local directory and saved receiving addresses before connecting to a node. Use `siltcli wallet --json` for the same inventory as `siltcli wallet list --json`. For a named account, `siltcli wallet show --account second` and `siltcli --account second wallet show` are equivalent.

The default account is named `operator`. For a second wallet, use `siltcli --account second wallet create`. Set `SILT_ACCOUNT` to select a named account across commands. Set `SILTCLI_HOME` to a persistent directory if the default `~/.siltcli` is unsuitable. The private backup is `accounts/operator/wallet.key` under that directory. New native wallets use password-encrypted ML-DSA-65 seeds in an owner-only file. Keep an offline backup of the account directory and the password separately. Public reads and mining require no password. Scripts may supply the unlock password on an inherited descriptor using `SILT_WALLET_PASSWORD_FD`. Explicit `wallet create --unencrypted` creates a bearer key for a disposable fixture. To rewrap a pre-existing raw spending seed, use `siltcli wallet encrypt-backup`; it writes a separate encrypted file and checks the restored identity. The old raw file retains its original spending authority. Use `siltcli wallet verify-backup FILE` to confirm that a backup unlocks against the named public account. Creating an existing name fails without replacing either file.

For a first validator bond, `siltcli bond AMOUNT` generates a distinct ML-DSA-65 session key for an encrypted wallet. Pass `--session-key FILE` to select an existing online seed or a new destination. Save this file privately. Use the same path with `siltcli validate --session-key FILE` or `siltcli mine --as-validator --session-key FILE` when it lives outside the named account directory. The node uses this key unattended. Staking funds, rewards and spending authority remain with the wallet. Leave only the public account record and the online session key on a separate validator host. Never run the same session key on two active signers.

After the handoff, run `./siltcli localnet rotate-session` to authorize a new online key with the staking wallet. The current validator keeps signing until `status --json` shows the requested ID under `account.signingKey`. Then run `./siltcli localnet validate` again. It restarts with the active key and the existing chain database. Check for a newly finalized block and an observed signature. The earlier key file and signing history stay on disk. A standalone operator uses `siltcli rotate-session`, then restarts the signer with `--session-key FILE` pointing at the returned `sessionFile` once the replacement activates. This procedure also works for a previously funded validator whose original spending key was its signer. The original spending key keeps control of that account.

Newly created wallets in the checkout also include a separately generated default work key under `accounts/operator/hotkeys/default/`. The owner coldkey signs subnet creation, activation and participant enrollment. The work key signs endpoint and scoring transactions. Back up the entire wallet directory. To add a work key to an older wallet, run `siltcli wallet new-hotkey -w operator`. Select it with `-w operator -H default` on the subnet commands that choose a hotkey, or sign directly as `-w operator/default`.

## Use an existing Bittensor key

This section applies only to classical accounts on historical `silt-sdk` networks (v16–v31). Supply the matching historical codec, `SILT_GENESIS` and a reachable `SILT_RPC` for that chain. Fresh `silt-pq` networks require a new ML-DSA-65 wallet.

On SDK v16 you can sign with an existing sr25519 key. If your wallet is installed on this machine, run the host CLI in a Python environment with `bittensor-wallet` and **link** its coldkey or hotkey. The named Silt wallet saves a reference to the selected keystore. The Bittensor wallet signs locally when you submit a transaction. This path takes no seed phrase.

```sh
siltcli --account research legacy-wallet link-bittensor --wallet.name research
siltcli --account worker legacy-wallet link-bittensor --wallet.name research --wallet.hotkey worker
```

Use `--wallet.path DIR` for a wallet directory outside `~/.bittensor/wallets`. Use `--expect-address ADDRESS` to verify the selected SS58 address. If you only have a mnemonic, **import** the coldkey or hotkey you intend to use, including its original Substrate derivation path if it has one. The importer checks the Bittensor address you supply before saving. Enter the mnemonic or secret URI at the hidden prompt, then choose a local wallet encryption password. Public wallet records contain addresses and public keys. The imported signing key is encrypted in `wallet.key`.

```sh
siltcli --account research legacy-wallet import-bittensor --expect-address YOUR_BITTENSOR_ADDRESS
siltcli --account research wallet show
siltcli --account operator transfer 0.1 --to bittensor:YOUR_BITTENSOR_ADDRESS
```

On a pinned historical chain, use `--to bittensor:YOUR_BITTENSOR_ADDRESS` to select the original linked ledger account. The current CLI checks known classical addresses when sending or mining and rejects that destination on a new chain. An arbitrary SS58 address does not prove its owner can sign. Confirm the recipient's address from their Silt wallet. Balances and stake on Bittensor belong to its separate ledger.

Transactions prompt locally for the wallet password. You can pay fees, nominate a chain validator, or perform subnet operations. A chain validator self-bond and block signing require a quantum-resistant spending/validator account. For noninteractive host tooling, supply the secret URI as one line on standard input during import and pass an already-open descriptor number (3 or higher) as `SILT_WALLET_PASSWORD_FD`. It supplies one password line per unlock. Secret text stays out of command arguments and environment variables.

`status` connects to the SDK RPC at `http://127.0.0.1:9944` by default. Set `SILT_RPC` to use another endpoint. You can check a public account with `siltcli status --address ADDRESS` or inspect the network before creating a wallet. Printed balances on the provisional mining tip may change if a different branch wins. After the switch the CLI reads the account at a finalized block. Use `--json` for exact integer grain amounts, heights, hashes and the sampled signing evidence.

To list local accounts and their public addresses, run `siltcli wallet list` or `siltcli localnet wallet list` for the saved Docker network. Run `siltcli stake list` to see the wallet’s chain stake and its subnet alpha under each validator hotkey. Use `--coldkey ADDRESS` for a public coldkey or `--all` for all local coldkeys. The human view groups alpha by subnet. `--dust` includes small positions valued below 0.001 SILT at the best funded bid. Positions without a bid remain visible, and JSON includes every position. A bid valuation is an indication at the displayed block. A sale depends on available quantity. Bare `siltcli stake` shows the chain staking position. In a terminal, bare `stake add` and `stake remove` ask whether to use a subnet or the chain. For a subnet stake, `stake add --netuid 1 --hotkey ADDRESS --amount 1` buys alpha with a budget of 1 SILT and stakes it on the validator. `stake remove --netuid 1 --hotkey ADDRESS --amount 0.1` withdraws 0.1 alpha and sells it for SILT. Both commands require funded orders and support `--dry-run`. On a subnet, `stake add --all` preserves one additional current network fee for the exit. `stake remove --all` sells whole market lots and displays any residual alpha and its in-kind withdrawal command. Use `subnet stake` to delegate alpha you already hold.

## Stake with an elected validator

A nominator needs a funded wallet and an RPC connection. The validator runs the node and signs blocks. Your stake stays under your account and the chain credits earnings directly to your spendable SILT.

Set `SILT_RPC` to your node and `SILT_GENESIS` to the network's agreed genesis hash. To practise with a second wallet, create it and send some SILT from a funded operator account in the same wallet directory. The transfer receipt shows the resolved receiving address, amount, fee and block. To send to another person's address, use `--to ADDRESS`.

```sh
siltcli --account holder wallet create
siltcli --account operator transfer 0.10 --to-account holder
export SILT_ACCOUNT=holder
siltcli validators
siltcli nominate 0.05 VALIDATOR_STAKING_ADDRESS
siltcli stake
siltcli rewards
siltcli rewards --all
siltcli unstake 0.05
siltcli stake
```

Copy the validator’s **staking address** from `validators`. A validator can rotate its signing key while retaining that address. The validator list shows the elected set at the displayed finalized block. During early mining the finalized head can still be genesis.

`nominate` reserves the specified amount and adds it to your nomination. Keep spendable SILT for the transaction fees. You can select up to 16 bonded candidates. If you top up and change your targets, add `--replace-targets` to apply that list to your entire nomination. Until an election assigns your backing, `stake` can show nominated SILT with zero active backing. The localnet runs elections every 16 staking blocks. On SDK v12 through v15, the newly elected allocation can sign the next checkpoint and receive its first credit one block later. Only the portion of your stake backing a validator whose commit is included earns a share. Your own wallet can stay offline. Missing a checkpoint leaves your nominated principal intact.

`rewards` reports gross SILT credited from subsidies and transaction fees. The default window covers the latest 24 finalized blocks. Use `--all` for the total since launch, or `--from-block 48 --to-block 64` for an inclusive range. Longer reports read historical states for every staking block in the range and can require an archive RPC. On SDK v12 through v15 the CLI reads the gross credit recorded in each block, including any amount routed into an automatic alpha purchase. Older chains use their original elected-stake payout rule. If your wallet also validates, the total includes both roles. You can read `stake` and `rewards` for another wallet with `--address ADDRESS`.

### Choose where native staking rewards go

On a network that supports reward destinations, choose a payout when nominating. `free` makes earnings available to spend. `staked` adds them to the funded staking position. A new account starts with free-balance payouts. Leaving out the flag preserves the account's current choice.

```sh
siltcli nominate 0.1 VALIDATOR_ADDRESS --reward-destination staked
siltcli stake
siltcli stake set-payee free
```

The nomination and payout choice are one transaction. A later change applies to future rewards. If you already have an automatic alpha purchase plan, its share of earned SILT is reserved first and the reward destination applies to the remainder. A complete exit clears the automatic-restaking preference. The setting takes effect on the chain, so the wallet can stay offline.

On Silt, `unstake 0.05` returns 0.05 nominated SILT to the spendable balance on inclusion. The fee is accounted for separately. Use `unstake AMOUNT --self-bond` for a validator. The network can reject a validator exit that would leave insufficient self-bonded backing. Previously queued SILT can be collected in one `withdraw` after activation. A wallet can spend returned principal even while the old committee finishes its signing duties. A previously elected allocation can earn its final signing rewards before the new allocation takes effect.

On v28 and earlier, `unbond` moves the amount you choose from your nomination into an unlocking queue. Use `stake` to see the exact maturity height. The delay on those versions is 32 blocks. Your old allocation can continue earning until the next committee takes over. If that election is delayed, the portion still backing the committee stays locked even after maturity. Once `stake` shows a withdrawable amount, run `withdraw` to move it to your spendable balance. Wallets with both roles share one withdrawal queue. Keep enough spendable SILT for the withdrawal fee.

To repeat this flow on five local nodes, build the image above and run this command with a fresh output path.

```sh
python3 substrate/localnet/sdk_cli_rehearsal.py --image silt-sdk:operator-cli \
  --packaged --nominator-flow --output /tmp/siltcli-nominator.json
```

In the recorded run a wallet nominated 0.05 SILT at block 37. The election assigned its backing at 48. It unbonded at 50, earned through the end of that session at 64, and withdrew all 0.05 SILT at 83 after it matured at 82. An observer reproduced the wallet's 0.307846150 SILT in gross earnings across 16 blocks using only the public address. The localnet has four validators and a small test stake. [Finalized balances and transaction receipts](../localnet/verified-siltcli-nominator.json)

## Mine, bond and sign

1. **Start mining.** Obtain the testnet’s shared raw chain specification and a reachable bootnode from its operators. Set `SILT_GENESIS` to their independently agreed genesis hash. Use a persistent node data directory. This example also enables validator signing when the account becomes elected.

   ```sh
   siltcli mine --chain ./silt-raw.json --base-path ./private-node --as-validator \
     -- --bootnodes "$BOOTNODE"
   ```

   Leave the process running. For mining alone, omit `--as-validator`. A mining-only machine can use just the public `accounts/operator/account.json` copied into the same relative location under its own CLI home. The miner constructs its blocks with that payout address and never needs the spending key. A validator needs its signing key. Use a separate terminal for status and transactions.

2. **Bond from your wallet.** The short rehearsal requires 0.15 SILT of self-bond. Its first 0.25 SILT subsidy matures one block later and covers the 0.001 SILT fee. The CLI checks the actual network minimum and your spendable balance before submitting.

   ```sh
   siltcli bond 0.15
   siltcli status
   ```

   `bond` adds the specified amount to your existing bond. By default it waits for provisional inclusion during bootstrap and finalized inclusion after staking begins. The receipt identifies the transaction and block. In the JSON response, `state: "mined"` is the existing label for provisional inclusion. A transaction submitted during mining can land after the handoff. Check `finalized` to see what the CLI verified. If the wallet times out after submission, check the receipt or the bond in `status` before submitting a second transaction.

3. **Agree on the first election.** Once enough candidates have bonded, run `siltcli election --json`. Compare its genesis, height, full hash and committee backing with the other operators. Save the agreed manifest so new participants can check it even after a storage-limited peer has pruned its election state. Restart the same node with the same data directory and add the authenticated anchor. The four-validator rehearsal uses directly connected voting peers. Supply the operator guide’s repeated `--reserved-nodes` arguments as needed.

   ```sh
   siltcli mine --chain ./silt-raw.json --base-path ./private-node \
     --as-validator --election-anchor "$SILT_ELECTION_ANCHOR" -- --bootnodes "$BOOTNODE"
   ```

   Mining stops producing blocks once staking takes over. A funded, elected account can also start with `siltcli validate` using the same chain, base path, anchor and peer options to run just the validator. For a rotated key, select the named wallet that holds the elected signing key.

4. **Check your votes.** Run `siltcli status`. “Elected” means the account holds a seat in the committee shown for that block. “Signing observed” means the public key appeared in a prepare or commit vote in one of the last four finalized blocks on the connected node. A quorum certificate may omit an online validator; the CLI reports what it observed. Read-only status cannot tell which physical machine used the key.

The bootstrap checkpoint must be authenticated once. A normal restart or move after that uses the same chain, anchor, latest node database and signing journal. Stop the old signer before starting another instance. [Quorum, key rotation and recovery](../../packages/silt-testnet/SDK-OPERATORS.md)

## Disk use

The updated node periodically removes old *local signing records* after recording a finalized checkpoint in both the validator directory and the node database. It keeps the recent vote records it needs to restart safely. Public chain data, account state and the signatures required to verify finality remain separate storage costs. Keep the signing journal and database together when moving or backing up a validator. [Retention implementation](../sdk-node/src/journal_retention.rs) · [Operational audit](../../AUDIT.md)

A five-node run reclaimed 499,193 bytes across 31 previously observed checkpoint files. After restart, the same validator signed both voting phases at finalized block 101. Its archive database occupied 14,584 KiB at that point. The public finality proof for that block contained 31,704 bytes. [Measured journal cleanup and restart](../localnet/verified-siltcli-retention.json)

A second storage option is to start a validator with a finite local history. Run the same rehearsal with `--bounded-history` in place of `--verify-retention` to try it. One validator used the SDK options `--blocks-pruning 32 --state-pruning 32` from a fresh database. At finalized block 71 it could still serve and sign the recent block. It kept the header of block 33 while the archive peer supplied the old block body, finality proof and historical state. Transmit node options after `--` in `siltcli mine` or `siltcli validate`. Keep archival peers for old proofs and cold synchronization. The 32-block window was tested with the short local handoff. A longer mining overlap or longer expected outage requires its own retention choice and test. [Bounded validator and archive comparison](../localnet/verified-siltcli-bounded.json)

## Subnet tokens and epoch scoring

Use `siltcli subnet create-cost` for the next registration burn, separate fee and network phase. On the v35 practice runtime the simplest flow is:

```sh
siltcli subnet create
siltcli sudo check-start --netuid 1
siltcli sudo start --netuid 1
```

Use the netuid shown on your registration receipt. The first command selects the owner wallet, shows its hotkey, costs and burn ceiling, and asks for confirmation. Enter cancels. You can choose your own ticker and rules with `siltcli subnet create VECTOR --tempo 360`. The number is permanent. Before activation, rewards accrue at zero. After the owner signs, the following block accrues the allowance for that subnet’s age. The first era pays 0.25 alpha per eligible three-second block. Epoch settlement credits the participants.

Use `--dry-run` to preview. A script on v35 can pass `--yes` to submit at the quoted ceiling or `--max-burn` to specify a ceiling. On released v33 and practice v34, the ticker is required, unattended runs need an explicit burn ceiling, and epochs start at registration. The v35 and v36 changes are local candidates. [Owner lifecycle and compatibility](../../docs/subnet-owner-parity.md)

Participants on v35 can check terms with `siltcli subnet burn-cost --netuid 1` and enroll with `siltcli subnet register --netuid 1 -w miner`. The coldkey pays the configured admission charge and the chain returns the new UID. Select another named work key or public address with `--hotkey`. A v36 owner can publish a public profile with `siltcli sudo set-identity --netuid 1` and read it with `siltcli sudo get-identity 1`. For v36 endpoint publication, use `siltcli axon set --netuid 1 --ip 192.0.2.10 --port 8091 -w miner` with your own public address. The hotkey pays the native execution fee. `siltcli axon reset --netuid 1 -w miner` clears the advertised address once the serving interval allows it.

On the private v37 build, all axon publication commands require an authenticated worker endpoint. Use the miner's reachable TLS gateway port, service DNS name and the PEM file for its dedicated ML-DSA-65 CA. The CLI looks up the signer's enrolled UID and commits these values under that worker's hotkey. For example, use `siltcli axon set --netuid 1 --ip 192.0.2.10 --port 8443 --tls-name miner.example --ca-file miner-ca.pem -w miner`. This form also works on v36. A grader verifies the finalized commitment before initiating mutual TLS. [Worker transport setup](../../packages/silt-testnet/PRIVATE-WORK-TRANSPORT.md)

An **alpha token** belongs to one subnet. Use its ticker wherever these commands ask for alpha. For example, staking VEC backs a VEC validator and earns dividends in VEC. Baseline alpha staking requires SDK v11 or later. Burn-target operations require the v15 wallet and runtime. Put shared options such as `--account`, `--rpc` and `--genesis` before `subnet`. Amounts such as `0.5` are whole-token units with up to nine decimal places. A limit price is an integer number of **SILT grains per market lot**. Read the subnet's lot size before choosing a price.

An owner creates a subnet, chooses its role split and publishes how often rewards settle. This example gives miners 41%, the owner 18%, and validators the remaining 41%. With a 1,000-grain lot, there are one million tradable lots per token. The maximum burn below is a limit chosen by the owner.

```sh
siltcli subnet create VEC --mode Yuma --tempo 120 --miner-percent 41 --owner-percent 18 --lot-grains 1000 --max-burn 2
siltcli subnet enroll VEC
siltcli subnet epoch VEC
siltcli subnet commission VEC 10
siltcli subnet weights VEC 1=70,2=30
siltcli subnet mode VEC --mode Null
```

### Commit a grade before publishing it

The owner of an editable subnet can require a minimum version of its scoring software. Use `siltcli subnet weights-version VECTOR` to read the active minimum and any change scheduled for the next settlement. For example, `siltcli subnet schedule-weights-version VECTOR --minimum 17` accepts versions 17 and above once effective. The default is zero, so existing validators can keep their current submission format. For public grading pass `--version-key 17` to `subnet weights` or `subnet burn`. With manual commit/reveal, set `version_key` in the private file. The version is hidden at commit time and checked against the active minimum at reveal. Announce an increase early enough for validators to finish older reveals. Outdated grades leave the sender’s fee and nonce untouched.

By default the validator publishes its scores immediately. On v16 an editable subnet owner can turn on manual commit/reveal for Yuma or Null. For example, `siltcli subnet schedule-commit-reveal VECTOR --period 1` activates after the current epoch settles. Validators then publish a hash of their scores. During the following epoch they sign a second transaction revealing the scores and their salt. The commitment updates the validator’s activity height. Its previous public scores remain in effect until a valid reveal. Null requires its current scoring permit to commit. Set the period to zero to return to direct grading at the next boundary. Changing the period clears outstanding commitments at that boundary.

SDK v18 introduced minimum grading coverage, a maximum share per UID, a submission cooldown and Quicknet timelocks. Current Silt clients use a salted commitment and a validator reveal for new protected grades. See the [grading policy and automatic reveal guide](TIMED-GRADES.md).

Prepare a private `grades.json` with the exact scoring data, for example `{"uids":[3],"weights":[65535],"version_key":0}`. The offline command writes a new owner-only file with a fresh 256-bit salt. Keep both files on private storage.

```sh
siltcli subnet prepare-reveal --scores-file grades.json --output vector-reveal.json
siltcli --account validator subnet commit-weights VECTOR --reveal-file vector-reveal.json
siltcli --json subnet weight-commitments VECTOR --validator "$VALIDATOR"
# In the reveal epoch, use the same account and file.
siltcli --account validator subnet reveal-weights VECTOR --reveal-file vector-reveal.json
```

The query reports each queued hash and its commit epoch. Add `policy.period` to that epoch to find the reveal epoch. Once that epoch ends the commitment expires. Reveal data must stay private until the reveal transaction. A reveal consumes all earlier commitments from the same validator through the one it reveals. A target miner must have held its UID before the commitment block. Select the current UID again if a miner re-registers. The manual wire hash on netuids 1–65,535 matches Bittensor’s `generate_weight_hash` for the main mechanism. Higher Silt netuids use a domain-separated 64-bit extension. The validator schedules its own reveal and must have a way to pay both transaction fees.

A validator with a scoring permit can send its entire miner weight to the burn target on SDK v15. A new Yuma subnet must first complete its fair-launch bootstrap and fund a validator with earned alpha. For example:

```sh
siltcli subnet weights VECTOR burn=100
siltcli subnet epoch VECTOR
```

Use `1=75,burn=25` for a relative split, substituting the intended miner's current UID. Resume grading by submitting a new row that lists the miners' UIDs and their scores. Each validator signs its own row; the subnet's Yuma or Null rules determine the final allocation. `burn` identifies a permanent sink with no wallet or stake. Only the miner reward assigned there is destroyed. The epoch view shows the latest weights, last epoch's burn, cumulative burns, gross issuance and circulating alpha at one finalized block.

For an extended maintenance window, each participating validator can keep its weights fresh from its own machine. For a window ending at finalized block 1,250, run:

```sh
siltcli subnet burn VECTOR --until-block 1250
```

The process signs a burn-only row and renews it only if it would expire before the bound. In Yuma it starts renewal halfway through the activity cutoff. In Null the row persists while the validator holds its permit. Each confirmed submission costs one transaction fee. A newer miner-grading row from the same validator or the loss of its permit ends maintenance early. Ctrl+C stops the local process. Stopping the process ends future renewals; the last signed row can continue to count. Submit fresh miner weights when grading resumes.

On SDK v18, a subnet owner can let a new participant replace an incumbent when the roster fills. For example, the following policy caps VECTOR at 64 UIDs, protects new participants for 400 produced blocks and protects one UID belonging to the owner. The configured policy is visible before anyone registers.

```sh
siltcli --account owner subnet set-roster-policy VECTOR --capacity 64 --when-full replace --immunity-blocks 400 --protect-owner-uids 1
siltcli subnet roster-policy VECTOR
siltcli --account miner subnet claim-uid VECTOR
```

The chain ranks eligible participants by the most recent settled emission, then by earlier registration and lower UID. The new miner takes that UID with fresh scores. The retired miner and its backers retain their existing alpha. If all candidates are protected, the chain rejects the claim. The entrant can submit a new claim once a seat becomes eligible. Choose `--when-full wait` to require a voluntary vacancy, which is the default for existing and new subnets. Omit `--capacity` to use the mechanism's maximum. Raising or lowering the ceiling preserves every occupied UID. An owner can freeze the configured rules after setting the policy.

For Bittensor's immunity fallback, add `--min-nonimmune N`. If N or fewer unprotected mature UIDs are left, a new registration can take an otherwise age-protected UID. The owner-protected seats always remain excluded. The standard strict immunity policy applies when this flag is omitted. [Upstream registration rules](https://www.bittensor.com/docs/hyperparameters/immunity-period)

For a fee gate, pass `--max-admission 0.01` (or another signed ceiling in the configured gate token). A PoW gate takes `--proof-nonce`. A separate hotkey uses `--coldkey ADDRESS` after the coldkey's `prepare-hotkey` authorization. A failed claim rolls back the gate payment and UID replacement together. Signed transactions included in a block still pay the ordinary chain fee.

On the SDK v18 localnet, SEATS filled all three UIDs behind a 0.01 SILT gate. Newcomer immunity initially blocked replacement. After the validator graded another miner higher and the owner ended immunity, the entrant took UID 1 at finalized block 59. Its former operator kept 0.76875 SEATS of stake. The original keypair later re-enrolled and appeared under its work address when a parent delegated 25% of its scoring weight to it. [Localnet receipt](../localnet/verified-sdk-v18-roster.json) · [Rehearsal](../localnet/sdk_roster_replacement.py)

Use the v18 `siltcli` and `silt-wallet` client tools together for these commands. Run `siltcli subnets uid-limits` to read the connected runtime’s slot, permit and weight row limits. The Python adapter also exposes `chain.uid_limits(netuid, block=height)`. SDK v16 reports 32 slots. SDK v17 supports 256 slots for Yuma and liquid-alpha Yuma, and 512 for Null. UIDs start at zero, so the last Null UID is 511. The separate burn target is 65535. CLI grading, metagraphs and manual commitments accept the whole active range. `--permits` selects the number of scoring permits when creating an epoch subnet or changing its mode, within that mode’s limit. Null awards its scoring permit to the leading eligible validator.

Scores require a current permit. Enrolling assigns a UID. Each validator runs the task-specific evaluation off chain and signs its own scores. A mode change is visible ahead of time and applies after the current epoch settles. The owner can cancel a pending change with `siltcli subnet cancel-mode VEC`. `--fixed` on creation freezes the published policy. The existing arithmetic and panel subnets continue to settle work under their original rules.

A holder can inspect a validator, delegate tokens, check redeemable value and earnings, change validators, and withdraw to the wallet. Here `$VALIDATOR` and `$NEXT_VALIDATOR` are public addresses. The enrolled validator signs its scores. Each holder keeps control of their delegated tokens. A published commission applies to that validator across subnets. The commission in effect when an epoch opens applies to that period’s dividends. The holder’s share depends on the stake they hold at the start of the scheduled closing block. With SDK v19, a withdrawal after that cutoff releases the currently redeemable alpha even if scoring is late. The chain credits the dividend on any withdrawn shares to the holder’s spendable balance automatically after the relevant rounds settle. Shares that stay staked continue to compound. The usual transaction fee applies. A slow subnet can delay the dividend.

```sh
siltcli subnet validators VEC
siltcli subnet stake VEC "$VALIDATOR" 0.5
siltcli subnet position VEC "$VALIDATOR"
siltcli subnet switch VEC "$VALIDATOR" "$NEXT_VALIDATOR" all
siltcli stake move --netuid 1 --origin-hotkey "$VALIDATOR" --dest-hotkey "$NEXT_VALIDATOR" --amount-alpha all --dry-run
siltcli subnet withdraw VEC "$NEXT_VALIDATOR" all
```

Epoch miner rewards normally compound at the miner's own account. `siltcli subnet set-destination VEC "$VALIDATOR"` directs future rewards to another registered validator. Staking and redeeming VEC require no market liquidity. Every signed transaction needs a fee. You can pay in SILT, use an existing sponsor grant with `--fee-grant`, or sell spendable tokens into funded bids with `--fee-book VEC --max-fee-tokens … --min-fee-price …`.

If your entire balance is staked VEC, you can authorize a fee sale from that specific position as part of a withdrawal. For example, this asks to receive exactly 0.1 VEC in your wallet and authorizes up to an additional 0.002 VEC for the fee. The limit price is in SILT grains per VEC lot. Use `all` to release whatever remains after the fee. With an empty book, a SILT fee or a sponsor grant still lets you redeem.

```sh
siltcli subnet withdraw VEC "$VALIDATOR" 0.1 --fee-from-stake --max-fee-tokens 0.002 --min-fee-price 800
```

Two optional operations execute the market trade and stake change together. `buy-stake` requires enough offers to buy the entire amount within both limits. `withdraw-sell` requires enough bids at or above the user's limit. If either operation cannot fill, its business actions roll back together. The included transaction still pays its ordinary fee.

```sh
siltcli subnet buy-stake VEC "$VALIDATOR" 0.5 --max-price 800 --max-spend 0.4
siltcli subnet withdraw-sell VEC "$VALIDATOR" 0.5 --min-price 700
```

To purchase VEC with up to 10% of future chain staking earnings, set both a price ceiling and a SILT spending limit. In the example below, a 1,000-grain VEC lot makes the 800-grain ceiling equal to 0.8 SILT per VEC. The cap limits each purchase to 0.25 SILT. Sign the plan once. The chain then enforces those limits and runs purchases while your wallet is offline. The plan includes the holder's share of staking subsidies and chain fees. It buys spendable VEC. Each period starts when at least one whole SILT grain has been reserved and lasts 28,800 produced blocks, about a day at the three-second target. One due plan executes per block in queue order. The chain returns any amount it cannot fill within the limits to the holder. Reconfiguration or cancellation releases pending SILT. Selling always requires a separately signed instruction.

```sh
siltcli subnet set-buy-plan VEC 10 --max-price 800 --max-spend 0.25
siltcli subnet buy-plan
siltcli subnet cancel-buy-plan
```

To see how your latest purchase settled, run `siltcli --json subnet buy-plan` while the plan is active. The `last` record gives the block height, alpha grains bought, SILT grains spent, and SILT grains returned. When several plans are due together, each buyer sees the asks remaining at their turn. A fully refunded purchase records zero alpha bought. [Three buyers competing for one ask](../../AUDIT.md#automatic-alpha-purchases-on-a-five-node-localnet-30-november-2026)

While a plan is active, `siltcli subnet buy-plan --json` also reports its latest execution. In `last`, `bought` is measured in grains of the selected alpha. Both `spent` and `refunded` are in SILT grains. Use `--address` to inspect a public account.

The owner can inspect active and pending scoring settings with `siltcli sudo get --netuid 1`. For example, `siltcli sudo set --netuid 1 --name weights_version --value 2` schedules a minimum version at the following epoch boundary. `hparams` is an alias for `sudo`. A validator can run `siltcli weights set --netuid 1 --uids 1,2 --weights 2,1 -w validator` to sign with its work key. Public grading submits the row directly. On a protected Silt subnet, add `--save-reveal PATH` for a new private file and use the same work key with `subnet reveal-weights TICKER --reveal-file PATH` during the reveal epoch.

On private SCP v42, the subnet owner can also set `kappa` (1–65,535), `activity_cutoff` (blocks, at least one tempo), `bonds_moving_avg` (0–999,999 parts per million) and `bonds_penalty` (0–65,535). For example, `siltcli sudo set --netuid 1 --name kappa --value 32001` schedules a change at the epoch boundary. Use `siltcli sudo get --netuid 1 --name kappa` to see the active and pending values. Each command preserves the other epoch fields. An existing pending epoch configuration must clear before another field edit.


### Delegate grading on v37

A registered validator can appoint one work address per subnet and mechanism. The validator signs the grant with its registered hotkey. The delegate pays its submission fees and writes the validator’s row. The validator’s permit rules, cooldown and payout destination still apply. The delegate can be an unregistered, funded ML-DSA-65 account.

On a local v37 profile, set `VALIDATOR`, `DELEGATE_A` and `DELEGATE_B` to public work addresses. The example uses mechanism 1 of a two-mechanism subnet named VECTOR. Substitute the actual ticker, netuid and miner UID.

```sh
siltcli -w validator/default weights delegate set --netuid 1 --mechid 1 --delegate "$DELEGATE_A"
siltcli weights delegate show --netuid 1 --mechid 1 --hotkey "$VALIDATOR"
siltcli -w grader-a/default weights set --netuid 1 --mechid 1 --for-hotkey "$VALIDATOR" --uids 1 --weights 1
siltcli -w validator/default weights delegate set --netuid 1 --mechid 1 --delegate "$DELEGATE_B"
siltcli -w validator/default weights delegate revoke --netuid 1 --mechid 1
```

The example submits a public row. If the subnet requires manual commit/reveal, add `--save-reveal vector-private.json` to the delegate’s `weights set` command. In the reveal epoch use `siltcli -w grader-a/default subnet reveal-weights VECTOR --mechanism 1 --for-hotkey "$VALIDATOR" --reveal-file vector-private.json` while A still holds the grant. The commitment belongs to the validator. If the grant changes mid-window, the validator or its current delegate needs the same private preimage to finish the reveal. Revocation removes the authority to submit future grades and leaves the last accepted row in place. [Delegation rules and tests](../runtime/src/epochs/tests/weight_delegation.rs)
