# Bring a Bittensor subnet to Silt

Port one task before inviting miners. Keep the miner’s job handler, the validator’s scoring rule and the data they exchange. Replace the code that discovers participants, publishes endpoints and sends weights. The new subnet receives its own Silt netuid, roster and alpha token. Each participant starts with a new Silt account. Their Finney balances, stake, UIDs and keys stay on Finney.

## Start here with your own subnet

| Role | What changes on Silt | What to verify |
| --- | --- | --- |
| Owner | Register a subnet after the first finalized NPoS block. Choose its ticker, reward split, admission policy and scoring mode. Publish the Silt network’s genesis hash and the assigned netuid. | The directory lists the subnet, and the finalized registration burned the quoted SILT. |
| Miner | Enroll a Silt work key under a custody key. Advertise the endpoint and use the subnet’s existing protocol to serve jobs. | The grader authenticates the answer and checks that its author still controls the expected UID. |
| Subnet validator | Enroll, obtain a grading permit, discover miners from the Silt metagraph and submit their scores. | The weight transaction finalizes on the intended subnet. The next settled grading period credits the intended miners. |
| Staker | Delegate spendable alpha to the validator’s stable staking address. | Check its commission, record your redeemable amount and compare it after a dividend. Unstake and check your free alpha balance. |

