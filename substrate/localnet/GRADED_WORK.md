# Watch a subnet pay for work

VECTOR is a practice subnet with two miners, two subnet validators, an owner, and a staker. The owner asks the miners to add three numbers. One miner handles negative numbers and the other only adds positive ones. Both validators score the signed answers. You can follow those scores all the way to the change in each account’s VECTOR.

From the repository root, replay the [saved localnet run](verified-sdk-graded-work.json) without starting a node.

```sh
python3 substrate/localnet/graded_work_replay.py
```

The replay shows each question, both answers, both validators’ grades, the finalized payout, and the staker’s withdrawal. Add `--verify-signatures` to authenticate the owner, miners, and validators using Node.js 24.8 or later.

## How the subnet gets started

The chain operator earns SILT, then sends enough to the new accounts for registration and transaction fees. The subnet starts with zero VECTOR. Each miner earns the first 0.25 VECTOR by solving a small multiplication-and-addition task that the runtime checks directly. One miner transfers 0.1 earned VECTOR to the independent staker, who delegates it to validator A. Validator B backs itself with another 0.1 VECTOR. A comparison account keeps 0.02 VECTOR liquid.

The owner then enables Yuma, sets the scoring period to eight blocks, and allocates 41% to miners, 41% to validator dividends, and 18% to the owner. Two permitted subnet validators each check the four sums in their own process and sign their own weights on chain. A separate chain validator finalizes the blocks containing those transactions.

The block hash and scoring period identify the assignment. The owner’s instructions, the miners’ answers, and the validators’ grades travel outside the chain. The saved run preserves their signatures. The chain records the validators’ weights, calculates the payouts, and holds the balances. A validator’s last weights can remain effective until its activity cutoff. The payout shown is for one finalized period.

In the warm-up period both mining incentives and grading dividends calculated from scores were zero. In that case Silt’s Yuma implementation distributes the validator budget by stake. The backer therefore had earnings before the first graded task settled. The replay uses the change in their position across the graded block to show exactly what they earned that period. See the [dividend fallback](../runtime/src/epochs/scoring.rs).

In the saved run the backer started with 0.1 VECTOR. They earned 0.369003129 during warm-up and another 0.339340435 from the graded period. The second amount is smaller because the validator’s earlier commission was now staked alongside the backer and shared in subsequent dividends. At block 70 the backer redeemed all 0.808343564 VECTOR into their spendable wallet in one transaction.

## Run it live

Start Docker. Use the same Silt SDK v14 image as the [personal localnet](../../packages/silt-testnet/PERSONAL-LOCALNET.md), Node.js 24.8 or later, Python 3, and the host `silt-wallet` and `silt-custody` binaries. The driver looks in `.runs/siltcli/bin` by default. Use `--wallet /path/to/silt-wallet` if the two binaries are installed together elsewhere.

```sh
demo_dir="$(mktemp -d)"
python3 substrate/localnet/sdk_graded_work.py --output "$demo_dir/vector.json" --hold-seconds 300
```

The driver starts a fresh Docker chain on an available loopback port, creates the practice accounts, mines startup funds, and runs the job after the switch to NPoS. It prints the endpoint, genesis hash and public participant addresses for inspection. During the five-minute hold, you can connect the extension to that endpoint and add those addresses as watch-only accounts. The backer has already redeemed their VECTOR by this point. Read the receipt to see their stake immediately before and after the payout.

The driver removes its practice node and keys at the end. The public receipt stays in the directory you chose. Replay it with `python3 substrate/localnet/graded_work_replay.py "$demo_dir/vector.json"`.

## Burn miner rewards during a pause

The v15 rehearsal starts with the same live job. Both subnet validators then sign `siltcli subnet weights VECTOR burn=100`. A new miner enrolls while those votes are active. Each validator runs `siltcli subnet burn VECTOR --until-block N` with the same ending height. The runners refresh their rows across three scoring periods and finish before the validators grade the next task. The new miner gets to solve that task alongside the two original miners.

In the saved run the new miner registered at block 72. Neither it nor the two existing miners earned any VECTOR at blocks 78, 86 and 94. Each period burned 0.82 VECTOR, paid 0.36 to the owner and allocated 0.41 to each validator and its stakers. The independent backer earned 0.945264939 VECTOR across those three periods.

Both subnet validators then graded the new miner **4/4**. At block 102 it earned 0.364443827 VECTOR. The other two miners received 0.364443826 and 0.091112347 VECTOR. The subnet had issued 11.68 VECTOR in total. Of that amount, 9.22 existed in holdings and stake, and the cumulative burn stayed at 2.46.

Replay the [burn and resume receipt](verified-sdk-vector-burn.json) to see the miner allocation burned at each settlement, the staker’s dividend, the new miner’s earnings and the resumed grades. The receipt also includes the two validators’ signed transaction identifiers, the entrant’s registration, and independent custody totals.

```sh
python3 substrate/localnet/graded_work_replay.py substrate/localnet/verified-sdk-vector-burn.json --verify-signatures
```

For a fresh run, use a v15 Docker image and matching v15 host wallet and custody binaries. From the repository root, the first two commands build those tools. The rehearsal then starts a separate practice chain and leaves the finished node up for five minutes.

