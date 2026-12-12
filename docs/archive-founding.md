# Archive: the founding software

> **Archive.** This page keeps material from the founding (pre-Silt v2) software and its practice networks. Silt v2 does not have the features marked *founding software only*, and every network fee in Silt v2 is paid in SILT. [All archived pages](archive-v1.md)

Before Silt v2, the founding software ran on practice networks that anyone could start on their own computer. The walkthroughs below used the founding command-line tool (`siltcli`), which belonged to that software. They are kept for reference and no longer describe how Silt works.

## Subnet walkthrough on a practice network

### Start an epoch subnet

During mining you can prepare your task and grading rules. On a local chain running the founding software, registration opens after the first finalized block. On mainnet it opens with Silt v2. [The plan](roadmap.md)

The owner chooses an unused alpha ticker, and the chain assigns the subnet its next permanent number, called a **netuid**. Run `./siltcli subnets list` to see the number and ticker together. Teams moving from Bittensor receive their Silt number at registration.

For this example, set `SILT_RPC` and `SILT_GENESIS` to your local network’s endpoint and genesis hash after it reaches that milestone. Use funded signing accounts in the same wallet directory. The commands below create a practice subnet and give its test token the ticker `VECTOR`. Pick another unused ticker throughout if that name is taken. Check the registration quote before signing. [Account and network setup](siltcli.md)

```sh
./siltcli subnets list
./siltcli --account owner subnet create VECTOR --mode Yuma --tempo 8 --miner-percent 41 --owner-percent 18 --lot-grains 1000 --max-burn 2
./siltcli --account worker subnet enroll VECTOR
./siltcli --account grader subnet enroll VECTOR
./siltcli subnet epoch VECTOR
```

This creates a subnet with open enrollment, eight blocks per scoring period, a 1,000-grain lot size (*founding software only*; Silt v2 has no lot sizes) and a 2 SILT limit on the registration burn (*founding software only*; the Silt v2 registration call has no maximum price). The token starts at zero issuance. Registration adds the VECTOR/SILT trading pair to the Alpha Market. Its order book stays empty until participants place funded bids or asks. The operator can add `--fixed` at creation to freeze the on-chain rules. On an editable subnet, scheduled scoring changes take effect after the current period settles. Teams can change their own off-chain miner software independently.

**Registration price and pace (Silt v2, being built).** Two rules limit registration, and both are fixed at genesis. Not even sudo can lower them.

- **One new subnet per day.** The whole network accepts at most one registration every 28,800 blocks (about 24 hours at 3-second blocks). A registration sent too early fails, and nothing is burned. The chain shows when the next registration is allowed, so check that time before you sign.
- **A doubling price that decays.** The floor is 1 SILT. Right after a registration, the next quote is twice the last price paid. It then falls in a straight line, by the last price paid every 201,600 blocks (7 days). It is back at the last price paid after 7 days, reaches the 1 SILT floor after at most 14 days, and never goes below 1 SILT. The formula is max(2 × last paid − last paid × blocks since ÷ 201,600, 1 SILT). If someone pays 1 SILT, the next quote starts at 2 and is back at 1 after 7 days. If someone pays 2 SILT, the next quote starts at 4, falls to 2 after 7 days and reaches 1 after 10.5 days. Each price is burned, with no lock and no refund.

A successful registration burns the actual price and pays its separate transaction fee. The price can change before your transaction lands (for example, someone else registers first), and the Silt v2 registration call takes no maximum price. So check the price (`subnetInfo_getLockCost`) and the next allowed block (`subnetInfo_getNextRegistrationBlock`) right before you send, and use a short-lived (mortal) transaction. On the founding-software practice network, registration has no one-per-day limit and falls by the last price paid every 9,600 blocks.

**Admission.** The CLI example opens enrollment to anyone. The runtime also supports a published fee in SILT or the subnet's alpha and a proof-of-work admission challenge. These terms apply to entrants on that subnet. The code supports bounded on-chain task checks, named review panels and periodic scoring with off-chain task protocols. An owner who needs custom computation can put it in the worker and validator software. [Subnet rule and admission examples](../packages/silt-testnet/SDK-HOLDERS.md)


### Grade work and read the payout

