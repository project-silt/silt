# Subnet participation and rewards

Silt is a fork of Subtensor, so subnets work the way Bittensor users expect, with Silt's own rules for registration, fees and trading. In Silt, every network fee is paid in SILT. No subnet is created at genesis, not even subnet 1: every subnet is registered after launch. Registration opens at launch. [How Silt works](network.md)

A subnet defines a task and pays people to do it in its own token, called alpha. A research group could ask miners to predict a result on held-out data and ask validators to compare their predictions with measurements. The group writes the miner software, grading rule and work protocol. Silt records registrations, scores and alpha balances and settles rewards under the chosen rules. Participants share the chain's security.

For a team that already runs a Bittensor subnet, start with one existing job and follow it from a miner's signed answer to the backer's first alpha withdrawal. [Bring a Bittensor subnet to Silt](bittensor-pilot.md)

| Role | What the participant does | Where earnings come from |
| --- | --- | --- |
| Subnet owner | Publishes the task, scoring policy, admission terms and reward split | The subnet's owner share in alpha |
| Subnet miner | Performs the task and sends results by the subnet's work protocol | Miner incentives in that subnet's alpha |
| Subnet validator | Evaluates miners and signs eligible weight updates | A share of validator dividends in that subnet's alpha |
| Subnet staker | Delegates already-held alpha to a subnet validator | A share of that validator's dividends after commission |
| Chain validator or nominator | Chain validators run nodes and bond SILT. Nominators back them with SILT. | New SILT goes to chain validators for the blocks they make. After commission, each validator's backers share it by stake. |

The same person can hold several roles. Running a chain node alone does not perform subnet work. Each subnet publishes how a miner obtains assignments, submits answers and finds the software its validators use.

## How a subnet grades work

Imagine a subnet that pays people to answer arithmetic questions. Its worker release defines the input format, a response deadline and the answer format. Graders know the expected answer. They reject missing or invalid responses and translate the accepted results into weights for the miners who supplied them. For four equally valuable questions, answers worth four points and one point can yield a row with weights in a 4-to-1 ratio. Yuma combines the validators’ rows and backing to determine the final distribution.

At the end of a period, compare the miner awards, validator dividends and owner payment with the confirmed epoch. Inspect the backer’s redeemable stake before and after that block. This lets you trace a grade through to the tokens each participant receives.


## Who can see the work and the scores?

The subnet chooses how miners and graders exchange work. A team publishing an open dataset can keep its current work protocol. A team handling private inputs can enroll the endpoints, encrypt the connection, and have each side sign the job or answer with its Silt work key. This private channel is opt-in. The miner and grader can still read the data they process.

Grades are hidden until reveal by default: validators first commit to their scores, and the scores become public later. The owner can turn this off. With manual reveal, a validator publishes a hash computed from its scores and a secret random salt. It publishes the scores and salt during the scheduled reveal period. Other validators cannot read its scores from the hash and copy them into a commitment for the same round. They can still see earlier revealed grades. With the timed option, the chain itself opens the scores when the drand beacon publishes its value. No relay is needed. That encryption isn't post-quantum. For a subnet that wants to keep grades secret against future quantum decryption until reveal, use manual commit/reveal and protect the private scores and salt. [Grade submission and reveal (founding software, history only)](../substrate/clients/TIMED-GRADES.md)

**Child hotkeys are switched off.** In Bittensor a validator can hand part of its scoring to child hotkeys. Silt's chain doesn't accept those settings, so a validator grades with its own hotkey.


## Start a subnet

