# Use siltcli

Use `siltcli` to manage accounts, mine SILT, run a chain validator, nominate a validator and stake subnet tokens. Account creation works offline. The CLI connects to a Silt node to read balances or submit transactions.

## Create an account offline

**We recommend `wallet create` for anyone receiving SILT or alpha for the first time.** It makes a quantum-resistant ML-DSA-65 account. Use Bittensor import or linking when you need an existing classical identity. Both kinds of address can begin with 5. The wallet’s signing method tells you how the funds are protected.

Run these commands from the Silt checkout in a terminal. You need Python 3.9 or later and the matching native `silt-wallet` binary on your path or supplied through `SILT_WALLET_BIN`. The checkout launcher also recognizes binaries installed by the project's local tooling. Running a standalone miner or validator additionally requires `silt-sdk-node`. [Build and package instructions](../packages/silt-testnet/SDK-OPERATORS.md)

```sh
./siltcli --help
./siltcli --account learner wallet create
./siltcli --account learner wallet show
./siltcli wallet list
```

`learner` is a local nickname. Choose an unused nickname when creating a wallet. The receiving address can be shared with anyone. The default account uses ML-DSA-65 and a generic Substrate prefix-42 address. Choose a password at the hidden prompt. Keep the named account directory in an offline backup and save the password separately. Both are needed to sign. Reading your balance and mining to your public address require only the public account record.

Standalone accounts default to `~/.siltcli`. To keep practice accounts separate, place `--home PATH` before `--account` on each command. The personal Docker launcher has its own account directory. An account with the same nickname in each directory can have a different address. Compare `wallet show` before funding it.

An existing Bittensor operator may also use `wallet import-bittensor --expect-address ADDRESS` or `wallet link-bittensor --help`. The import prompts for the recovery secret and encryption password. A link keeps the existing wallet as signer. On Silt, transfer to the **Silt receiving address** displayed by the CLI. The linked Bittensor address identifies the original sr25519 key. Chain validator signing currently requires ML-DSA-65. [Account and hotkey guide](../substrate/clients/SUBTENSOR-COMPAT.md)

For a wallet created with an older CLI, run `siltcli wallet encrypt-backup`. This writes and verifies a new encrypted copy of the same account in `wallet.encrypted-backup`. The old bearer seed still works, and anyone with it can spend. Restore the encrypted copy as `wallet.key` beside its matching `account.json` in a separate wallet home, then use `siltcli wallet verify-backup` there. If the old key is also an elected validator signer, complete a session-key rotation before taking it offline.

## Choose the chain

| Network | Command from the checkout | Connection |
| --- | --- | --- |
| Personal one-validator Docker practice chain | `./siltcli localnet status` | Uses this launcher's saved genesis, endpoint and wallets. |
| Private five-node Docker testnet | `./siltcli testnet status` | Uses the private network's saved configuration. |
| Standalone wallet with a supplied RPC | `./siltcli --rpc "$SILT_RPC" --genesis "$SILT_GENESIS" status` | Obtain the RPC endpoint and agreed genesis hash from the network operator. |

The standalone CLI accepts `SILT_RPC` and `SILT_GENESIS` as environment variables. The genesis hash identifies the chain's first block. Obtain the expected hash from the network operator before signing. Commands beginning with `./siltcli` assume a terminal in the repository root.

## Mine, then validate on a practice network

The commands below target a **fresh personal practice network**. An existing NPoS chain resumes in NPoS. To repeat the mining phase alongside an existing installation, select a new directory with `SILT_LOCALNET_HOME` and a free `SILT_LOCALNET_PORT` first. Select the same directory each time you return. Docker must be running. [Fresh practice network setup](../substrate/clients/MINE-AND-STAKE.md)

```sh
./siltcli localnet up
./siltcli localnet wallet create
./siltcli localnet mine --until 8
./siltcli localnet status
```

Mining runs in the background and stops at the absolute height you specify. Wait until the best block reaches 8. In this practice profile, a miner winning all eight blocks has **1.75 SILT spendable and 0.25 SILT pending**. Each block pays 0.25 SILT and the newest reward matures in the following block. Three seconds is an average PoW target. A miner can work with just the public payout address. The owner uses the private key to spend or bond those earnings.

```sh
./siltcli localnet mine
./siltcli localnet bond 0.15
./siltcli localnet election
```

The bond reserves part of your balance for the validator election. Leave room for the transaction fee. Keep mining and repeat `election` until it shows the funded election with a height and hash. The earliest election in this practice profile is block 20. On this **single-operator localnet**, start the elected signer with the following command.

```sh
./siltcli localnet validate
./siltcli localnet status
```

With the first funded election at block 20, mining ends at block 32 and staking rewards begin at block 33 once the elected signer certifies the handoff. Check the consensus phase, finalized height, election and recent signing certificate. The best height is the tip of the branch the node currently follows. The finalized height shows how far the network has certified that history. These example heights and the 0.15 SILT bond belong to the personal practice profile. [Launch guide](launch.md) · [Supply and handoff parameters](tokenomics.md)

The first validator bond from an encrypted account also authorizes a separate ML-DSA-65 signing key. On the personal v31 localnet, the CLI generates `validator-session.key` beside the encrypted `wallet.key`. The validator container mounts only the session key. Keep this online key private and back it up securely. It can sign consensus votes while the spending wallet stays locked. Rewards belong to the staking address. Older saved networks retain their original runtime and existing keys. First bonding with a separate signer requires v31.

