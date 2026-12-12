# Silt design rules for the fork (binding; Lee, Dec 2026)

Wherever Subtensor behaves differently from these rules, Silt follows the rules.

## Subnets are permanent
- A subnet can never be dissolved, deregistered or pruned. Remove every path that does this: `root_dissolve_network` (call 120), subnet pruning on registration, any subnet limit or slot recycling, and any owner or sudo removal. Do not leave dissolution code behind for "later".
- Unlimited subnets: no cap on the total number. Registration is rate limited network-wide (Lee, Dec 11): at most one subnet registration per 28,800 blocks across the whole network. An early attempt fails with a clear error, and the next allowed block is readable from chain state and the runtime API. The limit is a fixed runtime constant; no sudo or admin call can change it.
- Registration **burns** SILT. Nothing is locked and nothing is refunded. The cost starts at 1 SILT, doubles with each registration, and decays back toward 1 SILT: `cost = max(2 * paid - paid * elapsed / 201,600, 1 SILT)`, where `paid` is the last registration's burn and `elapsed` the blocks since it. The decay interval is 201,600 blocks (Lee, Dec 11; was 9,600), also a fixed runtime constant: the price is back at the last price paid after 201,600 blocks (7 days) and at the 1 SILT floor after at most 403,200 (14 days).
- Subnet registration opens only after the consensus switch (block 400,001 on the old chain, or the fork's switch height).

## Tokens
- SILT: 21M cap, 9 decimals, Bitcoin-style halving by block height. SILT emission pays only for chain security (block producers and the finality committee). It never goes to subnets.
- Alpha (one per subnet): 21M cap, 9 decimals, with its own halving schedule counted in blocks from that subnet's registration.
- No pools or reserves. Alpha is a user-held balance, either free (earns nothing) or staked to a validator (earns dividends). Staked is the default.
- Instant unstake (staked to free). Auto-restaking stays, and alpha a user buys on the order book is staked by default. The protocol itself never buys alpha for anyone (staker auto-buy was removed on Dec 10).

## Subnet economics
- The default split is 41% miners, 41% validators, 18% owner. Owners can set their own splits (eTAO-style), plus the burn code without recycling.
- Owner rules: fixed, editable or frozen; Yuma or Null scoring; task-based payouts.
- Subnet services are paid directly in alpha. There are no gamma credits (removed from the code Dec 10: no gamma calls, storage, emission shares, `gamma_enabled` hyperparameter or TAO/USD feed). Why: gamma valued alpha at a market price, and a thin market's price can be pushed by one tiny self-trade.
- **Transaction fees are paid in SILT only** (Lee, Dec 8). There is no fee payment by selling alpha: it relied on an alpha price that thin markets can manipulate (security review H1). Accounts need a little SILT to transact. Wallets and siltcli must warn clearly when SILT is too low for fees.
- The alpha price may be displayed, but no consensus, emission, reward, fee or staking rule may depend on it. **Dec 10, built:** there is no on-chain TWAP and no price oracle. The order book keeps only each market's last trade price (`LastTradePrice`), for display in wallets and siltcli. The child-key `StakeThreshold` compares a hotkey's alpha stake summed across subnets (raw alpha, no price), and the nominator minimum is read directly in alpha. A test in pallet-subtensor fails if `alpha_price`, `PriceOracle`, `twap` or `Gamma` reappears in protocol code.
- UIDs beyond 256 are allowed.

## Order book (Alpha Market)
- One order book per alpha against SILT, modelled on Stellar's SDEX. Credit Stellar in the docs and copy none of its code.
- Partial fills are expected. If an order crosses more resting orders than one block can handle, fill what fits and rest or cancel the remainder. Don't reject the whole order.

## Security and accounts
- Quantum-resistant end to end: post-quantum accounts only, with consensus keys, networking and RPC to follow.
- Silt's existing ML-DSA-65 address derivation becomes a legacy account type, so every current address and balance stays the same.
- No EVM.

## Miner registration collateral (Lee, Dec 8)
- Remove it: storage, calls, the collateral lock share and price-valued checks. Neuron registration is a pure SILT burn. It could come back later as an upgrade if subnet owners ask for it.

## Consensus (Lee, Dec 7–8): permissionless, post-quantum, paid in SILT
Built on Subtensor's shape (Aura-style block production + GRANDPA-style finality), made permissionless. Do not call it SCP.
- **Seats:** any account can permanently bond **10 SILT** for one seat. One seat per account; extra SILT buys nothing. There is no cap on the number of seats.
- **Probation and rate limit:** a new seat must stay online about 1 hour (check-ins) before it can produce blocks or be drawn for the committee. Eligibility growth is capped per epoch (about 10% per hour) so nobody can flood in at once.
- **Block production:** one leader per 3-second slot, picked deterministically from eligible seats and seeded from the last finalized block. The leader signs the block with one post-quantum signature. An offline leader means an empty slot, and the chain continues. Fork choice: the longest chain on top of the latest finalized block.
- **Finality is separate from production:** blocks and transactions continue while finality stalls. A **committee of 150 seats**, drawn at random each epoch (about 1 hour) from eligible seats, finalizes with more than 2/3 (101 of 150) votes, GRANDPA-style.
- **Inactivity:** seats that miss slots or votes for a set period become inactive (not drawn, no rewards) until they check in again. The bond stays.
- **Double-signing:** provable equivocation (two blocks for one slot, or conflicting votes) burns the 10 SILT bond and removes the seat.
- **Rewards:** each block's SILT subsidy (the block-height schedule in this file) plus fees is split equally among the seats recorded as active that epoch. This replaces the interim "pay the block author" sink.
- **Post-quantum keys everywhere in consensus:** block seals, finality votes and session/seat keys use ML-DSA-65, or FN-DSA (Falcon-512) if available and well tested, to cut size. No sr25519/ed25519 in consensus.
- **Emergency fallback:** if nothing is finalized for a long time (for example 24 hours of slots), one offline emergency key held by Lee may sign a "re-draw the committee from seats that produced blocks recently" message. It is accepted only in that stalled state and can do nothing else.
- **Size budget:** about 0.6 GB/day of signatures with ML-DSA-65 at 150 seats; less with Falcon. Measure it.
- **Tests required before this ships:** silent voters, a flood of new seats, network partitions, double-signing, a stall with emergency re-draw, and a long run on a multi-node local network.

## Founding seats: import v46 bonds (Lee, Dec 8)
- From mainnet block 300,000 (the v46 bridge), anyone can permanently bond 10 SILT on the current chain (`BondScpParticipation`; the bond height is in `ScpBondedAt`). Under v46 the bond gives no vote: only the founding validator finalizes.
- **The v2 migration must import every v46 bond as an eligible seat** at the switch (block 400,001): the 10 SILT stays bonded, the bonding account owns the seat, and the seat starts Active. It skips probation and is not counted against the per-epoch growth cap. The bond stays permanent, exactly as a v2 bond.
- One seat per account still holds. A v46 bond can't be withdrawn before or during the migration.
- The seat's consensus key (Lee, Dec 8): the key the bonder declared before the halt (a seat-key declaration signed by the old account and by the seat key, silt/V2-MIGRATION.md section 8), else the account's scheduled v46 voting key, else none. A seat with a key is Active at block 1. A seat without one is Inactive until its owner registers a key (`rotate_seat_key`, signed with the old account's ML-DSA-65 key) and its node checks in. If that first check-in comes within 7 days (168 epochs) of the switch, the seat joins the eligible set at the next epoch start with no probation and outside the growth cap, exactly once. After that, the normal rules apply. Its bond stays either way.
- Why the window: it lets every bonder join the committee at full weight without racing the growth cap, while a seat that shows up much later grows in at the normal rate like any new seat. Activation waits for the epoch boundary so the timing of a check-in can never reshape the current epoch's leader schedule.
- Why: v2 security comes from drawing the 150-seat committee at random from many independent seats. A chain that starts with a handful of seats has a tiny committee that is cheap to take over: with 5 seats, 2 can stall finality and 4 can finalize anything. Because growth is capped at about 10% per hour, a small start would take about a day to reach 150 seats. Founding seats let v2 start with many independent seats from its first block.

## Consensus: NPoS (Lee, Dec 9) — supersedes "Consensus" (seats and committee), "Founding seats" and SAFEGUARD-SEATS.md
Binding (5:35 pm and 7 pm decisions). `silt/NPOS.md` has the deviation table and the reasons. Where this section and the older sections disagree, this section wins.
- **Launch:** v2 starts at block 400,001 (~Dec 19) with NPoS and subnet registration live from genesis. Genesis has exactly one validator (Lee's; the repo holds only a test key) and `ValidatorCount` 1. Only balances migrate from v1.
- **Pallets, as verbatim as possible (polkadot-sdk rev `cacb431`):** classic `pallet-staking` (vendored with a small marked diff), `pallet-session` (+ historical), `pallet-offences`, `pallet-bags-list`, on-chain sequential Phragmén. Polkadot defaults stay: 6 sessions per era (24 h), 27-era slash deferral, 16 nominations, era points, commission 0–100% (validators also earn on their own stake), the `(3k/n)²` slash, chilling, disabling, equal GRANDPA-style finality weights.
- **Staking model (Polkadot's 2026 reforms, as Lee states them):** nominators are not slashable and unstake instantly; rewards are per era by the era's snapshot, so SILT unstaked mid-era forfeits that era's reward. Validators' own stake stays slashable, with a 28-era unbonding delay (also for 28 eras after they stop validating). Minimum validator self-stake 1,000 SILT; minimum nominator bond 1 SILT.
- **Post-quantum:** blocks and finality come from the phase-3 Silt slots and Silt finality (ML-DSA-65), driven by pallet-session's validator set. Session key = hash of an ML-DSA-65 key in the engine's registry; the node signs from its own seat keystore, guarded by a signing watermark stored with the key. No BABE, no sr25519 or ed25519.
- **Rewards:** `EraPayout` pays exactly the era's 0.25 SILT/block subsidy plus all fees, all to staking. No inflation curve, no treasury.
- **Governance:** sudo (2-of-3 steward multisig) is removed at v2 block 2,592,000. Until then sudo can set the validator count, and the stewards can cancel deferred slashes. After it, nobody can; the count follows the formula in NPOS.md 3.2. All other Root/admin staking calls are blocked from genesis.
- **No auto-buy (Dec 10):** the protocol does not buy alpha for stakers. It was removed because its price cap read the manipulable TWAP, and because a protocol-run buyer is a rule that reads the alpha price. Third parties can automate buying with bots on the order book (silt/AUTOBUY-REMOVAL.md).
- **Single validator down:** no blocks until it returns; cold standby with a fenced handover.
- **Dropped:** founding-seat bonding and the v1 bond import, seat-key declarations as a public release, the safeguard seat, the fading ballast, the inflow cap.

## Documentation rule (Lee, Dec 8)
- User-facing docs must explain **why** for every decision in this file, not only what it is: for example why seats are equal, why the committee has 150 seats, why subnets are permanent, why there are no pools, and why halvings go by block height. Write them so both people and AI agents can read them.
