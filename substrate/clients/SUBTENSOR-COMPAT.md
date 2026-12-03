# Moving a Bittensor worker to Silt

A subnet using the Bittensor v9/v10 worker stack can keep its existing Wallet, Axon, Dendrite and Synapse work protocol. A v11 team can retain its application-owned transport and test its signing and discovery against Silt. For the full owner, miner, validator and backer workflow, follow the [Bittensor subnet pilot](../../docs/bittensor-pilot.md). Use `SiltSubtensor` for chain reads and signed subnet transactions. It uses the node’s finalized state, Silt transaction fees and the genesis hash you pin. The miner and validator can run in separate processes. The chain signer can run on a different machine.

## Accounts and registration

For existing Silt assets, v31 adds a signed handover of subnet ownership and linked operator custody to an ML-DSA-65 wallet. The accepting operator keeps the UID and validator staking address, then registers its replacement work key. See the [role and balance migration procedure](../../docs/bittensor-pilot.md#move-an-existing-silt-account-to-ml-dsa-65).

New Silt wallets use ML-DSA-65. An operator who already has an sr25519 Bittensor wallet can leave the keys in its keystore. Link the custody account and work account under separate local names. The second command selects the named Bittensor hotkey. Replace the names, endpoint and genesis with your own.

```sh
siltcli --account owner-key wallet link-bittensor --wallet.name research
siltcli --account work-key wallet link-bittensor --wallet.name research --wallet.hotkey worker
siltcli --account work-key wallet show
siltcli --rpc "$SILT_RPC" subnets list
```

The Bittensor address stays the identifier for signed work and appears in the metagraph. Use the **Silt receiving address** for a plain transfer. A v16 Silt CLI sender can also use `bittensor:5…`. Both reach the same Silt balance. A plain, unqualified Bittensor address on an older client refers to a different ledger account. Importing an address never moves funds between chains. A conventional work or spending key has sr25519 security. Chain validators use quantum-resistant keys.

An editable subnet can start with Yuma, admit participants and later change its grading policy. The owner needs SILT for the registration burn. The custody key authorizes the work key, and the work key accepts. For an existing funded subnet these commands use its numeric ID.

```sh
siltcli --account owner-key subnet prepare-hotkey --netuid 1 "bittensor:$BT_HOTKEY"
siltcli --account work-key subnet accept-hotkey --netuid 1 "bittensor:$BT_COLDKEY"
siltcli subnets metagraph --netuid 1
```

Keep the coldkey offline during routine work. The hotkey can publish the axon endpoint and submit grades. The coldkey owns the earned alpha and can replace the work key. A registered position has a stable staking address for backers across that change. A preexisting single-key participant can keep using the original calls.

For an unmodified Bittensor Axon or Dendrite, use an sr25519 work key so peers can verify its messages. A Silt ML-DSA-65 coldkey can authorize that work key using the same two CLI calls above. In that case use the coldkey's ordinary Silt receiving address in `accept-hotkey`. The Python examples below use Bittensor key pairs. For a native Silt backer, `siltcli subnet position` reads its holdings by Silt address.

## Use the Python client

Put `substrate/clients` on `PYTHONPATH`, install Bittensor for the worker, and supply the `silt-wallet` executable for the runtime you use. A worker with an existing `bt.Wallet` can use the object directly. Funding is on the Silt chain. Each key that sends a transaction needs an available fee route.

```python
import os
import bittensor as bt
from silt_subtensor import SiltSubtensor

chain = SiltSubtensor(os.environ["SILT_RPC"], os.environ["SILT_GENESIS"])
wallet = bt.Wallet(name="research", hotkey="worker")
netuid = 1
chain.register(wallet, netuid)  # custody signature, then work-key signature
graph = chain.metagraph(netuid)
uid = graph.hotkeys.index(wallet.hotkey.ss58_address)
print(uid, graph.coldkeys[uid], graph.S[uid], graph.validator_permit[uid])
```

A miner calls `chain.serve_axon(netuid, axon)` with its running Bittensor Axon. A grader can pass the resulting `graph.axons[miner_uid]` directly to a Bittensor Dendrite. On a public-weight subnet, a permitted validator calls `chain.set_weights(wallet, netuid, uids, weights)`. The adapter applies the Bittensor SDK’s u16 weight conversion. Set `lite=False` to read weight and bond matrices. Use `block=<finalized height>` to reproduce a past view. Iterate over `graph.uids` to skip vacated slots.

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

Bittensor's newer v11 SDK groups reads by topic. Silt supports five of those reads through a finalized snapshot. Given the same `chain` and `wallet` as above, both calls below refer to the same block. Supply `block=height` to replay an older one. The stake amount is in the subnet's alpha grains. This interface also exposes subnet memberships, whether commit/reveal is enabled, and its reveal period. The worker rehearsal uses Bittensor 10.3.0 for Axon and Dendrite. [Bittensor SDK migration guide](https://www.bittensor.com/docs/migration)

```python
from silt_reads import SiltReads

snapshot = SiltReads(chain)
hot = wallet.hotkey.ss58_address
uid = snapshot.neurons.uid(hotkey_ss58=hot, netuid=netuid)
position = snapshot.staking.get(wallet.coldkeypub.ss58_address, hot, netuid)
print(snapshot.height, uid, position.rao)
```

## What carries over

| Operator workflow | Silt behavior |
| --- | --- |
| Choose a subnet | Stable numeric netuid or registered ticker. New subnets get their ID at registration. On a chain upgraded from v15, earlier subnets acquire IDs incrementally. IDs belong to the Silt chain. |
| Register and publish work | Independent hotkey and coldkey, registered UID and IPv4/IPv6 axon advertisement. Existing Bittensor work protocols can use the advertised external hotkey. |
| Grade and earn | Owners choose Yuma or Null. Validators can publish weights or use the owner’s commitment policy. They earn commissions and backers earn dividends in the subnet’s alpha. |
| Stake and withdraw | `stake_alpha` and `unstake_alpha` take alpha grains and a Silt staking address. Converting SILT to alpha uses funded asks and a price limit. |
| Move an existing subnet | Register on Silt, publish its rules and enroll participants. The new subnet starts with zero issued alpha. Its balances, UIDs and numeric subnet ID are local to Silt. |

Stock `btcli` and stock `bt.Subtensor` expect Finney’s pallet metadata and transaction format. Use `siltcli` or the adapter for chain operations. A participant leaving frees its UID. The subnet and its orderbook persist. [Protocol comparison](../runtime/src/epochs/UPSTREAM.md)

## Child hotkeys and multiple mechanisms

A registered parent can give up to five children a fraction of its scoring stake. Its coldkey signs the change. The backing alpha stays in its original staking position. Use an enrolled work hotkey in these calls; Silt tracks the relation by the stable operator identity so the same position can rotate its work key.

```python
result = chain.set_children(wallet, netuid=1, hotkey_ss58=parent, children=[(0.25, child)])
if result:
    pending_children, earliest_block = chain.get_children_pending(parent, 1)
success, active_children, error = chain.get_children(parent, 1)
mechanisms = chain.get_mechanism_count(1)
```

A proportion of `0.25` assigns a quarter of the parent's own scoring stake. Each returned child is its current work address. After the next completed subnet reward period the proposal becomes active. `get_children_pending` returns the earliest eligible height, or `([], 0)` when the child list has no pending change. Clearing the list returns an empty list **with a height** until it activates. Pass `block=height` for historical reads. The async client accepts the same calls with `await`. Direct Silt transactions use account nonces. [Upstream SDK childkey calls](https://github.com/RaoFoundation/bittensor/blob/master/bittensor/core/subtensor.py)

The owner of an editable subnet can choose how much of the existing miner and validator budgets goes to each mechanism. For example, these commands assign 70% to mechanism zero and 30% to mechanism one. Once the change takes effect, a grader can score different work in each. Rounding goes to mechanism zero. Each mechanism uses the subnet’s selected Yuma or Null mode.

```sh
siltcli --account owner-key subnet set-mechanisms DUAL 70,30
siltcli subnet mechanisms DUAL
```

Pass `mechid=1` to the Python client’s `set_weights`, `weights`, `bonds` or `metagraph` to work with the second mechanism. The first mechanism uses index zero. On a multi-mechanism subnet its metagraph shows that mechanism’s scores and gross dividends. Use `subnet epoch` for the combined payout after parent and child dividend sharing. For a subnet with two mechanisms, the single shared roster fits 128 UIDs under Yuma or 256 under Null. A ten-block 70/30 localnet example paid 0.717507821 and 0.307492179 DUAL to the two graded miners from the same 1.025 DUAL miner budget. [Finalized payouts, child dividends and reveal](../localnet/verified-sdk-v18-mechanism-children.json)

When a new split lowers the UID ceiling, every occupied UID must fit below it. Seats above the ceiling may have been occupied in the past. The current epoch pays first, then the chain discards those vacant seats. Participants who stay keep their UID, grades and bonds.

## What a migrating operator should check

On Bittensor the UID roster includes miners and validators. Single-mechanism Yuma has a budget of 256 UIDs. With multiple mechanisms the same roster must fit `floor(256 / mechanism_count)`. Null supports 2,500 UIDs. New-subnet registration sets 64 validator permits at creation. These permits confer grading authority on registered participants. They do not reserve 64 otherwise empty slots. [Bittensor UID limits](https://www.bittensor.com/docs/hyperparameters/max-allowed-uids) · [Subtensor subnet initialization](https://github.com/RaoFoundation/subtensor/blob/24e1fc7b12ea7ce9d390925dac602ba961997824/pallets/subtensor/src/subnets/subnet.rs)

| Operational need | Available on Silt | Remaining migration work |
| --- | --- | --- |
| Size a subnet's roster | SDK v18 lets owners set a lower UID ceiling with any admission gate. An owner can increase it up to the mechanism limit or decrease it while every occupied UID still fits. | Administrative trimming and UID compaction for shrinking beneath the highest occupied UID. [Capacity and localnet results](../localnet/SUBNET_COSTS.md) |
| Admit miners when a subnet fills | Owners can require a vacancy or choose lowest-emission replacement with newcomer immunity, a protected owner UID count and the optional Subtensor mature-seat floor. Open, fee and PoW gates work with replacement. `claim-uid` checks the gate and registers atomically. | Adaptive participant registration pricing and targets per interval. [Bittensor admission and immunity](https://www.bittensor.com/docs/hyperparameters/immunity-period) |
| Set the rules for a validator's grades | Owners can set the minimum number of UIDs scored, maximum weight share, minimum version and cooldown. Validators can publish, commit and reveal, or publish a Quicknet-encrypted row for a funded relay. | Subtensor imports the beacon into its runtime. On Silt at least one relay needs the public pulse, a fee route and time to deliver the row. [Silt relay and availability](TIMED-GRADES.md) · [Bittensor weight limits](https://www.bittensor.com/docs/hyperparameters/max-weights-limit) |
| Run more than one scoring system or worker key | Editable subnets can split the miner and validator budgets across up to eight simultaneous mechanisms. Each mechanism keeps its own weights and bonds. A parent can delegate scoring weight to up to five child hotkeys. | All mechanisms on one Silt subnet currently use its selected consensus mode. Child links take effect at the next settled subnet boundary. The stake comes from that subnet’s alpha and the cap on registered UIDs is shared. [Subtensor mechanisms](https://github.com/RaoFoundation/subtensor/blob/24e1fc7b12ea7ce9d390925dac602ba961997824/pallets/subtensor/src/subnets/mechanism.rs) · [Bittensor child hotkeys](https://guides.learnbittensor.org/validators/child-hotkeys) |
| Discover, monitor and recover a production subnet | Ticker, numeric netuid, advertised Axon address, and hotkey replacement under coldkey control. | On-chain subnet identity and contact fields, TLS certificate and Prometheus endpoint advertisement, serving rate limits, and Bittensor-style coldkey succession. Operators relying on those calls need another operational procedure today. [Serving](https://github.com/RaoFoundation/subtensor/blob/24e1fc7b12ea7ce9d390925dac602ba961997824/pallets/subtensor/src/subnets/serving.rs) · [Identities](https://github.com/RaoFoundation/subtensor/blob/24e1fc7b12ea7ce9d390925dac602ba961997824/pallets/subtensor/src/utils/identity.rs) |
| Point existing tooling at a new node | Silt's client covers the core miner/validator path and five v11-style named reads, with pinned finalized snapshots. | Finney pallet and SCALE-call compatibility, wider v11 intent and query coverage, and compatibility testing with an unmodified stock CLI. Pool-based stake conversion has an explicit Silt counterpart through funded orderbook offers. [Bittensor SDK migration](https://www.bittensor.com/docs/migration) |

**Payout deadlines.** SDK v18 indexes each subnet's next reward window. One staking block can settle up to 16 distinct subnets within its available execution and proof budget. In a certified Wasm replay, 100 small subnets all became due together every 50 blocks. Two consecutive bursts paid in full within six blocks of their respective deadlines, alongside an existing Yuma subnet and signed transfers. Large rosters cost more per settlement, and sustained demand can still exceed capacity. [Scheduler tests and operating limits](../localnet/SUBNET_SCHEDULING.md)

For explorers and wallets, looking up every subnet a hotkey has joined currently scans the subnet directory and checks membership. An on-chain reverse index would let the cost track that hotkey's memberships as the chain adds subnets. [Current membership lookup](silt_reads.py)

**Existing networks pin their runtime at genesis.** SDK v18 has run on fresh localnets. In an offline upgrade of populated v17 state, 37 previously available views agreed at every one of the next 18 heights, including the result of selling alpha into an existing bid. Activating new rules on a running chain still requires operators to agree on an upgrade procedure. [Operator upgrade model](../../packages/silt-testnet/SDK-OPERATORS.md) · [v17-to-v18 rehearsal](../localnet/verified-sdk-v17-v18-upgrade.json)
