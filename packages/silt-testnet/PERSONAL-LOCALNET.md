# Mine your first local SILT

The personal localnet starts empty. It runs in Docker on your computer and waits for you to choose who receives the first mining reward. You can stop after mining or use the same account, balance and chain history to practise becoming a validator.

## Start the node and create an account

Open Docker and run these commands from the Silt repository in Terminal. You need Docker and Python 3 on the host. The first startup builds the SDK image if necessary. Subsequent startups reuse the saved image ID and genesis.

If Terminal opens in your home directory, `./silt-localnet` looks for the launcher there. You can change into the checkout first, or put the launchers on your shell's `PATH` and run `siltcli localnet` from any directory. Both forms use the same saved localnet and wallets. [Set up the terminal commands](../../substrate/clients/SILTCLI.md#use-the-personal-docker-localnet-from-any-directory)

```sh
./silt-localnet up
./silt-localnet wallet create
./silt-localnet wallet show
```

`up` prints the RPC endpoint and genesis hash. `wallet create` generates a password-encrypted ML-DSA-65 account called `operator`. Its public receiving address starts with 5. The command also prints the host path of your private key. Store an offline backup of the wallet directory and keep the password separately.

For a historical raw wallet, `./silt-localnet wallet encrypt-backup --output saved.key` saves a new encrypted backup under the personal wallet directory and prints its host path. Copy it to offline storage and use `./silt-localnet wallet verify-backup /absolute/path/to/saved.key` to check the copy against the named account.

## Mine eight blocks

```sh
./silt-localnet mine --until 8
./silt-localnet status
```

Mining runs in the background. Run `status` again to see the new height, the latest immature reward and your spendable balance. The miner uses the wallet’s public address. Each mined block initially pays 0.25 SILT. A reward matures in the next block. At height 8, a sole miner who received every reward on a fresh chain has **1.75 SILT spendable and 0.25 SILT maturing**. The three-second target is an average. Individual blocks can arrive earlier or later.

`--until 8` refers to the absolute chain height. The node keeps serving RPC once it reaches that height. Start mining more blocks with `./silt-localnet mine`, or supply a new absolute height. For a wallet created in the browser you can instead run `./silt-localnet mine --to YOUR_PUBLIC_ADDRESS --until 8`. That mode needs only the receiving address. Use an address from a Silt wallet you control. Other Substrate wallets also display prefix 42, and spending on this runtime requires a Silt ML-DSA signature. To inspect the balance in Terminal use `./silt-localnet status --address YOUR_PUBLIC_ADDRESS`.

In the browser extension, open **Settings**, connect to `http://127.0.0.1:9944` and compare its pinned genesis hash with the one printed by `up`. Choose **Watch address** and paste the terminal wallet’s public address to see those earnings. The extension can read the mined balance while finality is pending. During PoW the best block is provisional.

## Become the validator when you’re ready

Use the terminal wallet that earned the mining rewards. This personal chain has one elected seat and a minimum self-bond of 0.15 SILT. Mining continues while you bond. A node includes your signed bond in a new block, so resume mining first if you stopped at height 8.

```sh
./silt-localnet mine
./silt-localnet bond 0.15
./silt-localnet election
```

Keep at least another 0.001 SILT spendable for the bond fee. Bonding reserves your tokens and enters the account as a candidate. The earliest election is block 20. If the CLI says it is waiting, leave the miner running and check `election` again. A later first funded election also moves the handoff later.

Once the election shows a height and hash, start signing and check your rewards.

```sh
./silt-localnet validate
./silt-localnet status
./silt-localnet cli validators
./silt-localnet cli rewards
```

`validate` confirms this wallet is elected, records the local election block and starts the same node with the wallet’s signing key. It continues mining through the handoff and votes on checkpoints. If the election was at 20, block 32 is the last PoW block and block 33 is the first staking block. In `status`, look for **PoS**, an advancing finalized height and an observed signature. The personal setup uses one signer so you can complete the exercise on your own. Turning off that signer after the switch stops finality until you restart it.

## Earn with a second wallet

Keep the `operator` node signing. Its self-bond already earns SILT. A second wallet can earn on the same network by nominating the operator. Run these setup commands once in the same localnet home.

```sh
./silt-localnet --account backer wallet create
./silt-localnet transfer 0.10 --to-account backer
VALIDATOR=$(./silt-localnet wallet show --json | python3 -c 'import json,sys; print(json.load(sys.stdin)["address"])')
./silt-localnet --account backer cli nominate 0.05 "$VALIDATOR"
```

The default sender is `operator`. The transfer credits 0.10 SILT to `backer` and charges the transfer fee to `operator`. The nomination reserves 0.05 SILT from `backer`, who pays its own nomination fee. Subsequent `nominate` calls add to the existing amount. The remaining spendable SILT can cover unstaking fees. You can also send to a public address with `transfer 0.10 --to ADDRESS`.

```sh
./silt-localnet --account backer cli stake
./silt-localnet --account backer cli rewards
./silt-localnet cli rewards
```

