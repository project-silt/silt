# Subnet participation and rewards

> **Founding practice software.** This guide uses the founding practice software; it will be rewritten for Silt Wallet v2 and siltcli v2 before launch. Features marked *founding software only* are not in Silt v2 at launch. In Silt v2, every network fee is paid in SILT.

Mainnet is open for mining. Subnet registration opens with Silt v2 at block 400,001. No subnet is created at genesis, not even subnet 1: every subnet is registered after launch (being built). To follow this guide now, start a local Silt network on your computer and use test funds. [Set up a local network with Docker](../packages/silt-testnet/PERSONAL-LOCALNET.md)

**Practice network.** This guide runs on a local network using Silt's founding software, which is what you can run today. Silt v2, the mainnet software from block 400,001, keeps the same ideas (subnets, alpha, staking and an order book per alpha) but differs in some details. Pools never existed on Silt, registration burns SILT, subnets are permanent, and the chain is secured by nominated proof of stake instead of mining. [How Silt v2 works](network.md)

A subnet defines a task and pays people to do it in its own token, called alpha. A research group could ask miners to predict a result on held-out data and ask validators to compare their predictions with measurements. The group writes the miner software, grading rule and work protocol. Silt records registrations, scores and alpha balances and settles rewards under the chosen rules. Participants share the chain's security.

For a team that already runs a Bittensor subnet, start with one existing job and follow it from a miner's signed answer to the backer's first alpha withdrawal. The migration guide includes a local test using Stocktensor’s miner and validator software and separate instructions for each role. [Bring a Bittensor subnet to Silt](bittensor-pilot.md)

| Role | What the participant does | Where earnings come from |
| --- | --- | --- |
| Subnet owner | Publishes the task, scoring policy, admission terms and reward split | The subnet's owner share in alpha |
| Subnet miner | Performs the task and sends results by the subnet's work protocol | Miner incentives in that subnet's alpha |
| Subnet validator | Evaluates miners and signs eligible weight updates | A share of validator dividends in that subnet's alpha |
| Subnet staker | Delegates already-held alpha to a subnet validator | A share of that validator's dividends after commission |
| Chain miner or validator | Mines blocks until block 400,000. From block 400,001, chain validators run nodes and bond SILT, and nominators back them. | The winning miner earns SILT. In Silt v2, new SILT goes to chain validators and nominators, shared by stake. |

The same person can hold several roles. Running a chain node alone does not perform subnet work. Each subnet publishes how a miner obtains assignments, submits answers and finds the software its validators use.

## How a subnet grades work

Imagine a subnet that pays people to answer arithmetic questions. Its worker release defines the input format, a response deadline and the answer format. Graders know the expected answer. They reject missing or invalid responses and translate the accepted results into weights for the miners who supplied them. For four equally valuable questions, answers worth four points and one point can yield a row with weights in a 4-to-1 ratio. Yuma combines the validators’ rows and backing to determine the final distribution.

At the end of a period, compare the miner awards, validator dividends and owner payment with the finalized epoch. Inspect the backer’s redeemable stake before and after that block. This lets you trace a grade through to the test tokens each participant receives. For signed requests and verified payouts using an external project’s own workers, see the [Stocktensor migration](bittensor-pilot.md#a-working-v11-example-with-stocktensor).

## Who can see the work and the scores?

The subnet chooses how miners and graders exchange work. A team publishing an open dataset can keep its current work protocol. A team handling private inputs can enroll the endpoints, encrypt the connection, and have each side sign the job or answer with its Silt work key. This private channel is opt-in. The miner and grader can still read the data they process. [Private worker connections](../packages/silt-testnet/PRIVATE-WORK-TRANSPORT.md) · [Signed worker messages](../substrate/clients/PRIVATE-WORK.md)

Grades are public by default. The owner of an editable subnet can enable **commit/reveal**. Once it takes effect, graders on every scoring mechanism must commit first. With manual reveal, a validator publishes a hash computed from its scores and a secret random salt. It publishes the scores and salt during the scheduled reveal period. Other validators cannot read its scores from the hash and copy them into a commitment for the same round. They can still see earlier revealed grades. The adapter also supports a timed option that uses the drand beacon and a funded relay. For a subnet that wants to keep grades secret against future quantum decryption until reveal, use manual commit/reveal and protect the private scores and salt. [Private job and manual grade reveal](../substrate/localnet/verified-sdk-v32-private-worker-link.json) · [Grade submission and reveal](../substrate/clients/TIMED-GRADES.md)

**Child hotkeys** answer a different question. A validator can ask another registered operator to grade on its behalf. The parent's custody key assigns a fraction of its scoring power on that subnet to up to five child hotkeys. The alpha stays staked with the parent. A child that earns a grading permit submits its own scores under the same reveal policy as other graders. The child can retain a published share of the dividends attributable to borrowed scoring power, and the parent receives the rest. These links take effect after the next settled subnet reward period. [Configure and inspect a child hotkey](../substrate/clients/SUBTENSOR-COMPAT.md#child-hotkeys-and-multiple-mechanisms) · [Childkey, dividends and timed reveal rehearsal](../substrate/localnet/verified-sdk-v32-mechanism-children.json)

## Start an epoch subnet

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

## Grade work and read the payout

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

## Back a subnet validator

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

## Pause grading or migrate an existing subnet

For a planned pause, each participating validator can submit `./siltcli subnet weights VECTOR burn=100` on its own account and keep it fresh using `subnet burn VECTOR --until-block HEIGHT`. To resume, submit fresh miner weights. If only some validators vote to burn, the amount burned depends on their backing, the other grades and the scoring policy. Inspect the actual settlement. The owner cannot unilaterally speak for another validator's key. [Mixed-grading rehearsal](../substrate/localnet/GRADED_WORK.md#when-two-subnet-validators-disagree)

Teams using the legacy Bittensor worker stack can keep their Axon, Dendrite and Synapse work protocol and switch supported chain operations to `SiltSubtensor`. The v11 SDK uses application-provided HTTP servers and clients. The [pilot guide](bittensor-pilot.md) covers each integration. On-chain custody and work keys use ML-DSA-65. A worker protocol that authenticates jobs with an sr25519 key needs an authenticated association between that work identity and the Silt UID. Use the Silt receiving address printed by the wallet for native transfers. Current single-mechanism limits are 256 UIDs under Yuma and 512 under Null. Multiple mechanisms share the subnet's capacity. Check `./siltcli subnets uid-limits` on the target runtime. The compatibility guide covers separate coldkeys and hotkeys, commitments, endpoint registration and replacement policy.

Silt compares its scoring kernel against a pinned Subtensor revision. Differences in fees (SILT only on Silt), local alpha custody, the burn target and chain finality matter to a port. The compatibility notes and saved fixtures identify what was compared. [Migration guide](../substrate/clients/SUBTENSOR-COMPAT.md) · [Scoring comparison](../substrate/runtime/src/epochs/UPSTREAM.md) · [Pinned Subtensor source](https://github.com/RaoFoundation/subtensor/tree/24e1fc7b12ea7ce9d390925dac602ba961997824) · [Bittensor consensus documentation](https://www.bittensor.com/docs/internals/consensus)