After the handoff, run `./siltcli localnet rotate-session` to authorize a new online key with the staking wallet. The current validator keeps signing until `status --json` shows the requested ID under `account.signingKey`. Then run `./siltcli localnet validate` again. It restarts with the active key and the existing chain database. Check for a newly finalized block and an observed signature. The earlier key file and signing history stay on disk. A standalone operator uses `siltcli rotate-session`, then restarts the signer with `--session-key FILE` pointing at the returned `sessionFile` once the replacement activates. This procedure also works for a previously funded validator whose original spending key was its signer. The original spending key keeps control of that account.

## Nominate and withdraw SILT

Once the practice chain finalizes staking blocks, create a second account and send it some SILT from the funded operator. Run the first two commands once. Repeating the transfer sends more SILT.

```sh
./siltcli localnet --account backer wallet create
./siltcli localnet transfer 0.10 --to-account backer
./siltcli localnet validators
```

Copy the chosen **staking address** from `validators` into the variable below. The nominator signs from `backer`. Its wallet can then stay offline.

The validator list shows how much SILT the election assigned to each validator and how much its signature counts toward finalizing a block. On a four-validator localnet running the v30 equal-vote rule, each validator has one of four votes, even when the amounts of backing differ.

```sh
VALIDATOR='paste the elected staking address here'
./siltcli localnet --account backer nominate 0.05 "$VALIDATOR"
./siltcli localnet --account backer stake
./siltcli localnet --account backer rewards
```

`stake` shows the nomination, the part currently backing the elected committee, and amounts unlocking. `rewards` reads credits over finalized blocks. New backing can take an election to activate. A missed signature can reduce the reward while the principal stays bonded.

Use `unstake` on a network where instant native exits are active. One signed transaction returns the nominated amount to your spendable SILT balance. You can then transfer it, use it for fees, or stake again. Leave enough spendable SILT for the transaction fee. A network that has paused needs to resume finalizing before the unstake can complete.

```sh
./siltcli localnet --account backer unstake 0.05
./siltcli localnet --account backer stake
```

Fresh personal localnets use the v31 candidate runtime. Existing networks keep the runtime pinned to their state. On v28, `unbond 0.05` starts a 32-block wait (about 96 seconds at the three-second target). Once the election releases the backing and `stake` shows it as withdrawable, `withdraw` moves it to the wallet. That can take longer if the committee is retained. On an upgraded chain the CLI checks whether instant exits have actually activated. Once active, an amount already in the old queue can be collected in one `withdraw` transaction.

During mining, a v29 nominator can request the same exit. Its inclusion is provisional until the chain finalizes that mining history. A founding validator must keep the self-bond already committed to the handoff.

A validator can use `unstake AMOUNT --self-bond`. The chain releases an accepted exit in the same transaction. If the exit would leave too few sufficiently self-funded validators to secure the next committee, the validator keeps its bond and can try again once replacement backing is ready. A rejected transaction can still incur a fee. A validator that is still elected should keep signing through the handoff to its successor. Ordinary nominators can exit without providing a replacement. An existing signing allocation can still earn its last checkpoint reward after the principal is spendable.

On a four-validator localnet, a nominator reclaimed 1.50 SILT at block 73 and transferred it at block 74. One validator then reclaimed its self-bond. The next validator’s exit would have left only two funded validators, so its bond stayed in place. The remaining three finalized through block 90. [Localnet unstaking and balance checks](../substrate/localnet/verified-sdk-v29-instant-exit.json)

## Use subnet alpha

Choose a registered subnet ticker from `subnet list` and its validator's Silt staking address from `subnet validators`. The example uses a subnet named GAMMA and a funded account named `backer` on the personal practice network.

```sh
./siltcli localnet subnet list
./siltcli localnet subnet validators GAMMA
ALPHA_VALIDATOR='paste the subnet validator address here'
./siltcli localnet --account backer subnet stake GAMMA "$ALPHA_VALIDATOR" 1
./siltcli localnet --account backer subnet position GAMMA "$ALPHA_VALIDATOR"
./siltcli localnet --account backer subnet unstake GAMMA "$ALPHA_VALIDATOR" all
```

Staking GAMMA requires spendable GAMMA. Subnet validator dividends accrue in GAMMA, subject to commission. A direct alpha withdrawal returns the subnet token. If the fee is paid in SILT, the withdrawal can work with an empty order book. An alpha-funded fee requires sufficient bids in the fee token's pair. Inspect `./siltcli subnet withdraw --help` for the fee limits and `--fee-from-stake` option. [Alpha Market](alpha-markets.md) · [Subnet guide](subnet-guide.md)

For a purchase plan, `./siltcli subnet set-buy-plan --help` shows the percentage, price ceiling and spending cap. The CLI ceiling is in **SILT grains per lot** of the selected pair. The browser wallet displays prices per whole alpha. Read the pair’s lot size before entering a number. Use `subnet buy-plan` to inspect the current plan and `subnet cancel-buy-plan` to end it. [Browser wallet](browser-wallet.md)

To browse the funded GAMMA/SILT book or check your own standing orders, run

```sh
./siltcli localnet market book GAMMA --side bid
./siltcli localnet market book GAMMA --side ask
./siltcli localnet --account backer market orders GAMMA
```

Each row has a durable order ID, a price in SILT grains per market lot and a remaining quantity in alpha grains. Each command reads one finalized snapshot. Append the `--at` and `--after` values printed under the table to get the next page at the same block. Choose a page size from 1 to 64 with `--limit`. Submit a fresh command without the cursor to see current orders.

When you finish a personal practice session, `./siltcli localnet stop` preserves the chain and wallets. `./siltcli localnet up` resumes that saved network later.
