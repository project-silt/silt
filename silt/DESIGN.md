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
