# Moving a Bittensor worker to Silt

Silt’s subnet client exposes familiar metagraph, registration and grading calls. On a fresh quantum-only Silt network, miners, subnet validators and owners authorize chain operations with ML-DSA-65. A migrating subnet can retain its task format, scoring code and UID-based weights. Its off-chain work protocol needs an explicit way to authenticate the participant behind each Silt UID. [Bittensor subnet pilot](../../docs/bittensor-pilot.md)

## Accounts and registration

Create separate Silt accounts for custody and routine work. Record each receiving address and fund each transaction sender or arrange a fee grant. The owner also needs SILT for the subnet registration burn. Set `SILT_RPC` and `SILT_GENESIS` to the endpoint and genesis hash for your network before sending transactions.

```sh
siltcli --account custody wallet create
siltcli --account worker wallet create
siltcli --account custody --rpc "$SILT_RPC" --genesis "$SILT_GENESIS" subnet prepare-hotkey --netuid 1 "$SILT_WORK_ADDRESS"
siltcli --account worker --rpc "$SILT_RPC" --genesis "$SILT_GENESIS" subnet claim-uid --netuid 1 --coldkey "$SILT_CUSTODY_ADDRESS"
siltcli --rpc "$SILT_RPC" --genesis "$SILT_GENESIS" subnet metagraph --netuid 1
```

Replace `1` with the Silt subnet's numeric ID. The commands assume open admission and a vacant UID. If the owner requires a fee or work proof, use the published admission parameters for `claim-uid`. The custody key can be taken offline after it authorizes the work key. The worker can then publish its endpoint and submit grades. Its custody account controls the resulting alpha, and backers retain a stable staking address through a work-key rotation.

## Use the Python client

Put `substrate/clients` on `PYTHONPATH`, install the Bittensor worker dependencies, and supply the `silt-wallet` executable. Point `SILT_WORK_KEY_FILE` at the file created for the worker. Once the custody account has run `prepare-hotkey`, the Python `register` call below is an alternative to the CLI `claim-uid` command.

```python
import os
from pathlib import Path
from silt_subtensor import SiltSubtensor

chain = SiltSubtensor(os.environ["SILT_RPC"], os.environ["SILT_GENESIS"])
wallet = Path(os.environ["SILT_WORK_KEY_FILE"])
hot = os.environ["SILT_WORK_ADDRESS"]
cold = os.environ["SILT_CUSTODY_ADDRESS"]
netuid = 1
chain.register(wallet, netuid, custody_address=cold)
graph = chain.metagraph(netuid)
uid = graph.hotkeys.index(hot)
print(uid, graph.coldkeys[uid], graph.S[uid], graph.validator_permit[uid])
```

A miner publishes its reachable endpoint with `chain.serve_axon(netuid, axon, wallet=wallet)`. On a public-weight subnet, a permitted validator calls `chain.set_weights(wallet, netuid, uids, weights)` with its Silt work key file. The adapter applies the SDK’s u16 weight conversion. Set `lite=False` to read weight and bond matrices. Use `block=<finalized height>` to reproduce a past view. Iterate over `graph.uids` to skip vacated slots.

**Work messages.** If your Bittensor Axon, Dendrite or application expects sr25519 signatures matching metagraph hotkeys, update that check before running on the new chain. The metagraph now advertises the participant’s Silt work address. A subnet may use ML-DSA-65 to authenticate its own work messages, or define a verifiable binding between a Silt participant and a separate transport key. The adapter publishes endpoint metadata and signs chain operations. It does not create such a binding. Reuse of an off-chain sr25519 key leaves those messages dependent on classical cryptography. To authenticate both legs with the actual enrolled ML-DSA work accounts, the miner and grader can use the optional WorkChannel adapter. [Signed requests, responses and private grading](PRIVATE-WORK.md)