```sh
docker build -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:vector-burn-v15 .
cargo build --locked --manifest-path substrate/clients/wallet/Cargo.toml --bins --target-dir .runs/vector-client
demo_dir="$(mktemp -d)"
python3 substrate/localnet/sdk_graded_work.py --burn-cycle --image silt-sdk:vector-burn-v15 \
  --wallet .runs/vector-client/debug/silt-wallet --output "$demo_dir/burn.json" --hold-seconds 300
```

A burn counts toward the subnet’s issued alpha. Circulation falls below gross issuance by the cumulative burn. The next scoring period receives only its scheduled allowance. A validator can return to normal miner weights at any time. The fee for publishing each weight transaction is charged to that validator.

## When two subnet validators disagree

In this rehearsal validator A sends its whole weight to the burn target. Validator B grades four sums and gives the miners scores of 4/4 and 1/4. Both validators publish fresh weights for each period. The scores stay the same while the backing changes. Each period has 0.82 VECTOR for miner incentives, 0.82 for validator dividends including stakers, and 0.36 for the owner.

Yuma considers each target separately. VECTOR’s support threshold is 32,767 out of 65,535 of active validator stake, just under half. At equal backing, the burn target and both miners clear that threshold. At 60% backing for A, only the burn target clears it. At 60% for B, both miners clear it and the burn target receives zero. VECTOR uses current-period weights for dividends in this test. On a subnet that carries earlier bonds forward, previous grades can still earn a validator a dividend. [Comparison with Subtensor’s scorer](epoch_oracle/README.md)

| Finalized block | Backing for A / B (VECTOR) | Burned | Miner scoring 4/4 | Miner scoring 1/4 | A and its stakers | B and its stakers |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 70 | 0.51 / 0.51 | 0.410000001 | 0.327998999 | 0.082001000 | 0.41 | 0.41 |
| 78 | 1.38 / 0.92 | 0.82 | 0 | 0 | 0.82 | 0 |
| 86 | 1.248 / 1.872 | 0 | 0.655997998 | 0.164002002 | 0 | 0.82 |

The owner staked 0.46 earned VECTOR with A before block 78. Before block 86, A’s original backer switched 0.952 VECTOR to B. In that last period the backer earned 0.375310874 on the portion backing B and zero on the portion still backing A. B’s original backer earned 0.318676607 and B itself earned 0.126012519, including its commission. Those three payments account for the full 0.82 dividend.

The receipt shows both the increase in a position’s redeemable stake and the earnings above its deposit. The owner’s new 0.46 stake initially redeemed for 0.459999999 because staking shares round down. The first grain of growth brought its redemption value back to the amount deposited.

Replay the [three finalized settlements](verified-sdk-vector-disagreement.json) to see the backing when each period closed, the permanent burn, each miner’s payment and the increase in each staking position.

```sh
python3 substrate/localnet/graded_work_replay.py substrate/localnet/verified-sdk-vector-disagreement.json --verify-signatures
```

To repeat the experiment with new accounts, run the v15 rehearsal with `--split-vote`.

```sh
python3 substrate/localnet/sdk_graded_work.py --split-vote --image silt-sdk:vector-burn-v15 \
  --wallet .runs/vector-client/debug/silt-wallet --output "$demo_dir/disagreement.json"
```

## Run an existing Bittensor worker on Silt

The worker rehearsal creates two Bittensor wallets, enrolls their work keys, and runs a stock Axon and Dendrite on separate IP addresses in a private Docker network. The validator discovers its miner in Silt's finalized metagraph, sends a signed sum, verifies the signed answer and submits its grade. The driver checks both coldkeys' VECTOR payments and exercises staking and withdrawal. The node and workers use temporary accounts.

Build the optional worker image once. This step downloads the upstream packages. The rehearsal uses the local image with outbound networking disabled for both workers.

```sh
docker build -t silt-bittensor-worker:10.3.0 - < packages/silt-testnet/docker/BittensorWorker.Dockerfile
```

Run from the repository root with Docker, Rust and the Bittensor worker SDK available. The host driver was tested with Bittensor 9.12.2 and bittensor-wallet 4.0.1. The isolated workers use Bittensor 10.3.0. Build the node and the two host tools with the same checkout. The commands below choose a temporary build directory. If you already built the matching host binaries, set `SILT_WALLET_BIN` to that `silt-wallet` and keep `silt-custody` alongside it.

```sh
demo_dir=$(mktemp -d)
docker build -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:worker-pilot .
cargo build --locked --release --bins --manifest-path substrate/clients/wallet/Cargo.toml --target-dir "$demo_dir/tools"
SILT_WALLET_BIN="$demo_dir/tools/release/silt-wallet"
python3 substrate/localnet/sdk_subnet_compat.py --image silt-sdk:worker-pilot \
  --wallet "$SILT_WALLET_BIN" --output "$demo_dir/worker.json"
python3 substrate/localnet/compat_axon.py --verify-receipt "$demo_dir/worker.json"
```

The last command independently checks the two signed messages against the participants and the assignment block recorded in the receipt. Replaying the signatures is an offline operation. The live driver also checks finalized weights, custody and payments against the local node. [Worker migration guide](../clients/SUBTENSOR-COMPAT.md)

The SDK v20 run follows the miner through backing the grader and withdrawing its first dividend. It records the owner’s share, stake rounding, raw custody totals, and the blocks where the validator committed and revealed its grade. [SDK v20 run](verified-sdk-v20-worker.json) · [Earlier compatibility run](verified-sdk-subnet-compat.json)
