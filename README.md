<img src="assets/brand/silt-logo.png" width="64" height="64" alt="">

# Silt

**[Read the Silt litepaper — what it is and why it was built](OVERVIEW.md)** · [Pilot a Bittensor subnet on Silt](docs/bittensor-pilot.md)

[**Silt documentation**](https://project-silt.github.io/docs/) covers [SILT tokenomics](docs/tokenomics.md), [nodes and mainnet launch](docs/launch.md), the CLI, browser wallet, [Alpha Market](docs/alpha-markets.md) and subnet rewards. The handbook includes a searchable website you can open offline.

[Project website](https://project-silt.github.io/) · [Documentation source](docs/README.md) · [Silt Wallet](https://github.com/project-silt/wallet)

### Get the source

```sh
git clone --recurse-submodules https://github.com/project-silt/silt.git
cd silt
```

The chain, CLI and handbook live here. The pinned wallet source at `tools/silt-wallet` supplies the wallet compatibility tests and documentation references. In an existing clone, run `git submodule update --init --recursive` after pulling changes.

[Mine and stake with siltcli](substrate/clients/MINE-AND-STAKE.md) · [Explore blocks with Polkadot.js Apps](substrate/clients/EXPLORER.md) · [Current audit and launch readiness](docs/review.md)

SDK v20 reserves block capacity for subnet rewards alongside chain staking. A full 512-UID subnet paid three consecutive rounds with 1,024 SILT staking reward recipients on the same chain. You can also unstake alpha while a round is waiting and receive the dividend you earned once it pays. [Testnet capacity and limits](substrate/localnet/SUBNET_SCHEDULING.md#sdk-v20-testnet-capacity) · [Alpha withdrawals](substrate/localnet/READINESS-V18.md#alpha-withdrawals-at-a-round-boundary)

Silt is a universal incentive network. Early participants mine **SILT**, then holders nominate the validators that secure the chain. Each subnet issues its own token, called **alpha**. VEC and EDIT, for example, are alpha tokens issued by different subnets. Participants can use their subnet’s alpha to pay for services and trade it against SILT on a funded order book.

**Run Silt on your own computer.** Use a single personal node to mine the first eight blocks yourself, or run a persistent four-validator testnet with a separate wallet endpoint and a GAMMA practice market. [Personal localnet](packages/silt-testnet/PERSONAL-LOCALNET.md) · [Five-node testnet](packages/silt-testnet/PRIVATE-NETWORK.md)

The full Talisman-based Silt Wallet is available for local testing in Brave and Chrome. Set a wallet password, create a quantum-resistant account, or restore an existing account. The toolbar popup and full-page dashboard share the same keyring. Load the unpacked extension from `apps/extension/dist/chrome-mv3` inside the wallet checkout. [Install the Talisman-based Silt Wallet](https://github.com/project-silt/wallet/blob/main/SILT.md)

[Try the local order-book GUI](tools/market-ui/README.md) to trade with demo funds, inspect a recorded localnet book, or view finalized orders from your own Silt node.

Use `siltcli` to create a wallet, mine, or check whether your validator signed a finalized block. Holders can also list elected validators, nominate one, check earnings and withdraw mature stake. [Operator and nominator guide](substrate/clients/SILTCLI.md)

SDK v11 introduced alpha staking with subnet validators, Yuma and Null scoring, and one-way purchases funded by chain staking earnings. A holder can withdraw that alpha even with an empty order book. Currency conversion requires a funded order. [Watch VECTOR grade work, burn miner rewards during maintenance, and resume payouts](substrate/localnet/GRADED_WORK.md) · [Subnet wallet commands](substrate/clients/SILTCLI.md#subnet-tokens-and-epoch-scoring) · [Five-node results and compatibility](AUDIT.md#subnet-staking-scoring-and-market-audit-30-november-2026)

SDK v18 supports 256 registered participants on a single-mechanism Yuma subnet and 512 on Null. Miners and validators share those slots. Owners can configure admission to a full roster, run several grading mechanisms within one reward budget, and allow parent and child hotkeys to share scoring stake. Use `siltcli subnets uid-limits` to inspect the connected runtime. [Subnet audit and localnet results](AUDIT.md#subnet-admission-payouts-and-operator-compatibility-in-sdk-v18)

**Testnet release candidate 1** passed two five-node Linux ARM64 Docker rehearsals on one machine. In each run, all five nodes agreed on a chain and the first staking block paid once. This repository contains the source and the records of those tests. You can build the node and generate the raw genesis from source. [SDK build instructions](packages/silt-testnet/SDK-OPERATORS.md) · [Release audit](dist/sdk-testnet-rc1-review/README.md) · [Frozen RC1 source](dist/sdk-testnet-rc1/silt-sdk-testnet-source.tar.gz)

The testnet candidate uses the standard Polkadot SDK service, peer network, runtime executor and transaction pool. A prefix-42 wallet with a Silt ML-DSA signer submits SCALE extrinsics to the ordinary Substrate RPC. Subnet owners can open concurrent work for multiple workers. An objective checker rewards correct submissions; a reviewed subnet combines eligible reviewers' signed scores under its published rules. This follows the Finney-era pattern of validators scoring miners. Each Silt subnet controls its scoring and role split within its independent issuance budget. [SDK operator guide](packages/silt-testnet/SDK-OPERATORS.md) · [Release audit](AUDIT.md#independent-testnet-candidate) · [Finney-era Subtensor epoch code](https://github.com/RaoFoundation/subtensor/blob/1f92aa1843bc6065002b8fe8b0beb24bf3020f63/pallets/subtensor/src/epoch/run_epoch.rs#L224-L265)

The historical native host and JavaScript reference ledger remain available for replay and regression testing. [Historical Docker rehearsals](packages/silt-testnet/docker/README.md) · [Historical v8 operator guide](packages/silt-testnet/START-HERE.md) · [Roadmap](ROADMAP.md)

Every token on a new Silt chain has nine decimal places. A **grain** is the smallest unit of the named asset. One SILT grain is 0.000000001 SILT and 1,000 VEC grains are 0.000001 VEC. Wallets can use decimal text such as `parseUnits('0.000001')` to obtain `1000n`, then sign the integer string `'1000'`. The parser rejects excess precision. Bittensor calls its billionth of a TAO a rao. [Wallet conversions](src/units.mjs) · [Bittensor denomination](https://github.com/RaoFoundation/bittensor/blob/master/bittensor/utils/balance.py)

| Role | Work | Payment |
| --- | --- | --- |
| Bootstrap miner (PoW) | Finds a valid block seal and names its payout address | SILT subsidy and transaction fees |
| Chain validator (PoS) | Bonds SILT, verifies blocks and signs finality votes | SILT from block issuance and transaction fees, shared with its delegators |
| Subnet validator (reviewer) | Grades miners’ submissions when a subnet’s policy calls for review | That subnet’s alpha under its published reward split or funded per-ballot fee |
| Subnet miner | Performs the subnet’s assigned work | That subnet’s alpha under its reward split or bounty |

One operator can perform either validator role or both. Each role has its own eligibility and payment rules. A subnet can use an objective checker and pay 100% to miners.

## Run the SDK release candidate

Clone this repository and follow the SDK operator procedure to build the Docker image. The local rehearsal starts four miners and an observer, funds the validator election at height 20, and tests the handoff from mining at block 32 to staking at block 33. Both phases target three seconds per block. Independent operators must authenticate the election hash from their own Silt nodes before enabling finality. [SDK operator procedure](packages/silt-testnet/SDK-OPERATORS.md) · [Holder and subnet walkthrough](packages/silt-testnet/SDK-HOLDERS.md)

## Use the native subnet localnet

**Historical v7 host.** The v7 genesis enables the subnet economy after the anchored PoW-to-NPoS handoff. The following drills create disposable localnet keys, mine from empty genesis, and submit independently signed holder transactions through a public observer. Provide fresh report paths.

```sh
cargo build --locked --manifest-path substrate/node/Cargo.toml
python3 substrate/localnet/subnet_economy.py --node substrate/node/target/debug/silt-node --report subnet-run.json
python3 substrate/localnet/service_payments.py --node substrate/node/target/debug/silt-node --report service-run.json
```

Holders generate a private seed with `silt-node keygen holder.key`. The key file is created with owner-only permissions. Check the prefix-42 address with `silt-node wallet address --key holder.key`. Use a separate holder key for each independent role.

| Holder operation | Command |
| --- | --- |
| Get the transaction schema | `silt-node wallet metadata --genesis spec.json` |
| Quote the live VEC bid depth needed for the fee | `silt-node wallet quote --port PORT --account ADDRESS --asset VEC --min-price PRICE` |
| Preview a specific signed limit set using finalized balances and books, before loading a key | `silt-node wallet preflight --port PORT --account ADDRESS --genesis spec.json --action JSON` |
| Sign the selected call and fee limits offline | `silt-node wallet sign --key holder.key --genesis spec.json --nonce N --action JSON` |
| Submit the resulting SCALE bytes | `silt-node wallet submit --port PORT --scale HEX` |
| Verify inclusion in a finalized block | `silt-node wallet receipt --port PORT --height H --tx-id HASH` |

The quote gives the native fee, subnet grains sold, collateralized fills and SILT change. The lot size is in subnet grains and the price is SILT grains per lot. A book-funded signature includes the asset, minimum price, maximum token debit, optional maximum change and final valid height. The development fee is 1,000,000 SILT grains (0.001 SILT). A validly funded business call that fails in a block consumes this fee and its nonce. An unavailable fee source prevents inclusion. A worker with no coins at all can obtain a one-use fee grant bound to their account, nonce and exact call hash.

The wallet uses ML-DSA-65 and Silt's signed SCALE envelope. The generic SS58 address prefix identifies the account format. Wallet software also needs this signature and transaction format to transact. The native node exposes standard header queries, FRAME metadata, custom transaction metadata, current book quotes and per-height economic state. [Wallet commands](substrate/node/src/wallet.rs) · [Complete signed calls and recorded balances](substrate/localnet/subnet_economy.py)

Preflight reports the finalized height, expected next nonce and exact action. A book-funded payment displays the ticker, quantity in grains and whole-token units, lot price floor, maximum token debit, expected SILT change and signed change cap. For a path payment, the wallet quotes both legs against the bids left after the fee sale. A one-grain service invoice displays its price as 0.000000001 of the named asset. New blocks can change the quote before inclusion. The signature binds the stated limits.

The native echo-service example runs a provider and buyer as separate programs. It uses finalized offers, an authenticated HTTP download, a buyer signature for the verified bytes, and a sponsored refund after expiry. Each process opens its own key file. The localnet drill starts both applications on one machine. An independent-team testnet remains a separate milestone. [Holder service commands](substrate/clients/README.md) · [HTTP service drill](substrate/localnet/service_http.py)

### Staking payouts on the native chain

SDK v14 distributes the full staking subsidy and fees to the validators whose signatures appear in the block’s payment proof and the nominators backing them. Each grain is allocated in proportion to the included backing. When a validator goes offline, the remaining signers and their backers share the full amount. The offline validator and its backers keep their principal. [Runtime payout rule](substrate/runtime/src/sdk/participation.rs) · [Operator guide](packages/silt-testnet/SDK-OPERATORS.md)

The next producer can retrieve a signature the original coordinator missed. A signature that stays unreachable through finalization can still miss payment, which increases the share paid to the other signers and their backers. SDK v13 burned unpaid shares. SDK v12 used the full-distribution rule before vote recovery was introduced. SDK v11 paid all elected backing. [SDK v14 payout test](substrate/localnet/verified-sdk-active-signing-v14.json) · [SDK v13 comparison](substrate/localnet/verified-sdk-fair-signing-v13.json) · [SDK v12 comparison](substrate/localnet/verified-sdk-signer-rewards.json)

### Rehearse the runtime upgrade

For an economy-enabled v7 genesis, `session_upgrade_at` can schedule migration to the v8 session rules. Existing profiles omit it. If the mining handoff is delayed beyond the chosen height, migration waits for the first ordinary transaction-bearing PoS block. The old committee certifies the upgrade. Open orders, service escrows, account nonces and bonded funds carry through it. This is a specific protocol migration selected in the genesis file. The rehearsal runs the node natively and compares its journal with independently executed Wasm blocks.

Build with a Rust toolchain that has the `wasm32v1-none` standard library and linker. From the repository root run the following commands. Each output path refers to the default Cargo target directory.

```sh
cargo build --locked --manifest-path substrate/node/Cargo.toml
cargo build --locked --manifest-path substrate/replay/Cargo.toml
RUSTFLAGS='--cfg substrate_runtime' cargo rustc --locked --release --manifest-path substrate/runtime/Cargo.toml --target wasm32v1-none --no-default-features --features pre-session-upgrade --crate-type cdylib -- -C link-arg=--export=__heap_base
cp substrate/runtime/target/wasm32v1-none/release/silt_runtime.wasm before-upgrade.wasm
RUSTFLAGS='--cfg substrate_runtime' cargo rustc --locked --release --manifest-path substrate/runtime/Cargo.toml --target wasm32v1-none --no-default-features --crate-type cdylib -- -C link-arg=--export=__heap_base
python3 substrate/localnet/runtime_upgrade.py --node substrate/node/target/debug/silt-node --replay substrate/replay/target/debug/silt-replay --predecessor before-upgrade.wasm --successor substrate/runtime/target/wasm32v1-none/release/silt_runtime.wasm --report upgrade-run.json
```

## Run the reference ledger

**JavaScript v9 reference implementation.** The commands below run the local simulator used for protocol regression tests.

Use Node.js 24.8 or later with native ML-DSA-65 support. The demo was tested on Node 26.5.0 with OpenSSL 3.6.3. It uses the Node standard library and runs locally.

```sh
npm test
npm run demo
```

The v9 demo uses a test handoff height of 40 and a reduced stake requirement. Three local replicas mine SILT, record bonds and switch to PoS at block 42. Block 43 registers VEC and EDIT for 1 and 2 SILT. Block 44 settles a VEC trade. Historical demonstrations are available through `demo-v8`, `demo-v7`, `demo-v6` and `demo-v5`.

To save a canonical sequence of blocks and replay it on a fresh ledger, choose a new filename.

```sh
npm run demo -- --save session.json
npm run replay -- session.json
```

Replay checks parent links, transaction signatures, PoW seals and difficulty, PoS certificates and the supply ledger. Pass `--genesis HASH` after the filename to compare the genesis to a trusted value. A journal can end early, so compare its tip to a recent trusted checkpoint when recency matters. The demo generates temporary keys. Saved journals contain public data.

The genesis manifest selects the protocol. Protocols 6–9 start from an empty allocation and bond roster. Earlier journals retain their own genesis, denominations, signatures and monetary rules when replayed.

## Post-quantum accounts and chain authentication

New Silt networks use ML-DSA-65 for every account that signs transactions, including subnet custody and work accounts. Generate a Silt receiving address in the wallet or with `siltcli wallet create`. Historical `silt-sdk` practice chains keep their own genesis and wallet rules. [Account policy and localnet test](docs/review.md#quantum-only-account-authorization)

Wallets and validators use ML-DSA-65, the digital signature scheme standardized in NIST FIPS 204. An address in v5–v8 begins with `pq5_` and commits to the public key with a domain-separated SHA-384 hash. Each authorization includes the 1,952-byte public key and a 3,309-byte signature. A verifier checks the key against the address and verifies the signed purpose and payload. Spending, validator votes, subnet ballots, buyer receipts and authenticated delivery use this path. The v5 genesis enrollment also used signed bonds. Protocols 5–9 use SHA-384 for chain identifiers, block links, reviewed-work commitments, service commitments and subnet admission puzzles. [Account implementation](src/keys.mjs) · [NIST FIPS 204](https://csrc.nist.gov/pubs/fips/204/final) · [Node cryptography](https://nodejs.org/api/crypto.html)

V9 uses a 32-byte account ID derived from the ML-DSA-65 public key and encodes it as a generic Substrate SS58 address with prefix 42. Use `wallet(chain.protocol)` to create a key for that chain, and `transaction(key, chain, nonce, action, fee)` to sign. The hash-only calling convention and parameterless wallet constructor preserve the earlier address format. The address remains the same through mining, staking and trading. Ordinary sr25519 wallets can display the same format, but funds sent to an ordinary wallet's existing address would be unspendable under Silt's ML-DSA verification rule. A Silt-compatible signer must generate the receiving account. The local wire format uses canonical JSON. Standard Substrate wallet signing additionally requires SCALE extrinsics, metadata, RPC and a signer that supports the Silt account type. [Address codec](src/ss58.mjs) · [SS58 registry](https://github.com/paritytech/ss58-registry/blob/main/ss58-registry.json) · [Substrate account format](https://docs.polkadot.com/polkadot-protocol/parachain-basics/accounts/)

Post-quantum security here concerns authorization and integrity under current computational assumptions. A proof of **P = NP** would imply a polynomial-time algorithm can find a valid signature for a chosen message because anyone can efficiently verify a candidate signature of bounded length. Its running time at deployed key sizes could still be impractical. If such an algorithm became practical, forged spending instructions and validator certificates could pass verification. A protocol upgrade to another conventional public signature would face the same problem. [Stephen Cook’s statement of P versus NP, pp. 5–6](https://www.claymath.org/wp-content/uploads/2022/06/pvsnp.pdf)

## Mining SILT and switching to proof of stake

The native mainnet candidate requires four elected validators to start the handoff and keeps mining through at least block 400,000. The [launch guide](docs/launch.md) explains the late-election case and how three validators can continue signing after the switch.

### JavaScript reference model

A fresh v9 genesis has **zero SILT, zero premine and zero validators**. To acquire the first SILT a miner creates a post-quantum payout address and searches for a valid block. Including a mining payout requires no funded account. Rewards mature after the configured number of blocks. A holder can then transfer SILT, lock SILT to stand as a validator candidate, or nominate candidates.

**JavaScript reference miner.** The prototype’s SHA-384 Hashcash miner tries numbers until the block’s hash falls below the target. Each guess is cheap and independent. At the starting difficulty each has a 1-in-4,096 chance of winning. A node can check the winning guess in one try. The winner receives the block reward, and the network adjusts the difficulty every 32 mining blocks. A single Apple M5 core running the local reference miner tried about 1.8 million guesses per second in a short fixed-difficulty test. On a shared network a miner’s expected reward depends on its share of accepted work. [Mining code](src/pow.mjs)

**For a public launch, RandomX is the preferred candidate for home miners.** It gives each guess a small program to run and memory to read. Those tasks fit ordinary processors and reduce the advantage of custom mining hardware. Efficient mining requires roughly 2.5 GiB of available memory. If one person runs ten comparable computers, they still get roughly ten times as many chances as someone running one. [RandomX design and CPU requirements](https://github.com/tevador/RandomX)

A wallet with a “Start mining” button would let a newcomer create an address and begin with zero SILT. Solo mining and an optional decentralized pool would let smaller miners retain control over which blocks they build. These are public-launch design choices. Monero’s P2Pool illustrates how miners can share payouts while building their own blocks. Silt’s implementation today is a local SHA-384 miner. Whoever controls most of the active mining power can dominate block production, and one operator can own multiple wallets or validator keys. [Monero mining options](https://www.getmonero.org/get-started/mining/#p2pool-the-best-of-both-solo-and-pool-mining)

**The JavaScript v9 defaults put the earliest PoS block at 400,001.** The first 400,000 mined blocks issue 100,000 SILT and take about 13 days 21 hours at the three-second target. A miner who has 50 spendable SILT can lock 10 of it to stand as a validator and keep the rest, less the transaction fee, available. Until the handoff, miners continue producing blocks and receive the subsidy. Bonding earns no staking reward during PoW.

A candidate needs 10 SILT of personal stake plus the 0.001 SILT transaction fee. Holders can lock their own SILT and approve up to 16 candidates in one nomination. Each grain can back at most one seat. Tiny positions can have zero backing for a session if every fractional allocation rounds below one grain. The holder retains the locked amount. An election fills up to 16 seats. The minimum self-bond allows someone to stand for election. The support needed to win depends on the other candidates and nominations.

In the v9 reference model, at least four elected keys must sign the same handoff block. **Signing stake** is the sum of the elected backing behind the keys that actually sign. It includes their own SILT and the portion of other people's nominations assigned to them. In the reference ledger, the total signing must reach 25,000 SILT and strictly exceed two thirds of the total backing of the elected set. These are bootstrap settings to test. If the threshold is missed, mining continues. Each subsequent session lasts 7,200 produced PoS blocks. Its roster and backing stay fixed through the final block of that session. [Election](src/npos.mjs) · [Staking and rewards](src/stake.mjs)

The first accepted PoS block anchors the terminal PoW parent and pays the subsidy for its own height once. The ledger reconciles PoW and PoS issuance with the exact cumulative allowance through the current height. Mining coinbases can mature during PoS. Subnet registration opens on the next block. A partition can still leave nodes with different terminal histories or a split vote. [Consensus and accounting](src/chain.mjs) · [Handoff audit](AUDIT.md)

### One chain clock for blocks, transfers and trades

**Silt targets one block every three seconds in both phases.** During PoW, three seconds is the average time between accepted mining blocks. Any one block can arrive early or late. During PoS, validators have a scheduled chance to certify a block every three seconds. At that pace, one day has 28,800 blocks. Each order, its fills and its fee settle together in the block that includes it.

The block timestamp has one-second resolution. Three ticks make one target block interval. Slots without a block leave height unchanged. A genesis manifest records both timings and the handoff height. Its block target must divide the nominal 126,000,000-second era and span at least two timestamp ticks. Older v7 and v8 manifests specifying 30-second block targets still replay at that cadence.

The local demo uses simulated slot times. Actual propagation, competing blocks, missed slots and finality under independent operators have yet to be measured.

### Bringing up a Substrate localnet and testnet

**Historical v5 and v6 host.** These instructions reproduce earlier handoff experiments. Current operators should use the SDK release procedure above.

The Rust host runs a native FRAME runtime, maintains Substrate V1 tries, and verifies SCALE headers, SHA-384 mining seals and ML-DSA-65 quorum certificates. Peers exchange signed blocks over loopback, maintain separate journals, and re-execute the chain on import or restart. The SDK's sequential Phragmén election selects validators from actual bonded and nominated mining rewards. [Node](substrate/node/src/chain.rs) · [Runtime](substrate/runtime/src/lib.rs) · [Election](substrate/election/src/lib.rs)

#### Running the v6 handoff

Use `"anchored_launch": true` with a positive `bootstrap_height` in a fresh chain spec. Leave the older `pow_bootstrap_recovery` and `bootstrap_ratification` options disabled. Before the minimum height everyone can mine, transfer or bond. From that height onward the first block with enough bonded signers and backing becomes the election candidate. PoW keeps paying its ordinary subsidy throughout any delay. For the test settings 20/24/32, an election at 20 leads to the first staking block at 33. An election at 23 moves it to 36. [Runtime election rules](substrate/runtime/src/lib.rs)

There is one operator decision during launch. Compare the first funded election’s genesis, height and complete hash across independently operated nodes on the connected mining network. Each operator can inspect the local candidate at `GET /launch-anchor` and verify the underlying block and stake. If operators see different elections, keep mining and reconcile the mining histories before publishing a common hash. A group that chooses its own hash establishes a separate trust root. The ability to choose the launch history carries influence over which bonded accounts enter the first election.

Once the operators agree, configure the verified `HEIGHT:HASH` on one matching node using `--launch-anchor` or authenticated `POST /launch-anchor/HEIGHT/HASH`. Its `GET /launch-manifest` exports a small public JSON file containing the genesis, election height and block hash. Distribute this file through the authenticated release channel agreed by the operators. Running nodes can install it with authenticated `POST /launch-manifest`. New nodes can use `--launch-manifest FILE`. Each node saves that choice, checks the chain and follows the remaining transition automatically. Transactions, addresses and balances stay on SILT. [Launch checks](substrate/node/src/chain/trust.rs)

During the handoff, validators with enough voting weight can advance a stalled checkpoint to another voting round using signed messages. Local elapsed time triggers a request to retry. A quorum still has to certify each checkpoint before the next stage can finalize. If quorum is offline, mining can continue provisionally and nodes report their last certified block. Rewards on discarded mining branches leave the ledger when nodes adopt the certified history. [Round synchronization](substrate/node/src/agreement/pacemaker.rs)

Run the partition and payout checks from the repository root with Rust and Python 3. Use a fresh output path. The drill creates its own keys and stops its nodes on completion.

```sh
cargo build --locked --manifest-path substrate/node/Cargo.toml --target-dir substrate/node/target/v6
python3 substrate/localnet/anchored_handoff.py --node substrate/node/target/v6/debug/silt-node --report anchored-result.json
```

#### Replaying the v5 handoff

In the native v5 localnet, miners can bond SILT or nominate a candidate. Each node runs the same election on the bonded and nominated balances recorded at block 20. While two competing histories have only preliminary votes, verified mining work decides which election to follow. [Runtime election](substrate/runtime/src/lib.rs) · [Durable votes](substrate/consensus/src/checkpoint/journal.rs)

If the shorter mining history already has a certified checkpoint, the group with more mining work can recognize it. Its nodes verify the other group's election and checkpoint, then collect a separate signed approval from **more than two thirds of their own elected backing**. A returning node can retrieve that approval from a peer and verify it against its own election. A node always preserves a checkpoint it has already finalized. [Recovery protocol and limits](AUDIT.md#native-v5-recovery-after-one-side-finalizes) · [Peer implementation](substrate/node/src/recovery.rs)

The elected validators certify mined block 22 and the successor election at mined block 24. The successors certify the last mining block at 32 and the first staking block at 33. The nodes verify the certificates locally. A certificate on an existing mining block preserves its hash and payout. These short test heights are genesis parameters. [Block verification](substrate/node/src/chain.rs) · [Network voting](substrate/node/src/agreement.rs)

Run the following commands from the repository root with Rust and Python 3 on macOS or Linux. The tested Rust toolchain was 1.100.0. The scripts create disposable nodes on loopback and stop them on completion.

```sh
cargo build --locked --manifest-path substrate/node/Cargo.toml --target-dir substrate/node/target/v5
python3 substrate/localnet/certified_bootstrap.py --node substrate/node/target/v5/debug/silt-node --report certified-election-result.json
```

The drill sets `"bootstrap_height": 20`, `"pow_bootstrap_recovery": true` and `"bootstrap_ratification": true` in a fresh genesis. It disconnects the network after block 19. One group finalizes staking block 33 and the other mines to 38. It checks missing votes, reconnection, recovery from disk, and the first staking payout. It repeats the experiment with the sides reversed. Supply a new path for each report. The `--legacy-v4` option reproduces the earlier stall. For the case where both islands have only preliminary votes, run `bootstrap_partition.py --recover --ratification` with the same node and a fresh report path. [Certified election drill](substrate/localnet/certified_bootstrap.py) · [Preliminary vote drill](substrate/localnet/bootstrap_partition.py)

For a v5 launch rehearsal, pass `--guard-elections` to each miner. A guarded miner waits at the parent of a scheduled election if the candidate block would freeze a committee with insufficient stake. A late bond can then enter that same election block. Read `/status` for the projected or frozen stake and thresholds. Other miners can still publish an underfunded block under v5 consensus rules. [Guard drill](substrate/localnet/election_guard.py)

A non-mining holder can use a keyed node to queue a transfer, bond or nomination during PoW. Peers exchange eligible signed transactions with their miners. `POST /transaction` accepts a single genesis-bound SCALE-encoded signed action. Local operator endpoints such as `/transfer/<grains>/<account-hex>` and `/bond/<grains>` require the control token. On v5 the host declines new staking requests that cannot participate in a remaining election. Profiles v2–v6 have empty PoS bodies. In v7 and v8 the transaction pool stays open after the first staking block. [Holder drill](substrate/localnet/holder_bootstrap.py) · [Pool implementation](substrate/node/src/chain/pool.rs)

Returning operators who recorded a finalized hash can supply `--trusted-finalized HEIGHT:HASH` on a fresh node. It checks the hash, executes the history, and verifies finality before publishing that chain. It saves the pin across restarts. Learning a hash from the same unknown peer being checked provides no independent assurance. This option is unnecessary for the initial election. The canonical database retains the filename `chain.scale`; the updated host stores blocks and pending transactions in SQLite. Opening a legacy SCALE snapshot for replay leaves its bytes untouched. The first write migrates it and retains `chain.scale.legacy`. Stop the node before copying its full base directory, including the signing journal and any saved checkpoint. Use one active journal per key across failover. [Database layer](substrate/node/src/chain/storage.rs) · [Checkpoint verification](substrate/node/src/chain/trust.rs)

For independently operated machines, use the same genesis, distinct validator keys, separate data directories and the agreed launch manifest. The private operator port binds to `127.0.0.1`. Set `--peer-listen 0.0.0.0:30333` to enable a separate peer port. For IPv6 use a bracketed address such as `--peer-listen '[::]:30333'`. Include remote addresses in `--peers peer-b.example:30333,peer-c.example:30333`. Each host resolves its configured names at startup and supports up to 64 distinct socket addresses. Numeric ports still connect to local peers. The remote listener accepts synchronization, voting, transaction gossip and signed transaction submissions. It uses plain HTTP. Operators who require encrypted transport can use a private network or an authenticated tunnel to the peer port. The IPv4/IPv6 drill used two local processes. [Peer implementation](substrate/node/src/peers.rs) · [Transport drill](substrate/localnet/verified-peer-transport.json)

The same binary also replays v2 chains. Omitting `bootstrap_height` selects the original profile. The **v2 partition drill** freezes four validators and their voting weight at block 24 and cuts links after block 31. Both scenarios compare seven canonical histories and independently check the payouts. [V2 partition drill](substrate/localnet/checkpoint_partition.py) · [Recorded v2 partitions](substrate/localnet/verified-partition.json)

The **outage drill** stops two validators and restarts them at different times. A seventh peer joins with an empty database. The drill checks every canonical header, state root, account ledger and subsidy, as well as mining seals and rejection of mining after finality. Either drill accepts `--report NEW_FILE` and stops its peers by default. [Outage drill](substrate/localnet/handoff.py) · [Historical v1 run](substrate/localnet/verified-handoff.json)

To keep a fresh outage run open for inspection, pass `--work-dir substrate/localnet/.runs/my-run --keep-open` to `handoff.py`. Its `peers.json` lists local endpoints. Open the observer’s `/status` page or query `chain_getHeader`, `chain_getBlockHash` and `chain_getFinalizedHead` by JSON-RPC at its root. The supervisor pauses production on success. Write `resume`, `pause` or `stop` to the run directory’s `command` file. Paused peers keep serving queries. The directory contains disposable private keys and is excluded from Git. [Read-only RPC](substrate/node/src/rpc.rs)

Every v2 checkpoint vote commits to the genesis hash, the block 24 election snapshot and the first PoS height. A validator re-executes the proposed mining history and checks the proposed PoS child's state root before signing. A decision needs separate prepare and commit quorums, each with strictly more than two thirds of the frozen backing and the configured minimum stake and signer count. Later rounds preserve the highest prepared certificate reported by a quorum. The protocol assumes that honest nodes share the same election snapshot and have enough eligible backing at that height. A split that produces competing snapshots can still strand the handoff or create independent electorates. The v2 wire format and genesis are for fresh localnets. [Checkpoint verifier](substrate/consensus/src/checkpoint.rs) · [Network voting](substrate/node/src/agreement.rs) · [Audit](AUDIT.md)

The first staking block settles the handoff. On v7 and v8 every subsequent proposal commits to its signed transaction list, including an empty list. Validators replay that exact list before preparing its header. Conflicting transaction orders use the same durable prepare, commit and retry protocol as the handoff. V7 retains its original electorate. V8 enables a new election every 16 staking blocks with `"sessions": true` in an economic genesis. The outgoing committee certifies the boundary and earns that block’s payout. The next block needs the elected successor committee. [Node verification](substrate/node/src/chain.rs) · [V7 split](substrate/localnet/verified-v7-transaction-finality.json) · [V8 session turnover](substrate/localnet/verified-v8-transaction-turnover.json)

| JavaScript v9 default parameter | Value |
| --- | ---: |
| Precision | 1,000,000,000 grains per token |
| Lifetime issuance ceiling | 21,000,000 SILT and 21,000,000 tokens separately for each subnet |
| PoW and PoS block targets | 3 seconds each (28,800 blocks per day at target) |
| Initial native subsidy | 0.25 SILT per block |
| Halving interval | 42,000,000 produced blocks |
| PoW reward maturity | 12 blocks (36 seconds at target) |
| Earliest handoff | First PoS block at height 400,001, subject to validator readiness |
| Initial PoS readiness | At least 4 elected signing keys covering 25,000 SILT or more and strictly over two thirds of elected backing |
| Minimum validator self-bond | 10 SILT |
| Withdrawal after unbonding | In PoW, after 100 blocks. In PoS, after the current session ends plus 100 blocks |
| Base transaction fee | 0.001 SILT |
| First-era subnet allowance | 0.25 of its own token per block with accepted work |
| Subnet creation burn | 1 SILT at opening and as the permanent minimum |
| Earliest next subnet creation | Another transaction in the same block |
| Registration price reduction interval | 9,600 produced blocks (eight hours at target) |

### Issuance, burns and block time

Bitcoin halves its subsidy every 210,000 blocks with a ten-minute mining target. At Silt’s three-second target the corresponding era is 42,000,000 produced blocks. Silt has an empty genesis. Paying heights 1 through 42,000,000 each issue 0.25 SILT. Height 42,000,001 issues 0.125 SILT. Each further halving discards fractional grains. Summing all 28 positive eras gives **20,999,999.454 SILT** in scheduled gross issuance under the default configuration. Registration burns affect outstanding supply. The PoS handoff, missing a slot and burns do not reset the halving counter. [Issuance arithmetic](src/emission.mjs) · [Bitcoin parameters](https://github.com/bitcoin/bitcoin/blob/master/src/kernel/chainparams.cpp) · [Bitcoin block subsidy](https://github.com/bitcoin/bitcoin/blob/master/src/validation.cpp)

Each subnet has its own age in base-chain blocks. Its registration block is age one. Accepted work can claim one subsidy for that height. Idle heights age the subnet and their payouts lapse. This gives each subnet the same lifetime ceiling, even when two subnets launch at different heights.

In the historical JavaScript v9 reference, the ledger apportions the PoS subsidy and fees across parent stake with the D’Hondt method, then pays each signer's entitlement to that validator and its delegators. The shares attributable to absent validators burn. A registration permanently burns its SILT charge. Over an interval, existing supply falls if total burns exceed gross issuance. The accounting identities are `gross block issuance = PoW issuance + PoS issuance` and `existing supply = genesis + gross block issuance − all burns`. Existing supply includes locked and immature balances. Registering a subnet cannot reopen the issuance cap or delay a halving.

## Subnet registration and work

**Registration opens in the child of the first PoS block.** Anyone with sufficient funds can then register an available ticker, including immediately after someone else in the same block. The opening price and permanent minimum are 1 SILT. Starting at the floor, successive registrations in the same block burn 1, 2, 4 and 8 SILT. The ordinary transaction fee is separate.

After a successful burn of `P` grains, the price starts at twice `P` and falls linearly per produced block by `P / 9,600` grains, rounding the final quote upward and stopping at 1 SILT. At target pace, eight hours of inactivity brings the price back to the last amount paid. After a 1 SILT burn, the price is 2 immediately, 1.5 after four hours and 1 after eight. A fresh registration restarts decay from its actual burn. Wallets can call `registrationTermsAtHeight` and sign a maximum burn. The default maximum is 1 SILT. Historical v8 manifests still enforce their own cooldowns. [Pricing](src/registration.mjs) · [Compatibility audit](AUDIT.md)

**There is no configured maximum number of subnets.** VEC, EDIT and LAB are example tickers. Any funded account can register another available ticker. Each must be unique, start with an uppercase letter and contain 2–12 uppercase letters or digits. The ticker format gives the prototype a finite namespace. Each new token starts at zero supply with its own 21-million cap. Per-block execution limits, fees and storage affect how many registrations the network can process.

The owner publishes a policy, a governance choice and the miner, subnet-validator and owner shares. Shares are in basis points totaling 10,000. VEC pays 100% to the miner. In the v5 service demo EDIT splits the slot’s 0.25 EDIT into 0.125 for the miner, 0.0625 for each of two reviewers and zero for the owner. A subnet can also pay an owner share. Splits apply to newly issued tokens. An existing-token bounty paid by a requester through the owner goes to the assigned worker in full. The base chain’s SILT rewards follow their own staking rules.

| Policy | What participants can inspect and verify |
| --- | --- |
| `dot` | A versioned, built-in integer dot-product checker recomputes the assigned result. |
| `program` | The actual expression tree is public on chain. An owner can compose arithmetic, comparison and min/max operations on up to 32 integer inputs. The evaluator checks at most 127 nodes, 12 levels deep, and signed 128-bit intermediate results. Input-specific overflow rejects the assignment before escrow. An objective checker pays miner and/or owner shares. There are no subnet reviewer ballots to pay. [Checker language](src/checker.mjs) |
| `review` | The owner publishes rule text, its SHA-384 digest in v5–v9, reviewer keys and the required majority. Reviewers receive the task and artifact off-chain and sign a verdict bound to both the assignment and submitted digest. On acceptance, the validator share goes to actual voters, including a timely dissenting voter. |

A `fixed` subnet pins its policy and split at registration. An `owner` subnet can publish a replacement while idle or freeze permanently. Both operations reference the expected version. Assignments on an editable subnet also pin the policy version. Every change is visible in the signed journal. Owners cannot rewrite an accepted payout, confiscate balances, or reprice a provider’s signed service offer. Immutability here is relative to the base protocol. Off-chain reviewers still have discretion under a fixed rubric.

Miner admission is a subnet rule. The default `{kind: 'open'}` lets the owner assign any eligible worker. An owner can choose `{kind: 'fee', asset: 'SILT', amount: '10000000', capacity: 16}` for 16 paid slots at 0.01 SILT each, use its own ticker for a fee in subnet grains, or choose `{kind: 'pow', bits: 20}` for a miner admission puzzle. A miner signs `registerMiner` for the subnet and policy version, with a `proofNonce` for a puzzle. The fee transfers to the subnet owner. Registering a new subnet always burns the separate, protocol-defined SILT registration charge. Neither admission fees nor proofs grant base-chain voting power.

A fixed subnet charging in its own token starts with zero issuance and needs an eligible public `bootstrapMiner` at launch to earn the first units. An editable subnet can instead change admission later. Admitted miners keep their slots through policy changes and can leave when their assignment finishes or expires. The owner still assigns the work. These are supported rule types in the prototype. More general subnet execution would require a bounded runtime. [Miner admission](src/admission.mjs)

Each subnet has one live assigned task. Its deadline is inclusive and at most 4,096 blocks from opening. Acceptance distributes that height’s allowance, at most once per subnet per block. Role-level grain rounding uses the difference between cumulative entitlements before and after the payout under the current split. Rejected or expired assignments refund the bounty. An owner holding the subnet’s alpha can escrow a fixed fee per ballot in alpha grains (`reviewFeeSubnet`). A timely ballot earns this fee for either verdict. Unused tokens go back to the owner. A new subnet can begin with emission shares alone.

An owner can choose one reviewer and run its own scoring process or name a committee. Any externally evaluated AI or human task can use that route. Participants can inspect the published policy and decide whether they trust its operators. The chain can enforce a vote, payment or bounded program, while the quality of an external task and demand for its token depend on its participants.

The [worker and reviewer clients](src/work.mjs) use finalized assignments. For a new reviewed task, use `protocolContentHash(chain.state.protocol, bytes)` on exact UTF-8 text or binary bytes. Once the assigned worker has submitted the artifact digest, a reviewer can prepare a signed ballot using the following interface. The caller supplies its own evaluation in `approve`. The [v5 service demo](src/cli.mjs) shows how to include the resulting transaction in a block.

```js
const ballot = reviewArtifact(chain, reviewer.privateKey, 'EDIT', {
  task: 1,
  rules: rubricBytes,
  brief: assignmentBytes,
  artifact: submittedBytes,
  approve: reviewerApproved,
});
```

## Native exchange

Each subnet’s alpha has its own book quoted in SILT. An order's `quantity` is a number of grains of that alpha and its `price` is a number of SILT grains **per lot**. The default lot is 1,000 subnet grains, or 0.000001 token. At registration the owner can choose an immutable `lotSize` in subnet grains that divides 1,000,000,000 exactly. Orders and fills must be exact multiples of the lot. A bid locks `(quantity / lotSize) × price` SILT grains, and an ask locks `quantity` subnet grains.

Lot size controls both the smallest trade and the available prices. With a 1,000-grain lot, a one-grain price tick is 0.001 SILT per whole token. With a 1,000,000-grain lot the smallest trade is 0.001 token, and a tick is 0.000001 SILT per whole token. Wallets can read the market’s `lotSize` from its book or fee quote. Transfers and services can always use one grain of the specified asset.

Matching consumes the best price first, then the oldest order at that price. Fills settle at the resting order’s price. A crossing buyer receives any price improvement immediately. An unmatched balance stays on the book, and cancellation releases only the remaining collateral. A same-key cross cancels that key’s resting order before continuing. Participants provide the bids and asks. A holder can sell only against willing buyers at available prices, and trade volume has no effect on issuance. The launch demo settles 0.01 VEC at 2 SILT per VEC. This is the price of that fill. A future trade depends on the quotes then available. Multi-hop path payments across several subnet books would require another transaction type.

## Pay a chain fee with a subnet token

The base fee is 0.001 SILT by default. A wallet can authorize an immediate sale in any registered subnet market to cover one transaction. The ledger uses the best available **funded bids** after executing the action. It skips bids from the payer’s own address and respects price-time priority. Buyers receive the purchased subnet grains. Their escrow supplies the native fee, which follows the usual validator/delegator payout and missed-share burn rules. An empty or too-shallow bid book cannot fund this payment.

In the v5 service demo an earlier trade fills at 3 SILT per VEC. At the time of fee payment the best funded bid is 2 SILT per VEC and the best ask is 3. Selling VEC for fees takes bids in order. At 2 SILT per VEC with the default lot, a bidder pays 2,000 SILT grains per 1,000 VEC grains. Selling 500 lots (0.0005 VEC) covers the 1,000,000-SILT-grain fee exactly. If enough lots instead bid 3,000 SILT grains each, 333 lots raise only 999,000 grains. The sale needs 334 lots (0.000334 VEC), raises 1,002,000 grains, and returns the 2,000-grain change to the payer. In general the matcher rounds up only the number of lots in the final fill. The change is always smaller than the price of that last lot. A signed zero-change cap rejects the second trade.

```js
// The VEC market has a fixed lot of 1,000 VEC grains.
const priceFloor = '2000'; // SILT grains per lot, equivalent to 2 SILT per VEC
const quote = quoteBookFee(chain.state, signer.address, 'VEC', priceFloor);
const fee = {
  asset: quote.asset,
  minPrice: priceFloor,
  maxTokens: '500000', // cap the sale at 0.0005 VEC
  maxChange: '0',      // permit only exact payment of the SILT fee
  validUntil: chain.height + 2,
};
const tx = transaction(signer.privateKey, chain, chain.nonce(signer.address), action, fee);
```

The quote reads current bids and reserves nothing. The signature binds the chain, account nonce, action, maximum tokens sold, minimum price, inclusive expiry height and optional change cap. An order cancellation, an earlier trade or the action itself can consume the quoted bid. If eligible proceeds fall short or a signed limit would be exceeded, the fee sale and action both fail. A funded service sponsor can pay on eligible calls even with an empty book. The payer must choose one fee source per transaction. [Order book and fee quote](src/exchange.mjs) · [Signed execution](src/chain.mjs)

The local ledger can use a reward earned in the same transaction because its entire candidate block commits atomically. For a public runtime, the fee mechanism must secure payment for processing before dispatch, including failed calls. A design that permits spending an unearned reward needs an advance guarantee or sponsor for that execution. The Substrate port should test changing bid depth, competing fee payers, fractional lot sizes, and adjustment from the reserved fee to actual execution cost. [Polkadot SDK transaction extensions](https://paritytech.github.io/parity-docs/polkadot-sdk/reference/blocks-transactions-fees/transactions/)

## Pay for a service in its own token

A provider publishes an immutable offer in its subnet. It includes a service locator, terms, unit price in **grains of that subnet’s alpha**, delivery deadline and settlement mode. A buyer signs the exact offer hash and a bounded set of request hashes. The minimum service price is one subnet grain. A VEC offer with `unitPrice: '1000'` charges 0.000001 VEC per call. Two requests escrow 0.000002 VEC even with an empty VEC/SILT book. The provider receives VEC and may publish new prices for future orders. The chain fee is a separate payment.

- In **buyer-receipt** mode, the provider shares preview output privately. The customer checks the bytes and signs an acceptance for that order and those results. The provider includes the acceptance in its settlement transaction. A provider who sends valuable work before obtaining acceptance bears the risk of a customer declining to sign.
- In **provider** mode, the buyer opts in to payment when the specified provider posts the expected count of result hashes on time. Delivery and quality depend on that provider. The hashes let the buyer check the bytes it receives.
- An unfulfilled order can be refunded after its deadline by any account. A provider can optionally prefund native fees for purchase and expiry. A customer holding only that subnet’s alpha can complete either path. The signed sponsorship choice sets a hard limit on the customer's fee exposure. Unused reserved SILT returns to the provider on successful fulfillment.
- A local reference service authenticates downloads with a fresh challenge signed by the buyer. The challenge binds the chain, order, buyer and offer. Each session can be consumed once. A new authenticated session can retrieve the same paid response. Endpoints on the ledger are discovery metadata. Providers operate the actual service and are responsible for off-chain availability and privacy. [Service settlement and client code](src/services.mjs)

Gamma’s proposed V487 design burns alpha to create dollar-denominated, subnet-specific service credits with no redemption right. V495’s proposed changes include Null subnet capacity and Gamma emission deposits. Silt borrows service discovery, spending limits and authenticated access. It leaves dollar price risk with parties who choose to quote or hold a subnet’s alpha. [V487](https://www.bittensor.com/releases/v487-upgrade) · [V495](https://www.bittensor.com/releases/v495-upgrade) · [Bittensor service discovery](https://www.bittensor.com/docs/guides/services)

## Code and reference material

- [Chain and accounting](src/chain.mjs), [Post-quantum wallets and transactions](src/keys.mjs), [local validator signing journal](src/voter.mjs).
- [Staking and reward distribution](src/stake.mjs), [subnet policies and settlement](src/subnets.mjs), [native order books and per-owner open orders](src/exchange.mjs).
- [Runnable end-to-end example](src/cli.mjs), [automated tests](test), [code and incentive audit](AUDIT.md).

The historical reference is the March 2023 Finney fork after Nakamoto and the October 2023 subnet release, through the pre-dTAO period. Null is a later owner-selected subnet reward mechanism. Yuma remains the documented default. Silt uses that separation of subnet evaluation and chain security. [Finney history](https://blog.bittensor.com/tao-token-economy-explained-17a3a90cd44e) · [October subnet release](https://blog.bittensor.com/october-network-update-29abbcf13a87) · [Null consensus](https://www.bittensor.com/docs/guides/null-consensus)

I chose a standalone implementation because this design supplies native currency for securing the base chain and prices work tokens through funded bids and asks. The original Dynamic TAO proposal ties subnet pricing and emission allocation to constant-product markets. Silt borrows Stellar’s ledger-native standing offers and maker-price fills. These sources informed the design. [Dynamic TAO paper](https://learnbittensor.org/papers/dynamic-tao.pdf) · [RaoFoundation Subtensor](https://github.com/RaoFoundation/subtensor) · [Stellar order books](https://developers.stellar.org/docs/learn/fundamentals/liquidity-on-stellar-sdex-liquidity-pools)

## License

Silt’s original code is available under the Apache License, Version 2.0. You can fork it, modify it, run your own chain, and distribute it commercially. The license includes a contributor patent grant. Keep the license and applicable notices with redistributions and identify files you change. Dependencies retain their upstream terms. [License](LICENSE) · [Notices](NOTICE)

The Talisman-based wallet uses GPL-3.0-or-later. Its source tree records the upstream revision, Silt adaptations and component notices. [Wallet license and attribution](https://github.com/project-silt/wallet/blob/main/SILT-NOTICE)