**Historical pilots.** The Stocktensor v28 receipt used linked Bittensor hotkeys on the older `silt-sdk` network. The adapter retains that historical transaction and query format when connected to a supported legacy runtime. See the [historical role handover](../../docs/bittensor-pilot.md#move-an-existing-silt-account-to-ml-dsa-65) for v31. An old pilot key and a new Silt key have separate addresses and balances.

The CLI also exposes `subnet serve-axon`, `subnet set-weights` and the original `subnet weights` command. With manual commit/reveal enabled validators first commit the hash of their graded row and later reveal it with the same salt and version key. Store the salt until the reveal finalizes.

Silt can have vacant UIDs after a miner leaves. A validator can pass its raw scores or the output of the upstream weight helper through `graph.prepare_weights` before signing. It removes vacant targets, keeps the relative scores of the remaining targets, and retains any explicit positive vote for burn UID 65535. With empty or all-zero input it assigns equal weight to enrolled UIDs, as the stock helper does on a full roster. Use `on_empty="clear"` to submit an empty row instead. If the only positive scores target vacant seats, the result is empty. For work spanning several blocks, confirm the miner's hotkey still occupies the graded UID.

```python
targets, scores = graph.prepare_weights(graded_uids, grades, on_empty="clear")
chain.set_weights(wallet, netuid, targets, scores)
```

For accounting, `graph.payout_grains[uid]` gives the miner award plus gross validator dividends credited for that epoch. Under Yuma, `graph.E[uid]` measures the UID’s share of the combined participant budget according to its scores. These numbers can diverge when the owner chooses unequal miner and validator shares. Null uses the actual gross payout for its emission display. Historical epochs settled before v16 have no recorded display metrics. They appear as `NaN` in `E`, incentive, dividend and validator trust. [Subtensor epoch calculation](https://github.com/RaoFoundation/subtensor/blob/24e1fc7b12ea7ce9d390925dac602ba961997824/pallets/subtensor/src/epoch/run_epoch.rs#L1139-L1219)

A worker with an asyncio loop can use `AsyncSiltSubtensor`. Reads use finalized blocks. Writes submitted through one connection enter its signing queue in order. Once the node receives a signed transaction, closing the worker cannot undo it.

```python
from silt_async_subtensor import AsyncSiltSubtensor

async def read_grader(rpc, genesis, netuid, hotkey):
    async with AsyncSiltSubtensor(rpc, genesis) as chain:
        graph = await chain.metagraph(netuid)
        uid = graph.hotkeys.index(hotkey)
        return uid, bool(graph.validator_permit[uid]), graph.S[uid]
```

Bittensor's newer v11 SDK groups reads by topic. Silt supports five of those reads through a finalized snapshot. Given the same `chain` and `wallet` as above, both calls below refer to the same block. Supply `block=height` to replay an older one. The stake amount is in the subnet's alpha grains. This interface also exposes subnet memberships, whether commit/reveal is enabled, and its reveal period. The historical worker rehearsal used Bittensor 10.3.0 for Axon and Dendrite. [Bittensor SDK migration guide](https://www.bittensor.com/docs/migration)

```python
from silt_reads import SiltReads

snapshot = SiltReads(chain)
uid = snapshot.neurons.uid(hotkey_ss58=hot, netuid=netuid)
position = snapshot.staking.get(cold, hot, netuid)
print(snapshot.height, uid, position.rao)
```

## What carries over

| Operator workflow | Silt behavior |
| --- | --- |
| Choose a subnet | Stable numeric netuid or registered ticker. New subnets get their ID at registration. On a chain upgraded from v15, earlier subnets acquire IDs incrementally. IDs belong to the Silt chain. |
| Register and publish work | Independent hotkey and coldkey, registered UID and IPv4/IPv6 axon advertisement. The work address in the new metagraph belongs to the ML-DSA-65 signer. |
| Grade and earn | Owners choose Yuma or Null. Validators can publish weights or use the owner’s commitment policy. They earn commissions and backers earn dividends in the subnet’s alpha. |
| Stake and withdraw | `stake_alpha` and `unstake_alpha` take alpha grains and a Silt staking address. Converting SILT to alpha uses funded asks and a price limit. |
| Move an existing subnet | Register on Silt, publish its rules and enroll participants. The new subnet starts with zero issued alpha. Its balances, UIDs and numeric subnet ID are local to Silt. |

Stock `btcli` and stock `bt.Subtensor` expect Finney’s pallet metadata and transaction format. Use `siltcli` or the adapter for chain operations. A participant leaving frees its UID. The subnet and its orderbook persist. [Protocol comparison](../runtime/src/epochs/UPSTREAM.md)

## Child hotkeys and multiple mechanisms

A registered parent can give up to five children a fraction of its scoring stake. Its coldkey signs the change. The backing alpha stays in its original staking position. Use an enrolled work hotkey in these calls; Silt tracks the relation by the stable operator identity so the same position can rotate its work key.

```python
custody_wallet = Path(os.environ["SILT_CUSTODY_KEY_FILE"])
result = chain.set_children(custody_wallet, netuid=1, hotkey_ss58=parent, children=[(0.25, child)])
if result:
    pending_children, earliest_block = chain.get_children_pending(parent, 1)
success, active_children, error = chain.get_children(parent, 1)
mechanisms = chain.get_mechanism_count(1)
```

A proportion of `0.25` assigns a quarter of the scoring power backed by alpha in the parent's pool. A child cannot pass that inherited power on to a third validator. If the child earns dividends on delegated weight, it keeps its published childkey take on that share and returns the remainder to the parent pool. Each returned child is its current work address. After the next completed subnet reward period the proposal becomes active. `get_children_pending` returns the earliest eligible height, or `([], 0)` when the child list has no pending change. Clearing the list returns an empty list **with a height** until it activates. Pass `block=height` for historical reads. The async client accepts the same calls with `await`. Bittensor uses a chain-defined childkey cooldown and can include discounted TAO in scoring stake. Silt uses the subnet's settlement boundary and its alpha backing. A link grants the child no right to spend the parent’s funds or sign chain-finality votes. [Bittensor childkey rules](https://www.bittensor.com/docs/tx/set-children) · [Bittensor scoring stake](https://www.bittensor.com/docs/guides/validating)

The owner of an editable subnet can choose how much of the existing miner and validator budgets goes to each mechanism. For example, these commands assign 70% to mechanism zero and 30% to mechanism one. Once the change takes effect, a grader can score different work in each. Rounding goes to mechanism zero. Each mechanism uses the subnet’s selected Yuma or Null mode.

```sh
siltcli --account owner-key subnet set-mechanisms DUAL 70,30
siltcli subnet mechanisms DUAL
```

Pass `mechid=1` to the Python client’s `set_weights`, `weights`, `bonds` or `metagraph` to work with the second mechanism. The first mechanism uses index zero. On a multi-mechanism subnet its metagraph shows that mechanism’s scores and gross dividends. Use `subnet epoch` for the combined payout after parent and child dividend sharing. For a subnet with two mechanisms, the single shared roster fits 128 UIDs under Yuma or 256 under Null. On a v32 localnet, a parent delegated its scoring power to a child on a Null subnet. At block 65 one ten-block period paid 0.717507821 and 0.307492179 DUAL to the two miners the child graded, out of a 1.025 DUAL miner budget. The parent received 0.624606197 DUAL in dividends after the child’s take. The owner then enabled commit/reveal. The child committed a timed grade on the second mechanism at block 76 and a separately funded account delivered the reveal at 86 using a recorded beacon pulse. Clearing the child link also took effect. [Finalized v32 payouts and reveal](../localnet/verified-sdk-v32-mechanism-children.json) · [Rehearsal](../localnet/sdk_mechanism_children.py)

When a new split lowers the UID ceiling, every occupied UID must fit below it. Seats above the ceiling may have been occupied in the past. The current epoch pays first, then the chain discards those vacant seats. Participants who stay keep their UID, grades and bonds.

## What a migrating operator should check

On Bittensor the UID roster includes miners and validators. Single-mechanism Yuma has a budget of 256 UIDs. With multiple mechanisms the same roster must fit `floor(256 / mechanism_count)`. Null supports 2,500 UIDs. New-subnet registration sets 64 validator permits at creation. These permits confer grading authority on registered participants. They do not reserve 64 otherwise empty slots. [Bittensor UID limits](https://www.bittensor.com/docs/hyperparameters/max-allowed-uids) · [Subtensor subnet initialization](https://github.com/RaoFoundation/subtensor/blob/24e1fc7b12ea7ce9d390925dac602ba961997824/pallets/subtensor/src/subnets/subnet.rs)

| Operational need | Available on Silt | Remaining migration work |
| --- | --- | --- |
| Size a subnet's roster | Owners can set a lower UID ceiling with any admission gate. An owner can increase it up to the mechanism limit or decrease it while every occupied UID still fits. | Administrative trimming and UID compaction for shrinking beneath the highest occupied UID. [Capacity and localnet results](../localnet/SUBNET_COSTS.md) |
| Admit miners when a subnet fills | Owners can require a vacancy or choose lowest-emission replacement with newcomer immunity, a protected owner UID count and the optional Subtensor mature-seat floor. Open, fee and PoW gates work with replacement. `claim-uid` checks the gate and registers atomically. | Adaptive participant registration pricing and targets per interval. [Bittensor admission and immunity](https://www.bittensor.com/docs/hyperparameters/immunity-period) |
| Set the rules for a validator's grades | Owners can set the minimum number of UIDs scored, maximum weight share, minimum version and cooldown. Validators can publish, commit and reveal, or publish a Quicknet-encrypted row for a funded relay. | Subtensor imports the beacon into its runtime. On Silt at least one relay needs the public pulse, a fee route and time to deliver the row. [Silt relay and availability](TIMED-GRADES.md) · [Bittensor weight limits](https://www.bittensor.com/docs/hyperparameters/max-weights-limit) |
| Run more than one scoring system or worker key | Editable subnets can split the miner and validator budgets across up to eight simultaneous mechanisms. Each mechanism keeps its own weights and bonds. A parent can delegate scoring weight to up to five child hotkeys. | All mechanisms on one Silt subnet currently use its selected consensus mode. Child links take effect at the next settled subnet boundary. The stake comes from that subnet’s alpha and the cap on registered UIDs is shared. [Subtensor mechanisms](https://github.com/RaoFoundation/subtensor/blob/24e1fc7b12ea7ce9d390925dac602ba961997824/pallets/subtensor/src/subnets/mechanism.rs) · [Bittensor child hotkeys](https://guides.learnbittensor.org/validators/child-hotkeys) |
| Discover, monitor and recover a production subnet | Ticker, numeric netuid, advertised Axon address, and hotkey replacement under coldkey control. | On-chain subnet identity and contact fields, TLS certificate and Prometheus endpoint advertisement, serving rate limits, and Bittensor-style coldkey succession. Operators relying on those calls need another operational procedure today. [Serving](https://github.com/RaoFoundation/subtensor/blob/24e1fc7b12ea7ce9d390925dac602ba961997824/pallets/subtensor/src/subnets/serving.rs) · [Identities](https://github.com/RaoFoundation/subtensor/blob/24e1fc7b12ea7ce9d390925dac602ba961997824/pallets/subtensor/src/utils/identity.rs) |
| Point existing tooling at a new node | Silt's client covers the core miner/validator path and five v11-style named reads, with pinned finalized snapshots. | Finney pallet and SCALE-call compatibility, wider v11 intent and query coverage, and compatibility testing with an unmodified stock CLI. Pool-based stake conversion has an explicit Silt counterpart through funded orderbook offers. [Bittensor SDK migration](https://www.bittensor.com/docs/migration) |

**Historical scheduler benchmark.** SDK v18 indexed each subnet's next reward window and could settle up to 16 due subnets in a staking block, subject to its execution and proof budget. In a certified v18 Wasm replay, 100 small subnets all became due together every 50 blocks. Two consecutive bursts paid in full within six blocks of their respective deadlines, alongside an existing Yuma subnet and signed transfers. Large rosters cost more per settlement, and sustained demand can still exceed capacity. [Scheduler tests and operating limits](../localnet/SUBNET_SCHEDULING.md)

For explorers and wallets, looking up every subnet a hotkey has joined currently scans the subnet directory and checks membership. An on-chain reverse index would let the cost track that hotkey's memberships as the chain adds subnets. [Current membership lookup](silt_reads.py)

**Runtime upgrades.** The chain specification selects the upgrade authority at launch. On a steward-enabled chain, the configured signers approve the exact runtime code under the chain’s threshold. Check the active version when migrating a worker or replaying historical state. [Upgrade authorization](../../docs/launch.md#publishing-and-approving-upgrades) · [Historical v17-to-v18 rehearsal](../localnet/verified-sdk-v17-v18-upgrade.json)