A funded election updates the active backing every 16 staking blocks on this localnet. With only 0.15 SILT from the operator and 0.05 from the backer, a 0.25 SILT fee-free reward pays 0.1875 to the operator and 0.0625 to the backer once that backing earns. On SDK v12 through v14 the first qualifying signature is paid one block later. The backer can close their wallet between transactions.

## Withdraw a nomination

Run `./silt-localnet --account backer cli unstake 0.05`. Once the transaction finalizes, that SILT is spendable. Check it with `./silt-localnet --account backer cli stake`. A running validator can still earn its last checkpoint reward for the previous allocation.

### Historical two-step exit through v28

On these earlier networks, sign the unbond from the nominator wallet. You may request part or all of its nomination.

```sh
./silt-localnet --account backer cli unbond 0.05
./silt-localnet --account backer cli stake
```

When `stake` shows a positive **Withdrawable** amount, withdraw it with the same wallet.

```sh
./silt-localnet --account backer cli withdraw
```

The unbond matures 32 blocks after inclusion, about 96 seconds at the three-second target. A portion still backing the active validator set becomes withdrawable once an election releases it. The withdrawal returns all mature, available principal. Both the unbond and the withdrawal cost 0.001 spendable SILT on this localnet. The nominator alone signs them. If enough other validators are online, the chain can process both while the nominated validator is offline. On this one-validator localnet the operator must keep finalizing blocks for the withdrawal to complete.

In the SDK v11 two-wallet run, the nomination was active at block 48. The backer requested its full 0.05 SILT at 51, earned through the election at 64 and had 0.05 SILT available at 83. The withdrawal finalized at 84. Its spendable balance increased by 0.049 SILT after the withdrawal fee. [Two-wallet test receipts](../../substrate/localnet/verified-personal-nomination.json)

## Stop, resume and back up

| Command | What happens |
| --- | --- |
| `./silt-localnet pause` | Runs an observer with RPC available. Mining and signing stop. |
| `./silt-localnet stop` | Stops the container and keeps the data. |
| `./silt-localnet up` | Restores the saved role, mining limit and election anchor. |
| `./silt-localnet container` | Prints the Docker container name for inspection or logs. |

The default state directory is `~/.silt/localnet`. It includes the raw genesis, launch settings, image ID, wallets, peer identity, database and vote journal. Stop a signer before backing up the entire directory. Resume from the latest consistent backup with only one live instance of that signing key. The default keeps archive history for inspecting past blocks and orders, so disk use grows as you produce blocks. Check its size with `du -sh ~/.silt/localnet/node`. Stop the node when you finish practising. The operator guide also covers a tested bounded-history configuration.

To create a **separate** practice chain, set `SILT_LOCALNET_HOME` to another private directory and `SILT_LOCALNET_PORT` to another free local port before its first `up`. Keep the same home selected for subsequent commands. If you already built the current SDK image, you can set `SILT_LOCALNET_IMAGE` to its tag on that first startup. Each home has its own genesis and keeps its original port and image ID across restarts.

Before rebuilding a Docker tag used by an existing localnet, keep a second local tag for the exact image saved in that home. The launcher needs that image to run CLI commands and restart the node. Run this once for each home you want to keep using.

```sh
silt_image=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["image"])' "${SILT_LOCALNET_HOME:-$HOME/.silt/localnet}/localnet.json")
docker image tag "$silt_image" "silt-sdk:keep-${silt_image#sha256:}"
```

New personal localnets require quantum-resistant accounts. Chain rewards go to signers and their backers. Subnet validators can assign miner weight to the permanent alpha burn target. Each existing localnet keeps its original genesis and image. To start another network alongside it, use a fresh directory and a free port in a separate terminal.

```sh
export SILT_LOCALNET_HOME="$HOME/.silt/localnet-practice" SILT_LOCALNET_PORT=9945
./silt-localnet up
```

This creates a new chain with an empty ledger. Its first staking block pays the signers of its final mining checkpoint. Each later staking block pays the signers of the preceding staking checkpoint and the holders backing them.

[Mine, bond and nominate with siltcli](../../substrate/clients/MINE-AND-STAKE.md) · [Open the block explorer](../../substrate/clients/EXPLORER.md)

## Move to a shared testnet

A shared testnet starts from one new raw genesis distributed to every node. Use the multi-operator guide to generate it, compare its hash, give validators reachable peer addresses and agree on the same funded election block. The packaged rehearsal has four seats and needs three signatures. Each seat has one vote and any three minimum self-bonds cover the fixed signing floor. Operators must authenticate the first election manifest with each other. The personal launcher trusts the one node you control.

Testnet balances start from the new genesis. Give wallet users a reachable RPC endpoint and the independently verified testnet genesis. Keep operator keys, vote journals and node databases private. [Shared testnet operator guide](SDK-OPERATORS.md) · [Personal mining and signer restart receipt](../../substrate/localnet/verified-personal-localnet.json)

To reproduce the receipt in a new, temporary Docker localnet, run `python3 substrate/localnet/personal_rehearsal.py --image silt-sdk:active-signing-v14`. It mines to a public address, checks eight block rewards, compares block hashes after restarts, bonds the wallet and observes prepare and commit signatures after the switch.
