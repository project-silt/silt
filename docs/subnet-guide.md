# Subnet participation and rewards

A subnet defines a task and pays people to do it. A research group could ask miners to predict a result on held-out data and ask validators to compare their predictions with measurements. The group writes the miner software, grading rule and work protocol. Silt records registrations, scores and alpha balances and settles rewards under the chosen rules. Participants share the chain's security.

For a team that already runs a Bittensor subnet, start with one existing job and follow it from a miner's signed answer to the backer's first alpha withdrawal. The migration guide includes a working Stocktensor example and separate instructions for each role. [Bring a Bittensor subnet to Silt](bittensor-pilot.md)

| Role | What the participant does | Where earnings come from |
| --- | --- | --- |
| Subnet owner | Publishes the task, scoring policy, admission terms and reward split | The subnet's owner share in alpha |
| Subnet miner | Performs the task and sends results by the subnet's work protocol | Miner incentives in that subnet's alpha |
| Subnet validator | Evaluates miners and signs eligible weight updates | A share of validator dividends in that subnet's alpha |
| Subnet staker | Delegates already-held alpha to a subnet validator | A share of that validator's dividends after commission |
| Chain miner or chain validator | Mines PoW blocks during launch or signs NPoS blocks after handoff | SILT for securing the chain. Chain nominators can share their validator's signing rewards. |

The same person can hold several roles. Running a chain node alone does not perform subnet work. Each subnet publishes how a miner obtains assignments, submits answers and finds the software its validators use.

## Grading work on VECTOR

Suppose VECTOR pays miners to answer arithmetic questions. Its worker release defines the input format, a response deadline and the answer format. Graders know the expected answer. They reject missing or invalid responses and translate the accepted results into weights for the miners who supplied them. For four equally valuable questions, answers worth four points and one point can yield a row with weights in a 4-to-1 ratio. Yuma combines the validators’ rows and backing to determine the final distribution.