The chain assigns the subnet its next permanent number, called a **netuid**. The chain gives each subnet a symbol from its fixed list, and the owner can switch to another unused one (`siltcli sudo set-symbol`). Choosing your own ticker (1–8 capital letters or digits, starting with a letter; SILT reserved) is being built. Teams moving from Bittensor receive their Silt number at registration. A new subnet starts with Yuma scoring and a split of 41% miners, 41% validators and 18% owner. The owner can change these later with separate transactions. Rules can't be frozen. **Registering doesn't start the subnet.** Until the owner sends `start_call`, it earns no emission and its token can't be staked or traded, and the burned SILT isn't refunded. Silt Wallet can't send `start_call`; use `siltcli hparams start --netuid <number>` (siltcli 2.0.0 is on the release). Once started, the alpha/SILT trading pair is in the Alpha Market, and its order book stays empty until participants place funded bids or asks. Teams can change their own off-chain miner software independently. Subnets are registered with the `register_network` call.

**Registration price and pace.** Two rules limit registration, and No setting can change them. For the first 90 days or so, only a runtime upgrade approved by two of the three steward keys could.

- **One new subnet per day.** The whole network accepts at most one registration every 28,800 blocks (about 24 hours at 3-second blocks). A registration sent too early fails, and nothing is burned. The chain shows when the next registration is allowed, so check that time before you sign.
- **A doubling price that decays.** The floor is 1 SILT. Right after a registration, the next quote is twice the last price paid. It then falls in a straight line, by the last price paid every 201,600 blocks (7 days). It is back at the last price paid after 7 days, reaches the 1 SILT floor after at most 14 days, and never goes below 1 SILT. The formula is max(2 × last paid − last paid × blocks since ÷ 201,600, 1 SILT). If someone pays 1 SILT, the next quote starts at 2 and is back at 1 after 7 days. If someone pays 2 SILT, the next quote starts at 4, falls to 2 after 7 days and reaches 1 after 10.5 days. Each price is burned, with no lock and no refund.

A successful registration burns the actual price and pays its separate transaction fee. The price can change before your transaction lands (for example, someone else registers first), and the Silt registration call takes no maximum price. So check the price (`subnetInfo_getLockCost`) and the next allowed block (`subnetInfo_getNextRegistrationBlock`) right before you send, and use a short-lived (mortal) transaction.

**Admission.** Registering a miner costs a small SILT burn (`burned_register`). There is no proof-of-work option and no mainnet faucet. The price moves with demand and the owner sets its limits. Task checks happen in the subnet's own software.

**Emission.** Each subnet's alpha emission follows a block-height halving schedule by the subnet's age. Prices, stake and votes play no part. A subnet's alpha starts at 0.0125 per block, halves every 42,000,000 blocks of the subnet's age, and has a lifetime cap of 1,050,000 alpha. The public testnet still uses the earlier alpha numbers: 0.25 per block and a 21,000,000 cap. SILT block emission never goes to subnets; it goes to chain validators and nominators. A subnet gets no emission while its owner has registration turned off, and the stewards can also toggle that for the first 90 days or so.

**Subnet profile.** The owner can publish the subnet's public profile: its name, website, GitHub repository, Discord, contact, description and logo. With siltcli 2.0.0, use `siltcli hparams set-identity --netuid N --name "My subnet" --url https://example.org --github-repo https://github.com/org/repo --discord https://discord.gg/invite --contact team@example.org --description "What the subnet does" --logo-url https://example.org/logo.png`. `siltcli sudo set-identity` is the same command. Only the subnet owner's coldkey can set it. The chain replaces the whole profile at once. In a terminal, siltcli asks for any field you leave out; press Enter to keep its current value. In a script, fields you leave out keep their current value. Anyone can read the profile with `siltcli hparams get-identity N`.

## Enroll, grade and read the payout

Miners and validators enroll in the subnet's roster and are assigned numbered slots (UIDs). A validator needs a grading permit before its weights count. Publish the scoring criteria before collecting answers, then run the grader and submit its scores. Verify the current miner UID against its work key each time a roster changes.

A permit controls whose weights are accepted or used under the selected policy. Enrollment alone cannot guarantee grading income. A new Yuma subnet has no stake, and with no stake nobody is paid by the first periods. The owner's share is staked to the owner's hotkey first, and the owner's slot always has a permit, so the owner can give the first grades.