Run `./siltcli subnets list` for the numeric subnet ID and `./siltcli subnets metagraph --netuid "$NETUID"` for its registered slots (UIDs), hotkeys and grading permits. Set `NETUID` to your subnet's number first. Verify the current miner UID against its work key each time a roster changes. Publish the scoring criteria before collecting answers, then run the grader and submit its scores. In this example an eligible grader credits a single miner. Set `MINER_UID` to that miner's number.

```sh
./siltcli subnet validators VECTOR
./siltcli --account grader subnet weights VECTOR "${MINER_UID}=100"
./siltcli subnet epoch VECTOR
```

A permit controls whose weights are accepted or used under the selected policy. Enrollment alone cannot guarantee grading income. A Yuma subnet with zero issuance and zero stake bootstraps its first populated window by sharing the participant budget equally among admitted UIDs. Each UID gets a share, so open admission can give one person several shares. Earnings from that period can establish the first stake. An owner can also bootstrap through a runtime-checked task before enabling Yuma.

| Scoring mode | How it treats grades |
| --- | --- |
| Yuma | Combines stake-backed validator scores for each miner, clips weights above the consensus threshold and uses bonds between validators and miners to determine dividends. Old weights can remain effective until the activity cutoff. A period with no useful scores can still pay validator dividends by stake. |
| YumaLiquid | Uses Yuma with adaptive smoothing of scoring bonds. These bonds record scoring history. The subnet token trades in its usual alpha/SILT pair. |
| Null | The highest-stake eligible UID supplies the miner scores, with an earlier UID winning an equal-stake tie. With no usable row the miner budget is shared equally across registered UIDs. Positive stake receives proportional validator dividends. |

In the initial issuance era, an eligible eight-block epoch has **8 × 0.25 = 2 VECTOR** available. A 41% miner, 41% validator, 18% owner split gives 0.82 VECTOR to the miner budget, 0.82 to the validator budget before commission, and 0.36 to the owner. These are totals for the entire period. Each subnet's block-based schedule has its own age, a 42,000,000-block halving interval and a maximum of 21 million alpha. Burns permanently reduce what exists. An empty roster can let an interval expire. Task-based reward rounds use a single block allowance when accepted.

Look at the epoch payout for actual income. A metagraph emission score is a display metric and can differ from wallet credits, particularly with custom splits. Epoch miner income normally compounds at the miner's own staking destination. A miner can direct future income to a registered validator with `./siltcli subnet set-destination VECTOR "$VALIDATOR"`. Populate `VALIDATOR` with its Silt staking address.


### Back a subnet validator

The validator publishes its commission. A holder can inspect the validator, stake spendable VECTOR, compare the redeemable amount after a settled period and withdraw VECTOR. The minimum useful amount depends on the share price and integer rounding. A validator's published commission applies across its subnets. The rate in effect when the period opens applies to that period.

```sh
./siltcli --account grader subnet commission VECTOR 10
./siltcli subnet validators VECTOR
./siltcli --account backer subnet stake VECTOR "$VALIDATOR" 0.1
./siltcli --account backer subnet position VECTOR "$VALIDATOR"
./siltcli --account backer subnet unstake VECTOR "$VALIDATOR" all
./siltcli --account backer subnet balance VECTOR
```

The example validator sets a 10% take on its gross dividend. Remaining dividends compound for holders in proportion to their shares, including any stake the validator owns. Use `subnet switch VECTOR "$VALIDATOR" "$NEXT_VALIDATOR" all` to move the backing directly. A withdrawal returns the subnet's own alpha and needs no buyer. The signed transaction still pays its network fee in SILT. If an epoch payout is delayed, the runtime can release redeemable stake and credit the holder’s outstanding dividend when the period settles. [Keep a little SILT for fees](alpha-markets.md#keep-a-little-silt-for-fees)


### Pause grading or migrate an existing subnet

For a planned pause, each participating validator can submit `./siltcli subnet weights VECTOR burn=100` on its own account and keep it fresh using `subnet burn VECTOR --until-block HEIGHT`. To resume, submit fresh miner weights. If only some validators vote to burn, the amount burned depends on their backing, the other grades and the scoring policy. Inspect the actual settlement. The owner cannot unilaterally speak for another validator's key. [Mixed-grading rehearsal](../substrate/localnet/GRADED_WORK.md#when-two-subnet-validators-disagree)

