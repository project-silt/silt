# Staking reward destination rehearsal

A chain validator or nominator can keep a SILT payout in free balance or add it to their existing chain stake. Free is the default. Changing the destination affects future payouts. The account can be offline when the network pays it.

The opt-in belongs to the staking account. A validator adds rewards to its self-bond. A nominator adds them to the existing nomination and keeps its targets. An account with both positions splits the reward in proportion to the two current balances, with any indivisible grain going to the nomination. The elected snapshot continues to govern the current session. New stake counts in the next successful election. Closing the last position clears the preference, so a late payout from the old snapshot reaches free balance.

A SILT-to-alpha purchase plan reserves its signed share first. The remaining SILT follows the reward destination. An unfilled buy refunds its reserved SILT to free balance. Mining rewards and subnet alpha payouts follow their own existing rules.

## Runtime and signing

This is a candidate for the Silt quantum-account chain. The founding release and its genesis continue to select their published runtime. An existing chain needs a steward-authorized upgrade before it accepts either call. Both use the standard signed `Paid → Stake` envelope.

| Action | Behavior |
| --- | --- |
| `NominateWithPayee { amount, targets, destination }` | Fund a nomination and set its payout destination in one transaction. A failed nomination leaves the previous setting intact. |
| `SetPayee { destination }` | Select `Free` or `Staked`. Enabling `Staked` requires an existing bond or nomination. |
| Holder query `StakePayee { account }` | Read the account-wide destination at a particular block. An existing account without a preference returns `Free`. |

Ordinary nominations keep the account's existing preference. A holder can select a destination while mining is open by paying the native transaction fee. The preference only applies when NPoS rewards begin. The SCALE call indices are 8 and 9 for `SetPayee` and `NominateWithPayee` respectively. The holder query and answer use index 101. Older clients can continue signing existing calls.

The runtime reads a directory bounded by the maximum 1,024 funded positions once per payout, applies individual credits and updates the three custody totals together. Position changes refresh the directory in the same transaction. This keeps a full staking population compatible with the existing subnet settlement window.

## Reproduce locally

Run these commands from the chain repository with Rust, the Silt SDK build prerequisites and Docker available.

```sh
cargo test --locked --release --manifest-path substrate/runtime/Cargo.toml \
  --features staking-payee-v34 --lib

docker build -f packages/silt-testnet/docker/SDK.Dockerfile \
  --build-arg SILT_BUILD_STAKING_PAYEE=true \
  --target default-operator -t silt-runtime-payee:local .
```

The candidate build strips Wasm symbol names to fit the existing 3 MiB upgrade limit and checks the actual file with `silt-wallet steward-hash-code`. The runtime version and API sections remain available to clients. Building this image leaves a running chain untouched.

The compiled-runtime capacity check starts with 64 elected validators, 960 nominators, and 16 approved targets per nomination. After handoff it configures all 1,024 owners to restake and reserve 10% of the next payout for alpha purchases. It runs the actual block finalization method, checks that self-bonds, nominations and buy escrow together receive precisely the subsidy, and compares the native output and state root with the Wasm result on every run.

```sh
mkdir -p target/payee-capacity
docker run --rm --network none --entrypoint cat silt-runtime-payee:local \
  /usr/local/share/silt/runtime.wasm > target/payee-capacity/runtime.wasm
export SILT_STAKING_CAPACITY="$PWD/target/payee-capacity"
export SILT_CAPACITY_WASM="$SILT_STAKING_CAPACITY/runtime.wasm"
cargo test --locked --release --manifest-path substrate/runtime/Cargo.toml \
  --features staking-payee-v34 --lib export_chain_staking_capacity_cases
cargo run --locked --manifest-path substrate/replay/Cargo.toml --features sdk \
  --example sdk_runtime -- "$SILT_CAPACITY_WASM" --staking-capacity "$SILT_STAKING_CAPACITY"
```

The `payee_reward_1024` result records eight warmed execution samples and an independent storage proof. These timings cover runtime execution in memory on one machine. Collecting signatures over a network and persisting blocks to disk add time.

The [local Docker candidate receipt](verified-staking-payee-capacity.json) records a 227.9 ms median, a 264.9 ms maximum, and a 1,290,905-byte proof for the combined purchase and restaking payout. The exact guest was 2,568,503 bytes. These checks covered the candidate artifact and locally constructed state. Mainnet activation requires the normal steward approval and notice.