At the end of a period, compare the miner awards, validator dividends and owner payment with the finalized epoch. Inspect the backer’s redeemable stake before and after that block. This connects a real grading decision to the tokens each participant receives. For signed requests and verified payouts using an external project’s own workers, see the [Stocktensor migration](bittensor-pilot.md#a-working-v11-example-with-stocktensor).

## Who can see the work and the scores?

The subnet chooses how miners and graders exchange work. A team publishing an open dataset can keep its current work protocol. A team handling private inputs can enroll the endpoints, encrypt the connection, and have each side sign the job or answer with its Silt work key. This private channel is opt-in. The miner and grader can still read the data they process. [Private worker connections](../packages/silt-testnet/PRIVATE-WORK-TRANSPORT.md) · [Signed worker messages](../substrate/clients/PRIVATE-WORK.md)

Grades are public by default. The owner of an editable subnet can enable **commit/reveal**. Once it takes effect, graders on every scoring mechanism must commit first. With manual reveal, a validator publishes a hash computed from its scores and a secret random salt. It publishes the scores and salt during the scheduled reveal period. Other validators cannot read its scores from the hash and copy them into a commitment for the same round. They can still see earlier revealed grades. Keep the scores and salt private until reveal. The Silt post-quantum client uses salted commitments. The v37 practice runtime also rejects new drand-encrypted grades at the chain level. A funded relay can still finish a timed commitment that the previous runtime accepted before an upgrade. [Private job and manual grade reveal](../substrate/localnet/verified-sdk-v32-private-worker-link.json) · [Grade submission and reveal](../substrate/clients/TIMED-GRADES.md)

**Child hotkeys** answer a different question. A validator can ask another registered operator to grade on its behalf. The parent's custody key assigns a fraction of its scoring power on that subnet to up to five child hotkeys. The alpha stays staked with the parent. A child that earns a grading permit submits its own scores under the same reveal policy as other graders. The child can retain a published share of the dividends attributable to borrowed scoring power, and the parent receives the rest. These links take effect after the next settled subnet reward period. [Configure and inspect a child hotkey](../substrate/clients/SUBTENSOR-COMPAT.md#child-hotkeys-and-multiple-mechanisms) · [Childkey, dividends and timed reveal rehearsal](../substrate/localnet/verified-sdk-v32-mechanism-children.json)

## Start an epoch subnet

During proof-of-work mining you can prepare your task and grading rules. To register the subnet, wait until the chain finalizes its first nominated proof-of-stake (NPoS) block. [Network launch](launch.md)

The owner chooses an unused alpha ticker, and the chain assigns the subnet its next permanent number, called a **netuid**. Run `./siltcli subnets list` to see the number and ticker together. Teams moving from Bittensor receive their Silt number at registration.

In the checkout CLI, run `./siltcli subnet create-cost` to see whether registration is open and what it would cost. Then run `./siltcli subnet create` in a terminal. Select the owner wallet, enter the ticker and review the registration before signing. Enter at confirmation cancels. The default scoring period is 360 Silt blocks. For the differences from Bittensor's owner start transaction and the measured first payout, see the [owner registration comparison](subnet-owner-parity.md).

For this example, set `SILT_RPC` and `SILT_GENESIS` to the endpoint and genesis hash of a practice network that has passed that milestone. Use funded signing accounts in the same wallet directory. The example assumes the ticker VECTOR is available. Check the registration quote before signing. [Account and network setup](siltcli.md)

```sh
./siltcli subnets list
./siltcli --account owner subnet create VECTOR --mode Yuma --tempo 8 --miner-percent 41 --owner-percent 18 --lot-grains 1000 --max-burn 2
./siltcli --account worker subnet enroll VECTOR
./siltcli --account grader subnet enroll VECTOR
./siltcli subnet epoch VECTOR
```

This creates a subnet with open enrollment, eight blocks per scoring period, a 1,000-grain lot size and a 2 SILT limit on the registration burn. The token starts at zero issuance. Registration adds the VECTOR/SILT trading pair to the Alpha Market. Its order book stays empty until participants place funded bids or asks. The operator can add `--fixed` at creation to freeze the on-chain rules. On an editable subnet, scheduled scoring changes take effect after the current period settles. Teams can change their own off-chain miner software independently.

On the v35 and v36 practice runtimes, a newly created scoring subnet also needs its owner to activate issuance. Run `./siltcli sudo check-start`, enter the netuid from your registration receipt, then run `./siltcli --account owner sudo start` and confirm. Alpha starts accruing in the following block. Wallets receive their share at settlement. The halving clock starts at registration.

**Registration price.** Once the chain opens registration, anyone can submit at any height. The floor is 1 SILT. Immediately after a registration the next price is twice the last price paid. From there the quote falls linearly by that last paid amount every 9,600 produced blocks until it reaches the floor. For example, if someone pays 2 SILT, the next quote starts at 4, reaches 2 after 9,600 blocks and reaches 1 after 14,400 blocks, assuming nobody else registers. A successful registration burns the actual price and pays its separate transaction fee. The signed maximum protects you if another registration raises the price before yours lands.

**Admission.** The CLI example opens enrollment to anyone. The runtime also supports a published fee in SILT or the subnet's alpha and a proof-of-work admission challenge. These terms apply to entrants on that subnet. The code supports bounded on-chain task checks, named review panels and periodic scoring with off-chain task protocols. An owner who needs custom computation can put it in the worker and validator software. [Subnet rule and admission examples](../packages/silt-testnet/SDK-HOLDERS.md)

## Grade work and read the payout

Run `./siltcli subnets list` for the numeric subnet ID and `./siltcli subnets metagraph --netuid "$NETUID"` for its registered slots (UIDs), hotkeys and grading permits. Set `NETUID` to your subnet's number first. Verify the current miner UID against its work key each time a roster changes. Publish the scoring criteria before collecting answers, then run the grader and submit its scores. In this example an eligible grader credits a single miner. Set `MINER_UID` to that miner's number.

```sh
./siltcli subnet validators VECTOR
./siltcli --account grader subnet weights VECTOR "${MINER_UID}=100"
./siltcli subnet epoch VECTOR
```

An ordinary validator registers its work key, builds backing in the subnet’s alpha and checks the metagraph for its permit after settlement. The election uses backing. You can earn a permit without submitting a score first. Until you have the permit, even a score for your own UID is ineligible. On the v36 candidate the designated Yuma owner work key can grade before its first election. Null requires a permit for everyone.

A Yuma subnet with zero issuance and zero stake bootstraps its first populated window by sharing the participant budget equally among admitted UIDs. Each UID gets a share, so open admission can give one person several shares. Earnings from that period can establish the first stake. An owner can also bootstrap through a runtime-checked task before enabling Yuma, as VECTOR did.

| Scoring mode | How it treats grades |
| --- | --- |
| Yuma | Combines stake-backed validator scores for each miner, clips weights above the consensus threshold and uses bonds between validators and miners to determine dividends. Old weights can remain effective until the activity cutoff. A period with no useful scores can still pay validator dividends by stake. |
| YumaLiquid | Uses Yuma with adaptive smoothing of scoring bonds. These bonds record scoring history. The subnet token trades in its usual alpha/SILT pair. |
| Null | The highest-stake eligible UID supplies the miner scores, with an earlier UID winning an equal-stake tie. With no usable row the miner budget is shared equally across registered UIDs. Positive stake receives proportional validator dividends. |

In the initial issuance era, an eligible eight-block epoch has **8 × 0.25 = 2 VECTOR** available. A 41% miner, 41% validator, 18% owner split gives 0.82 VECTOR to the miner budget, 0.82 to the validator budget before commission, and 0.36 to the owner. These are totals for the entire period. Each subnet's block-based schedule has its own age, a 42,000,000-block halving interval and a maximum of 21 million alpha. Burns permanently reduce what exists. An empty roster can let an interval expire. Task-based reward rounds use a single block allowance when accepted.

Look at the epoch payout for actual income. A metagraph emission score is a display metric and can differ from wallet credits, particularly with custom splits. Epoch miner income normally compounds at the miner's own staking destination. A miner can direct future income to a registered validator with `./siltcli subnet set-destination VECTOR "$VALIDATOR"`. Populate `VALIDATOR` with its Silt staking address.

## Back a subnet validator

On the released runtimes, a registered validator can open its staking ledger by publishing a commission. A positive miner reward can also open it. Until the ledger exists, a first delegation to that validator can fail. On the tested v36 candidate a holder’s first funded deposit opens the ledger for an enrolled validator. The validator can then earn a permit at the next election. [First deposit and permit election](../substrate/localnet/verified-silt-v36-validator-election.json) A holder can inspect the validator, stake spendable VECTOR, compare the redeemable amount after a settled period and withdraw VECTOR. The minimum useful amount depends on the share price and integer rounding. A validator's published commission applies across its subnets. The rate in effect when the period opens applies to that period.

```sh
./siltcli --account grader subnet commission VECTOR 10
./siltcli subnet validators VECTOR
./siltcli --account backer subnet stake VECTOR "$VALIDATOR" 0.1
./siltcli --account backer subnet position VECTOR "$VALIDATOR"
./siltcli --account backer subnet unstake VECTOR "$VALIDATOR" all
./siltcli --account backer subnet balance VECTOR
```

The example validator sets a 10% take on its gross dividend. Remaining dividends compound for holders in proportion to their shares, including any stake the validator owns. Use `subnet switch VECTOR "$VALIDATOR" "$NEXT_VALIDATOR" all` to move the backing directly. A withdrawal returns the subnet's own alpha and needs no buyer. The signed transaction still needs a fee. If an epoch payout is delayed, the runtime can release redeemable stake and credit the holder’s outstanding dividend when the period settles. [Paying fees from alpha](alpha-markets.md)

## Pause grading or migrate an existing subnet

For a planned pause, each participating validator can submit `./siltcli subnet weights VECTOR burn=100` on its own account and keep it fresh using `subnet burn VECTOR --until-block HEIGHT`. To resume, submit fresh miner weights. If only some validators vote to burn, the amount burned depends on their backing, the other grades and the scoring policy. Inspect the actual settlement. The owner cannot unilaterally speak for another validator's key. [Mixed-grading rehearsal](../substrate/localnet/GRADED_WORK.md#when-two-subnet-validators-disagree)

Teams using the legacy Bittensor worker stack can keep their Axon, Dendrite and Synapse work protocol and switch supported chain operations to `SiltSubtensor`. The v11 SDK uses application-provided HTTP servers and clients. The [pilot guide](bittensor-pilot.md) covers each integration. On-chain custody and work keys use ML-DSA-65. A worker protocol that authenticates jobs with an sr25519 key needs an authenticated association between that work identity and the Silt UID. Use the Silt receiving address printed by the wallet for native transfers. Current single-mechanism limits are 256 UIDs under Yuma and 512 under Null. Multiple mechanisms share the subnet's capacity. Check `./siltcli subnets uid-limits` on the target runtime. The compatibility guide covers separate coldkeys and hotkeys, commitments, endpoint registration and replacement policy.

Silt compares its scoring kernel against a pinned Subtensor revision. Differences in fees, local alpha custody, the burn target and chain finality matter to a port. The compatibility notes and saved fixtures identify what was compared. [Migration guide](../substrate/clients/SUBTENSOR-COMPAT.md) · [Scoring comparison](../substrate/runtime/src/epochs/UPSTREAM.md) · [Pinned Subtensor source](https://github.com/RaoFoundation/subtensor/tree/24e1fc7b12ea7ce9d390925dac602ba961997824) · [Bittensor consensus documentation](https://www.bittensor.com/docs/internals/consensus)