| Scoring mode | How it treats grades |
| --- | --- |
| Yuma | Combines stake-backed validator scores for each miner, clips weights above the consensus threshold and uses bonds between validators and miners to determine dividends. Old weights can remain effective until the activity cutoff. A period with no useful scores can still pay validator dividends by stake. |
| Yuma with liquid alpha | Not a separate mode: an owner setting for Yuma that adapts how fast bonds change. Off by default. |
| Null | The highest-stake eligible UID supplies the miner scores, with an earlier UID winning an equal-stake tie. With no usable row the miner budget is shared equally across registered UIDs. Positive stake receives proportional validator dividends. |

For example, with the shortest period of 1,440 blocks (72 minutes), **1,440 × 0.0125 = 18 tokens** are available on mainnet. A 41% miner, 41% validator, 18% owner split gives 7.38 to miners, 7.38 to validators before commission and 3.24 to the owner. These are totals for the entire period. Each subnet's block-based schedule has its own age, a 42,000,000-block halving interval and a lifetime maximum of 1,050,000 alpha. Burns permanently reduce what exists. The subnet owner can't earn miner rewards: miner rewards for the owner's own hotkeys are burned.

Look at the epoch payout for actual income. A metagraph emission score is a display metric and can differ from wallet credits, particularly with custom splits. Epoch miner income normally compounds at the miner's own staking destination. A miner can direct future income to a registered validator by choosing a staking destination.

## Back a subnet validator

The validator publishes its commission. A holder can inspect the validator, stake spendable alpha in the Silt Wallet, compare the redeemable amount after a settled period and withdraw it. The minimum useful amount depends on the share price and integer rounding. A validator's published commission applies across its subnets. The rate in effect when the period is paid out applies to that period. It is 18% unless the validator changes it. If you unstake before a period is paid, you get no dividend for that period.

The validator keeps a share of its gross dividend as commission (for example 10%). Remaining dividends compound for holders in proportion to their shares, including any stake the validator owns. A holder can move the backing directly from one validator to another. A withdrawal returns the subnet's own alpha and needs no buyer. The signed transaction still pays its network fee in SILT. If an epoch payout is delayed, the runtime can release redeemable stake and credit the holder’s outstanding dividend when the period settles. [Keep a little SILT for fees](alpha-markets.md#keep-a-little-silt-for-fees)

## Pause grading or migrate an existing subnet

For a planned pause, validators can give all weight to the subnet owner's UID. Miner rewards for the owner's hotkeys are burned. Validators keep those weights fresh until the pause ends. To resume, submit fresh miner weights. If only some validators vote to burn, the amount burned depends on their backing, the other grades and the scoring policy. The owner cannot unilaterally speak for another validator's key.

Teams using the legacy Bittensor worker stack can keep their Axon, Dendrite and Synapse work protocol and replace the chain calls with Silt's Python package (`import silt`), which keeps Bittensor's call names. The v11 SDK uses application-provided HTTP servers and clients. The [migration guide](bittensor-pilot.md) covers each integration. On-chain custody and work keys use post-quantum signatures. A worker protocol that authenticates jobs with an sr25519 key needs an authenticated association between that work identity and the Silt UID. Use the Silt address printed by the wallet for native transfers. Current limits are 256 UIDs under Yuma and 2,500 under Null. Multiple mechanisms share the subnet's capacity. The compatibility guide covers separate coldkeys and hotkeys, commitments, endpoint registration and replacement policy.

Silt is a fork of Subtensor and runs its scoring code, with changes for SILT-only fees, order books instead of pools, and emission by block height. [Subtensor source](https://github.com/RaoFoundation/subtensor/tree/24e1fc7b12ea7ce9d390925dac602ba961997824) · [Bittensor consensus documentation](https://www.bittensor.com/docs/internals/consensus)