Make a list of the Finney calls your worker, grader and monitoring service use. Silt’s adapter supports registration, metagraphs, endpoint publication, grades and alpha delegation. The v11-style query interface covers five named reads. Applications that publish text commitments, use custom runtime calls or rely on Finney’s indexers need an explicit replacement. Keep each network’s configuration and score database separate during a parallel run. [Adapter coverage by operation](../substrate/clients/SUBTENSOR-COMPAT.md#what-a-migrating-operator-should-check)

## 1. Connect and fund the pilot

The commands below use `./siltcli` from the Silt checkout. With the installed CLI, use `siltcli` from any directory. Set `SILT_RPC` to your node’s endpoint and `SILT_GENESIS` to the independently verified genesis hash of the network you intend to use. Create separate Silt accounts for the owner, each participant’s custody and work keys, and any independent backer. Each participant runs the commands for their own role. [Install the CLI and create an account](siltcli.md)

```sh
./siltcli --account owner wallet create
./siltcli --account owner wallet show
./siltcli status
./siltcli subnets list
```

Silt uses ML-DSA-65 accounts with prefix-42 addresses. Fund the new receiving addresses. The owner needs the registration burn plus a transaction fee. Work keys need fees to enroll, advertise or grade. Start with SILT for fees while the subnet’s order book is empty. A funded bid is required to sell alpha for a fee.

## 2. Owner registers the subnet

Read the current registration price in the finalized supply view, choose an unused ticker and set a maximum burn you are willing to pay. This example uses PILOT, open admission, two grading permits and ten blocks per scoring period. It assigns 41% to miners, 41% to validators and 18% to the owner. [Read a finalized snapshot](developers.md#read-a-finalized-snapshot)

```sh
./siltcli --account owner subnet create PILOT --mode Yuma --tempo 10 --permits 2 --miner-percent 41 --owner-percent 18 --lot-grains 1000 --max-burn 2
./siltcli subnets list
./siltcli subnet epoch PILOT
```

Publish your Silt netuid, ticker, worker software, job format, admission terms and scoring rules. Set `NETUID` in the remaining commands to the number beside PILOT in the directory. The registration creates the PILOT/SILT trading pair. Mining, grading and alpha staking can operate before anyone places an order.

## 3. Miner and validator enroll their keys

Each participant creates a custody account and a work account on their own machine. Set `SILT_COLD_ADDRESS` and `SILT_HOT_ADDRESS` to their respective receiving addresses. The custody account invites the work account. The work key accepts and claims the UID.

```sh
./siltcli --account custody wallet create
./siltcli --account work wallet create
./siltcli --account custody wallet show
./siltcli --account work wallet show
# Fund both addresses before signing the next two commands.
./siltcli --account custody subnet prepare-hotkey --netuid "$NETUID" "$SILT_HOT_ADDRESS"
./siltcli --account work subnet claim-uid --netuid "$NETUID" --coldkey "$SILT_COLD_ADDRESS"
./siltcli --json subnets metagraph --netuid "$NETUID"
```

Save each participant’s UID, hotkey, coldkey and `staking_address` from the finalized metagraph. Backers use the stable staking address. A new Yuma subnet initially has no alpha stake. Its first populated zero-stake period can pay enrolled UIDs and establish backing. Check for positive stake and a grading permit before trying to grade. A bootstrap payout alone tells you nothing about the quality of the miner’s work. [Permits, bootstrap and rewards](subnet-guide.md#grade-work-and-read-the-payout)

## 4. Serve one real task and score it

Keep the subnet’s task format, model and scorer. Publish the miner’s Silt SDK axon with its dedicated ML-DSA-65 certificate authority and TLS name. The validator resolves that binding at a finalized block before opening its authenticated route. The miner accepts jobs signed by a currently permitted validator, and the validator checks the returning miner’s signature against its enrolled work key. [Python SDK](../substrate/clients/SUBTENSOR-COMPAT.md#use-the-python-client) · [Stocktensor adapter](../substrate/localnet/stocktensor_pq_worker.py)

Send a real job, verify its signed answer and run the subnet’s scorer. Reread the finalized metagraph before grading because a UID can change hands. For a public-weight Yuma subnet where a single miner earned the full score, the validator can submit:

```sh
./siltcli --account work subnet weights PILOT "${MINER_UID}=100"
./siltcli subnet epoch PILOT
```

For several miners, submit the actual scored row through `chain.set_weights`. If your scoring pipeline should clear an empty result, use `graph.prepare_weights(..., on_empty="clear")`. The default normalization can assign equal weights when all scores are zero. Subnets using commit/reveal must publish their commitment and deliver the reveal in its window. On Null, the highest-backed eligible validator’s row sets the miner weights. [Scoring modes](subnet-guide.md#grade-work-and-read-the-payout) · [Grade commitments and delivery](../substrate/clients/TIMED-GRADES.md)

## 5. Verify a payout and back the grader

Record the finalized grade transaction, then inspect the next **settled** grading period. A ten-block period in the first issuance era allows 2.5 PILOT. At this split the miner budget is 1.025 PILOT, gross validator dividends total 1.025 PILOT, and the owner earns 0.45 PILOT. Miner awards can compound into their staking position. The validator and its backers share the gross dividend according to stake and commission.

A backer can obtain PILOT by transfer or by buying from a funded ask. Set `GRADER_STAKE` to the validator’s stable staking address. Run these commands on the funded backer’s account, checking the position before and after a settled dividend.

```sh
./siltcli subnet validators PILOT
./siltcli --account backer subnet stake PILOT "$GRADER_STAKE" 0.01
./siltcli --account backer subnet position PILOT "$GRADER_STAKE"
./siltcli --account backer subnet unstake PILOT "$GRADER_STAKE" all
./siltcli --account backer subnet position PILOT "$GRADER_STAKE"
./siltcli --account backer subnet balance PILOT
```

Unstaking returns spendable PILOT. It works with an empty book if the staker has SILT for the transaction fee. Selling PILOT for SILT is a separate order. Before inviting participants, reconcile the owner’s free alpha, the miner’s stake, the validator’s dividends and the backer’s withdrawal at finalized block hashes.

## A working v11 example with Stocktensor

Stocktensor’s miner signs forecasts for three time horizons. Its validator verifies them, compares them with subsequent price observations and produces a weight row. The Silt integration runs the upstream miner and validator with Bittensor 11.1.0. A deterministic price feed and a controlled application clock let a one-week forecast resolve during the rehearsal. This checks delivery, grading and payment. A competitive forecast benchmark needs independent prices and several miners. [Upstream source and worker dependencies](https://github.com/stocktensor/stocktensor-subnet/tree/0bd6b6913620322c631a12f8c22701c486b299c2)

The Silt worker distribution uses the enrolled miner and validator work keys for the request, response, forecast and signed epoch bundle. Its TLS gateways require post-quantum authentication in both directions, and the worker image includes the client for the private chain’s authenticated RPC. The native Stocktensor scorer still determines the weights. The fixture builds price rounds locally for NVDA at one hour, one day and one week. [Worker and independent replay](../substrate/localnet/stocktensor_pq_worker.py) · [Gateway and grading orchestration](../substrate/localnet/stocktensor_pq.py)

### Run the authenticated Stocktensor workers

Use a disposable five-node private network started with the current private launcher. Set `SILT_TESTNET_HOME` to its state directory and `SILT_WALLET_BIN` to the matching host wallet. The host needs Python with the Silt SDK dependencies and OpenSSL 3.5 or newer. The worker build uses the private operator image selected by `SILT_TESTNET_IMAGE` and the pinned Stocktensor revision above. Docker fetches the pinned source only when it needs to build the upstream base or when you request its tests. [Five-node private launcher](../packages/silt-testnet/PRIVATE-NETWORK.md)

```sh
substrate/localnet/build_stocktensor_worker.sh
demo_dir=$(mktemp -d)
python3 substrate/localnet/sdk_stocktensor.py --network "$SILT_TESTNET_HOME" \
  --home "$demo_dir/operators" --wallet "$SILT_WALLET_BIN" --output "$demo_dir/result.json"
python3 substrate/localnet/sdk_stocktensor.py --verify-receipt "$demo_dir/result.json" \
  --wallet "$SILT_WALLET_BIN"
```

The runner provisions and funds fresh accounts on that network, publishes the authenticated miner axon, starts the worker gateways and checks the finalized Silt grade and payout. It also attempts classical-only TLS handshakes and sends an unsigned forecast over an authenticated connection. The replay runs on a disconnected worker container and checks the signed work, score, grade attestation and payout certificate. Each enrolled role keeps its replay journal under the private operators’ directory across worker replacements. The fixture discards its temporary forecast store and certificate authorities after each run. For a persistent deployment, retain the replay journal, manage the certificate authorities and qualify the live price sources.

On the private v37 run, the miner answered all three forecasts. After the runner replaced the miner with an empty application data directory and the same enrolled journal, the miner rejected a previously accepted, still-valid signed job, an unsigned job and an expired signed job. It answered a fresh signed challenge for the same forecast. The validator committed the grade at block 67 and revealed it at 76. At block 87, the owner received 0.54 STOCK and the miner and validator each earned 1.23 STOCK. Three prepare votes and four commit votes verified the payout checkpoint. [Authenticated work, restart checks and finalized payout](../substrate/localnet/verified-v37-private-stocktensor-payout.json)

### Historical Stocktensor v11 reference

The earlier comparison used unmodified upstream Bittensor signatures on the private worker link and separate Silt keys for transactions. Its finalized callback, independent backer and withdrawal exercise are retained in the archived receipt below. The historical runner requires `--historical-reference`. The `--verify-receipt` command recognizes the archived format for offline replay. [Historical worker and identity binding](../substrate/localnet/stocktensor_v11.py)

### What the participants earned

Four chain validators and an observer finalized the first NPoS block at height 33 on this disposable network. The owner then registered STOCK for 1 SILT and paid a separate 0.001 SILT fee. The upstream validator graded three signed forecasts. Its Silt weight transaction finalized at height 64. The period settled at height 70 and issued 2.5 STOCK.

| Participant | Change at settlement |
| --- | ---: |
| Miner’s staking position | +1.025 STOCK |
| Validator’s own position | +1.014207002 STOCK |
| Independent staker’s position | +0.010792998 STOCK |
| Subnet owner’s free balance | +0.45 STOCK |

The staker originally delegated 0.02 STOCK. Its shares were initially redeemable for 0.019999999 STOCK because the share calculation rounds to whole grains. At height 71, the staker unstaked its whole position. Both sides of the STOCK/SILT book were empty before and after the transaction. The free-balance command at height 72 showed **0.030792997 spendable STOCK**, and the position was empty. The staker paid its transaction fee in SILT. [Signed work, finalized grade, balances and unstake receipt](../substrate/localnet/verified-stocktensor-migration.json)