Teams using the legacy Bittensor worker stack can keep their Axon, Dendrite and Synapse work protocol and switch supported chain operations to `SiltSubtensor`. The v11 SDK uses application-provided HTTP servers and clients. The [pilot guide](bittensor-pilot.md) covers each integration. On-chain custody and work keys use ML-DSA-65. A worker protocol that authenticates jobs with an sr25519 key needs an authenticated association between that work identity and the Silt UID. Use the Silt receiving address printed by the wallet for native transfers. Current single-mechanism limits are 256 UIDs under Yuma and 512 under Null. Multiple mechanisms share the subnet's capacity. Check `./siltcli subnets uid-limits` on the target runtime. The compatibility guide covers separate coldkeys and hotkeys, commitments, endpoint registration and replacement policy.

Silt compares its scoring kernel against a pinned Subtensor revision. Differences in fees (SILT only on Silt), local alpha custody, the burn target and chain finality matter to a port. The compatibility notes and saved fixtures identify what was compared. [Migration guide](../substrate/clients/SUBTENSOR-COMPAT.md) · [Scoring comparison](../substrate/runtime/src/epochs/UPSTREAM.md) · [Pinned Subtensor source](https://github.com/RaoFoundation/subtensor/tree/24e1fc7b12ea7ce9d390925dac602ba961997824) · [Bittensor consensus documentation](https://www.bittensor.com/docs/internals/consensus)

## Bittensor migration rehearsal

The steps below walked one Bittensor subnet through a disposable founding-software network, with the Stocktensor miner and validator as the worked example.

### 1. Connect and fund the pilot

The commands below use `./siltcli` from the Silt checkout. With the installed CLI, use `siltcli` from any directory. Set `SILT_RPC` to your node’s endpoint and `SILT_GENESIS` to the independently verified genesis hash of the network you intend to use. Create separate Silt accounts for the owner, each participant’s custody and work keys, and any independent backer. Each participant runs the commands for their own role. [Install the CLI and create an account](siltcli.md)

```sh
./siltcli --account owner wallet create
./siltcli --account owner wallet show
./siltcli status
./siltcli subnets list
```

Silt uses ML-DSA-65 accounts with prefix-42 addresses. Fund the new Silt addresses. The owner needs the registration burn plus a transaction fee. Work keys need fees to enroll, advertise or grade. Every fee is paid in SILT, so fund each account with a little SILT. Earning alpha doesn't cover fees.


### 2. Owner registers the subnet

Read the current registration price in the finalized supply view, choose an unused ticker and set a maximum burn you are willing to pay. This example uses PILOT, open admission, two grading permits and ten blocks per scoring period. It assigns 41% to miners, 41% to validators and 18% to the owner. [Read a finalized snapshot](archive-technical.md#read-a-finalized-snapshot-founding-sdk-runtime)

```sh
./siltcli --account owner subnet create PILOT --mode Yuma --tempo 10 --permits 2 --miner-percent 41 --owner-percent 18 --lot-grains 1000 --max-burn 2
./siltcli subnets list
./siltcli subnet epoch PILOT
```

`--lot-grains` sets an order-book lot size, which is *founding software only*. Silt v2 has no lot sizes.

Publish your Silt netuid, ticker, worker software, job format, admission terms and scoring rules. Set `NETUID` in the remaining commands to the number beside PILOT in the directory. The registration creates the PILOT/SILT trading pair. Mining, grading and alpha staking can operate before anyone places an order.


### 3. Miner and validator enroll their keys

Each participant creates a custody account and a work account on their own machine. Set `SILT_COLD_ADDRESS` and `SILT_HOT_ADDRESS` to their respective Silt addresses. The custody account invites the work account. The work key accepts and claims the UID.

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

Save each participant’s UID, hotkey, coldkey and `staking_address` from the finalized metagraph. Backers use the stable staking address. A new Yuma subnet initially has no alpha stake. Its first populated zero-stake period can pay enrolled UIDs and establish backing. Check for positive stake and a grading permit before trying to grade. A bootstrap payout alone tells you nothing about the quality of the miner’s work. [Permits, bootstrap and rewards](subnet-guide.md#enroll-grade-and-read-the-payout)


### 4. Serve one real task and score it

Run the existing miner server. An Axon/Dendrite subnet can keep its Synapse and handlers. A v11 subnet can keep its own HTTP server, client and scorer. Connect those processes to Silt for chain operations. If the worker still signs HTTP messages with a Bittensor key, authenticate the association between that key and the enrolled Silt work key. The Stocktensor example below has both sides sign the mapping for a particular genesis, netuid, finalized roster and UID. An advertised IP address alone does not establish that link. [Python adapter examples](../substrate/clients/SUBTENSOR-COMPAT.md#use-the-python-client)

On the miner’s machine, set `MINER_IP` to its reachable service IP and `MINER_PORT` to the port where its worker is listening. Publish the endpoint with the enrolled **miner work key**. If the worker already publishes its endpoint with `serve_axon`, read back that announcement.

```sh
./siltcli --account work subnet serve-axon --netuid "$NETUID" --ip "$MINER_IP" --port "$MINER_PORT"
```

On the validator’s machine, set `MINER_HOT` to the miner’s public Silt work address. Read the finalized row and compare its hotkey, custody address, IP and port with the miner’s announcement. Then send one job to that endpoint through the subnet’s normal client, verify the signed response and run the scoring rule.

```sh
./siltcli --json subnets metagraph --netuid "$NETUID" |
  jq -e --arg hot "$MINER_HOT" '.neurons[] | select(.hotkey == $hot) | {uid, hotkey, coldkey, axon}'
```

A UID can change hands. Immediately before sending weights, resolve the miner’s UID again and require the endpoint that answered the job. Set `MINER_IP` and `MINER_PORT` on the validator to that verified IP and port. This example gives the full score to one miner on a public-weight Yuma subnet. The `work` account here is the **validator’s** signing key.

```sh
MINER_UID=$(./siltcli --json subnets metagraph --netuid "$NETUID" |
  jq -er --arg hot "$MINER_HOT" --arg ip "$MINER_IP" --argjson port "$MINER_PORT" '
    [.neurons[] | select(.hotkey == $hot and .axon.ip == $ip and .axon.port == $port)]
    | if length == 1 then .[0].uid else error("Miner or endpoint changed") end') &&
  ./siltcli --account work subnet weights PILOT "${MINER_UID}=100"
./siltcli subnet epoch PILOT
```

For several miners, submit the actual scored row through `chain.set_weights`. If your scoring pipeline should clear an empty result, use `graph.prepare_weights(..., on_empty="clear")`. The default normalization can assign equal weights when all scores are zero. Subnets using commit/reveal must publish their commitment and deliver the reveal in its window. On Null, the highest-backed eligible validator’s row sets the miner weights. [Scoring modes](subnet-guide.md#enroll-grade-and-read-the-payout) · [Grade commitments and delivery](../substrate/clients/TIMED-GRADES.md)


### 5. Verify a payout and back the grader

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


### A working v11 example with Stocktensor

Stocktensor’s miner signs forecasts for three time horizons. Its validator verifies them, compares them with subsequent price observations and produces a weight row. The Silt integration runs the upstream miner and validator with Bittensor 11.1.0. A deterministic price feed and a controlled application clock let a one-week forecast resolve during the rehearsal. This checks delivery, grading and payment. A competitive forecast benchmark needs independent prices and several miners. [Upstream source and worker dependencies](https://github.com/stocktensor/stocktensor-subnet/tree/0bd6b6913620322c631a12f8c22701c486b299c2)

Stocktensor’s HTTP requests, responses and audit bundle retain their upstream signatures. Separate ML-DSA-65 keys authorize every Silt transaction. The adapter checks the miner’s Silt-advertised endpoint and its transport-key binding at a finalized block, rereads the roster before grading, and confirms the weight transaction to the running validator only after finality. Stocktensor’s text audit commitment is recorded in the signed off-chain evidence. An application that needs public on-chain discovery of those commitments must supply its own publication mechanism. [Worker integration](../substrate/localnet/stocktensor_v11.py) · [Identity binding](../substrate/localnet/stocktensor_identity.py)

### Reproduce the Stocktensor run

From a clone of the [Silt repository](https://github.com/project-silt/silt), install Docker, Rust and Python 3.12. The host needs the transport wallet package to create disposable Stocktensor keys. The upstream miner, validator and v11 SDK run inside Docker. The script creates fresh accounts, shortens the mining period, waits for four elected chain validators (the founding software's NPoS election, *founding software only*) and an observer to finalize the first block, then funds a separate subnet owner.

```sh
demo_dir=$(mktemp -d)
python3.12 -m venv "$demo_dir/venv"
. "$demo_dir/venv/bin/activate"
python -m pip install 'bittensor-wallet==4.0.1'
substrate/localnet/build_stocktensor_worker.sh --test-upstream
docker build --target default-operator --build-arg SILT_BUILD_ALIGNED_SLOTS=true \
  -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-stocktensor-node .
cargo build --locked --release --bins --manifest-path substrate/clients/wallet/Cargo.toml \
  --target-dir "$demo_dir/tools"
export SILT_WALLET_BIN="$demo_dir/tools/release/silt-wallet"
python substrate/localnet/sdk_stocktensor.py --four-validators --image silt-stocktensor-node \
  --wallet "$SILT_WALLET_BIN" --output "$demo_dir/result.json"
python substrate/localnet/sdk_stocktensor.py --verify-receipt "$demo_dir/result.json" --wallet "$SILT_WALLET_BIN"
```

The run checks canonical block hashes, balances, custody and grade receipts while its nodes are live. After shutdown, the last command rechecks the signed enrollment and forecasts, the grade binding and reward arithmetic. For a long-running port, connect the upstream workers to persistent storage, a real price feed and the public network’s endpoints. Keep the disposable node’s genesis and keys separate.

### What the participants earned

Four chain validators and an observer finalized the first block at height 33 on this disposable network. The owner then registered STOCK for 1 SILT and paid a separate 0.001 SILT fee. The upstream validator graded three signed forecasts. Its Silt weight transaction finalized at height 64. The period settled at height 70 and issued 2.5 STOCK.

| Participant | Change at settlement |
| --- | ---: |
| Miner’s staking position | +1.025 STOCK |
| Validator’s own position | +1.014207002 STOCK |
| Independent staker’s position | +0.010792998 STOCK |
| Subnet owner’s free balance | +0.45 STOCK |

The staker originally delegated 0.02 STOCK. Its shares were initially redeemable for 0.019999999 STOCK because the share calculation rounds to whole grains. At height 71, the staker unstaked its whole position. Both sides of the STOCK/SILT book were empty before and after the transaction. The free-balance command at height 72 showed **0.030792997 spendable STOCK**, and the position was empty. The staker paid its transaction fee in SILT. [Signed work, finalized grade, balances and unstake receipt](../substrate/localnet/verified-stocktensor-migration.json)


## Alpha Market: founding software features

### Lot sizes and the practice-network price example

One SILT and one whole alpha each contain 1,000,000,000 grains of their respective asset. *Founding software only:* at registration the subnet owner chooses the pair's **lot size**, the smallest quantity its order book trades. A lot must divide one whole alpha evenly. A transfer can still use a single grain. Silt v2 has no lot sizes; prices are exact ratios.

For example, on the founding software, suppose GAMMA has a lot size of 1,000 GAMMA grains. A lot is 0.000001 GAMMA. Raw exchange calls sign the price as an integer number of SILT grains **per lot**. Divide that number by the lot size in alpha grains to get the displayed price in SILT per whole alpha. A raw price of 100 means 0.10 SILT per GAMMA. One price tick is 0.001 SILT per GAMMA for this pair.


### Automatic buy plans (founding software only)

Automatic buy plans aren't in Silt v2. Staking rewards are paid in SILT, and anyone who wants to buy alpha regularly can automate it with their own bot. On the founding practice software, a chain staker can sign a plan once to spend a share of future SILT staking income on alpha. For the 1,000-grain GAMMA lot above, this plan reserves 10%, caps the price at 0.10 SILT per GAMMA and caps each purchase at 0.25 SILT. Set up the RPC, genesis and wallet first. [CLI guide](siltcli.md)

```sh
./siltcli subnet set-buy-plan GAMMA 10 --max-price 100 --max-spend 0.25
./siltcli subnet buy-plan
```

The standard interval is 28,800 produced blocks from the first reserved grain. The wallet can stay offline. One due plan executes per block. If another plan has already consumed the affordable asks, the unspent SILT returns to you. The bought alpha becomes spendable. Run `./siltcli --json subnet buy-plan` for the latest fill and refund, or `./siltcli subnet cancel-buy-plan` to cancel and release pending SILT. Selling alpha requires a separate signed trade.


### Path payments (founding software only)

| Exact-receive path payment (*founding software only*) | The payer sells source alpha for SILT and buys another subnet's alpha for the recipient. The payer caps the source amount. The recipient gets the exact destination amount, down to a grain. Destination lot change goes to the payer. |
| Exact-send path payment (*founding software only*) | The payer specifies a whole-lot source quantity and a minimum destination amount. Both legs must have sufficient funded depth. The recipient gets whole destination lots and the payer keeps SILT change too small for the next lot. |

A buy on GAMMA/SILT uses one book. Path payments are not in Silt v2 at launch. In the founding software, a path payment from GAMMA to VECTOR uses two books in the same Alpha Market. It sells GAMMA into bids on GAMMA/SILT, uses the proceeds to buy VECTOR from asks on VECTOR/SILT, then delivers VECTOR to the recipient. If either leg cannot meet the signed conditions, neither leg trades. Stellar's SDEX and its strict-send and strict-receive payments informed this design. [Stellar order books](https://developers.stellar.org/docs/learn/fundamentals/liquidity-on-stellar-sdex-liquidity-pools) · [Stellar path payments](https://developers.stellar.org/docs/build/guides/transactions/path-payments)

### Service invoices and fee sponsors (founding software only)

*Founding software only:* on-chain service invoices with escrow, acceptance and refund, and service fee sponsorship, aren't in Silt v2 at launch. In the founding software, for a one-grain GAMMA invoice, the buyer escrows one GAMMA grain. After checking the delivered result, the buyer signs an acceptance and the provider submits it to release payment. If the deadline passes without settlement, the buyer can claim a refund. The SDK walkthrough includes the provider and buyer commands. [One-grain invoice and refund](../packages/silt-testnet/SDK-HOLDERS.md#buy-a-service-for-one-subnet-grain)

### Order limits and measurement on the practice network

**A better bid can enter even when 1,024 bids are already open.** The new buyer gets the place its price deserves. Every earlier trader keeps their funded order and its original time priority. The same rule applies to asks. At an equal price the oldest order fills first. Prices and order IDs determine placement across the entire book. [Rehearsal and measurements](../substrate/localnet/PAGED_MARKET.md)

Orders are stored in small pages as each pair grows. Adding another page preserves the existing quotes and their escrow. The chain can stop reading once it has found enough liquidity to satisfy a trade. The wallet shows the first page, offers navigation to deeper prices and lists the account's own orders separately. All pages in one view refer to the same finalized block.

A single trade can settle up to **256 standing orders per leg** and examine up to **1,024**. One large ask can fill a purchase in one match. Buying the same quantity from 300 small asks would take at least two executions. Each receives its own price protection. Own quotes can use the inspection budget without providing liquidity. An immediate order can take the available prefix if it meets the signed minimum. Exact payments need both legs to succeed together. A signed call that fails after inclusion can still pay a fee. [Matching rules](../substrate/runtime/src/market.rs) · [Wallet order types](browser-wallet.md)

The book can grow beyond 1,024 orders per side. Each new offer occupies chain storage. Its owner funds the order and pays a transaction fee.

To measure a pair, count individual orders at a finalized block. The displayed depth chart groups orders at the same price, so its row count can be much smaller. Run this Python example on your local chain after registering VECTOR. It reads both sides of the VECTOR/SILT book at the same finalized block. [Connect to a finalized snapshot](archive-technical.md#read-a-finalized-snapshot-founding-sdk-runtime)

```python
height, block = chain.head()
for side in ("Buy", "Sell"):
    page = chain.query({"BookPage": {"asset": list(b"VECTOR"), "side": side,
                        "after": None, "limit": 16}}, block)
    print(height, side, page["total"], page["next"])
```

Operators can track the number of resting orders, the disk space their node uses and how often trades reach the per-execution limit. Several orders can share a price. Trade volume and the number of visible price levels each describe a different part of market activity.


### Implementation notes

The founding SDK guide includes signed order formats and the fields for fees and path payments. The saved depth rehearsal shows funded orders at several prices and finalized trades. For work payments and staking redeemed in the original alpha, see the subnet guide. [Exchange call formats](../substrate/clients/SDK-WALLET.md#funded-offers-and-path-payments-in-sdk-v11) · [Recorded depth rehearsal](../tools/market-ui/verified-depth-repeat.json) · [Founding matching code](../substrate/runtime/src/market.rs) · [Subnet guide](subnet-guide.md)

## Before launch: do not bond

Before Silt v2, the mined chain did not need bonding, and a bond there carried over to Silt v2 as nothing special. People were told not to use `siltcli participate` or bond on that chain and to stake or nominate after Silt v2 launched.
