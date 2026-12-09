# Silt design rules for the fork (binding; Lee, Dec 2026)

Wherever Subtensor behaves differently from these rules, Silt follows the rules.

## Subnets are permanent
- A subnet can never be dissolved, deregistered or pruned. Remove every path that does this: `root_dissolve_network` (call 120), subnet pruning on registration, any subnet limit or slot recycling, and any owner or sudo removal. Do not leave dissolution code behind for "later".
- Unlimited subnets and no registration cooldown.
- Registration **burns** SILT. Nothing is locked and nothing is refunded. The cost starts at 1 SILT, doubles with each registration, and decays back toward 1 SILT over time.
- Subnet registration opens only after the consensus switch (block 400,001 on the old chain, or the fork's switch height).

## Tokens
- SILT: 21M cap, 9 decimals, Bitcoin-style halving by block height. SILT emission pays only for chain security (block producers and the finality committee). It never goes to subnets.
- Alpha (one per subnet): 21M cap, 9 decimals, with its own halving schedule counted in blocks from that subnet's registration.
- No pools or reserves. Alpha is a user-held balance, either free (earns nothing) or staked to a validator (earns dividends). Staked is the default.
- Instant unstake (staked to free). Auto-restaking and automatic alpha buys stay.

## Subnet economics
- The default split is 41% miners, 41% validators, 18% owner. Owners can set their own splits (eTAO-style), plus the burn code without recycling.
- Owner rules: fixed, editable or frozen; Yuma or Null scoring; task-based payouts.
- Subnet services are paid directly in alpha. There are no gamma credits.
- Fees can be paid by selling alpha into funded bids, even by an account holding zero SILT.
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
- Open point for the migration spec: the seat's consensus key. Use the account's scheduled v46 voting key if it has one (ML-DSA-65). Otherwise the seat must register a seat key before it can lead or vote. Until then it counts as inactive under the normal rules, and its bond stays.
- Why: v2 security comes from drawing the 150-seat committee at random from many independent seats. A chain that starts with a handful of seats has a tiny committee that is cheap to take over: with 5 seats, 2 can stall finality and 4 can finalize anything. Because growth is capped at about 10% per hour, a small start would take about a day to reach 150 seats. Founding seats let v2 start with many independent seats from its first block.

## Consensus: NPoS (Dec 9) — DRAFT, supersedes "Consensus" (seats and committee), "Founding seats" and SAFEGUARD-SEATS.md
Lee's final direction (Dec 9, 5:35 pm): plain Polkadot NPoS that starts with one validator (Lee's) and grows through elections. Draft until Lee approves `silt/NPOS.md`, which has the deviation table and the reasons. Where this section and the older sections disagree, this section wins.
- **Pallets, as verbatim as possible (polkadot-sdk rev `cacb431`):** classic `pallet-staking`, `pallet-session` (+ historical), `pallet-offences`, `pallet-bags-list`, on-chain sequential Phragmén. Polkadot defaults stay: 6 sessions per era (24 h), 28-era unbonding, 27-era slash deferral, 16 nominations, era points, commission, the `(3k/n)²` equivocation slash with nominators slashed by exposure, chilling after a slash, disabling, equal GRANDPA-style finality weights.
- **Post-quantum:** blocks and finality come from the phase-3 Silt slots and Silt finality (ML-DSA-65), driven by pallet-session's validator set. The session key is the hash of an ML-DSA-65 key in the engine's key registry; the node signs from its own seat keystore. No BABE, no sr25519 or ed25519.
- **Genesis:** exactly one validator, Lee's. The repo uses a placeholder test key; the mainnet public key comes from Lee's params. Only balances migrate from v1.
- **Growth:** `ValidatorCount` = 1 while fewer than 4 eligible candidates exist (self-bond ≥ 100 SILT, session key, not chilled or recently slashed). Then it is `min(candidates, 100, max(4, prev + ceil(prev/6)))`. Why: 2 or 3 validators tolerate no fault (any one offline stalls finality), so the set jumps from 1 to 4. Growth of at most a sixth per day needs no governance.
- **Rewards:** `EraPayout` pays exactly the era's 0.25 SILT/block subsidy plus all fees, all to staking. No inflation curve, no treasury. Era points: 20 per block, plus points for signing finality checkpoints.
- **No governance after day 90:** sudo (2-of-3 steward multisig) is removed at v2 block 2,592,000. Deferred slashes can be cancelled only by the stewards until then, and by nobody after. Root staking setters are blocked; every parameter is a genesis value or a formula.
- **Stall:** after 48 h without finality, the engine forces a set of the session's validators that produced blocks in the last 4 h, if they are more than half. No emergency key.
- **Single validator down:** no blocks until it returns, and no slot catch-up. Standby is cold, with a fenced handover. A signing watermark stored with the key means a key never signs at or below what it already signed, even on an empty database.
- **Dropped:** founding-seat bonding and the v1 bond import, seat-key declarations as a public release, the safeguard seat, the fading ballast, the inflow cap.

## Documentation rule (Lee, Dec 8)
- User-facing docs must explain **why** for every decision in this file, not only what it is: for example why seats are equal, why the committee has 150 seats, why subnets are permanent, why there are no pools, and why halvings go by block height. Write them so both people and AI agents can read them.
