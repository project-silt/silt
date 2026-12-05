# Grading limits and automatic reveals

On v32 an editable subnet owner can change three grading limits. Changes take effect after the open reward period settles. The starting values are zero minimum, 65,535 maximum share, and zero cooldown. Frozen subnets keep their settings. The following policy requires two registered targets, caps each target at approximately half of the submitted weight, and allows a new submission every eight blocks.

```sh
siltcli --account owner subnet schedule-grade-policy VECTOR \
  --min-allowed-weights 2 --max-weights-limit 32768 --weights-rate-limit 8
siltcli subnet grade-policy VECTOR
```

Coverage counts distinct registered UIDs. A listed zero counts toward coverage, the requested minimum is clipped to the occupied population, and a single self-weight is exempt from coverage and the share limit. The virtual burn UID contributes to the share calculation and takes no place in coverage. A commitment consumes the validator's cooldown. Revealing it consumes no additional cooldown. Each mechanism has its own last-submission height. Stock Bittensor validators can read the active values using the adapter’s `min_allowed_weights`, `max_weight_limit` and `weights_rate_limit` methods. The current Subtensor runtime fixes the maximum share at 65,535. Silt exposes a stricter share as an owner option. [Upstream minimum](https://www.bittensor.com/docs/hyperparameters/min-allowed-weights) · [Maximum share](https://www.bittensor.com/docs/hyperparameters/max-weights-limit) · [Cooldown](https://www.bittensor.com/docs/hyperparameters/weights-rate-limit)

## Keep grades private until the validator reveals them

A manual commitment puts only a hash on-chain. The validator keeps the exact row and its random salt privately until the reveal window. This path has no external beacon or encrypted grade payload. The transaction reveals the scores and salt publicly when submitted, including to nodes that receive it before finalization. The validator must be online to reveal on time.

After the owner enables commit/reveal and the policy activates, put the intended UIDs and integer weights in a file accessible only to the grading service. The example input for UID 3 is `{"uids":[3],"weights":[65535],"version_key":0}`. From the subnet client, run:

```sh
siltcli subnet prepare-reveal --scores-file grades.json --output reveal.json
siltcli --account grader subnet commit-weights VECTOR --reveal-file reveal.json
siltcli subnet weight-commitments VECTOR --validator "$SILT_GRADER"
# Run in the scheduled reveal epoch, using the same key and file.
siltcli --account grader subnet reveal-weights VECTOR --reveal-file reveal.json
```

Preparation is offline. It creates an owner-only file with 256 fresh random salt bits, refuses to overwrite a previous file and prints only its location. Keep this file on private storage until its reveal has finalized. Losing it loses the grade. Changing the row, recreating the salt or selecting another mechanism changes the commitment. Use the same `--mechanism` on the commit and reveal when grading a secondary mechanism. A subnet participant who can read a private input or reveal file can learn the scores immediately.

Use explicit manual commands if secrecy until reveal matters. The timed route below posts encrypted data publicly and relies on the classical BLS-based drand Quicknet beacon. A future quantum attacker might read those grades early. The normal adapter's `set_weights` selects the timed route on an enabled subnet. Each grader controls what it releases through its own worker or monitoring systems. [ML-DSA authentication for worker messages](PRIVATE-WORK.md)

## Submit once and let the validator go offline

The owner enables a reveal period as for a manual commitment. A validator prepares a local JSON file, for example `{"uids":[1,2],"weights":[10,10],"version_key":0}`. Keep that file private until grading opens. Install the Bittensor cryptography binding in the Python environment running `siltcli`. New operators can install `bittensor-core==0.1.14` on Python 3.10 or later. The existing `bittensor-drand==1.3.0` binding also works for older worker environments.

```sh
siltcli --account owner subnet schedule-commit-reveal VECTOR --period 2
siltcli subnet weight-commitments VECTOR
siltcli --account validator subnet timed-weights VECTOR --scores-file grades.json
siltcli subnet timed-grade VECTOR --operator "$VALIDATOR_STAKING_ADDRESS"
```

A worker using `SiltSubtensor.set_weights(...)` or its async equivalent can keep the same call. With public grading it publishes the row directly. Once the owner enables commit/reveal it encrypts and commits the row automatically. `commit_reveal_enabled(netuid, block=height)` reads the active policy. Workers managing their own salting and reveal timing can use the explicit `commit_weights` and `reveal_weights` methods. Direct public submissions require the owner to turn commit/reveal off and wait for activation.

On a personal practice chain, use `siltcli localnet subnet` for the same commands. Supply score files, reveal files and pulse directories by their host paths. The first encrypted submission or relay builds a cached Docker image with the matching wallet and hash-pinned Quicknet binding. Preparing a private reveal file runs locally and also works before the node starts.

Wait for the owner change to become active before sending the first grade. The wallet generates 32 random salt bytes and encrypts the exact row for a future drand Quicknet round. The signed transaction publishes the ciphertext and hash. Each validator can have one encrypted row pending per mechanism. Add `--mechanism 1` to the submission, inspection and relay commands to address the second mechanism. A relay with its own funded account can decrypt and deliver the preimage during the allowed epoch. The runtime checks the validator's original authorization, hash, policy, active permit and UID registrations. A relayer racing an already finalized reveal cannot collect another payout or spend a second transaction fee on that reveal.

## Run a relay

A subnet operator, chain validator or independent service can run the same command. Give it a dedicated fee-paying wallet and the **stable staking address** of each grader it should cover. Repeat `--operator` to cover multiple graders on the subnet. It needs the pinned Silt genesis, an RPC endpoint and the funded relay account. It never receives the graders' keys. The CLI polls finalized state, checks the preimage with the runtime, submits a matching reveal and waits for finality. It resumes from on-chain commitments after a restart. Backoff is independent per monitored operator. Each relay processes its list sequentially. For a large set of graders, split the list across separately funded relays to allow submissions in parallel.

```sh
siltcli --rpc "$SILT_RPC" --genesis "$SILT_GENESIS" --account relay \
  subnet relay-grades VECTOR --operator "$VALIDATOR_STAKING_ADDRESS"
```

Run it under your usual process supervisor or build the optional Docker sidecar. The host directory supplied below is a Silt wallet home containing the relayer's `accounts/relay` directory. Choose an RPC URL reachable inside the container. The node and sidecar can share a local Docker network.

```sh
docker build -f packages/silt-testnet/docker/TimedRelay.Dockerfile \
  --build-arg SILT_SDK_IMAGE=silt-sdk:quantum-accounts-v32 -t silt-timed-relay:32 .
docker run -d --restart unless-stopped --name vector-relay --network "$SILT_DOCKER_NETWORK" \
  --mount "type=bind,src=$RELAY_WALLET_HOME,dst=/wallet,readonly" silt-timed-relay:32 \
  --home /wallet --rpc "$SILT_RPC" --genesis "$SILT_GENESIS" --account relay \
  subnet relay-grades VECTOR --operator "$VALIDATOR_STAKING_ADDRESS"
```

The relay pays the ordinary transaction fee. Its normal fee options include sponsorship and a price-limited alpha sale into funded bids. `--once` performs a single scan. A disconnected operator can pass `--pulse-directory PATH` and deliver genuine Quicknet `<round>.json` files from its own source.

**Availability and confidentiality.** The wallet estimates a future beacon round from Silt's three-second target. Beacon time advances by wall clock and Silt reveal windows advance by settled epochs. Chain delays can make the ciphertext decryptable before Silt accepts it. A validator publishing a custom envelope can also choose a public past round or disclose its own scores. The chain enforces the reveal epoch and the signed grade hash. A dropped pulse, unavailable relayer or an unusually fast epoch can let the reveal window expire. The previous valid grade then follows the ordinary activity and scoring rules. The subnet continues to settle. A drand threshold controls early decryption, and drand's BLS timelock uses classical cryptography. All v32 chain transactions require an ML-DSA-65 account signature. Subtensor imports beacon pulses and decrypts inside its runtime. Silt uses the same beacon with permissionless preimage delivery and independent on-chain authorization. [drand security model](https://docs.drand.love/docs/timelock-encryption/) · [Upstream encrypted submissions](https://github.com/RaoFoundation/subtensor/blob/24e1fc7b12ea7ce9d390925dac602ba961997824/pallets/subtensor/src/subnets/weights.rs) · [Bittensor binding](https://pypi.org/project/bittensor-core/0.1.14/)

## Localnet result

On an isolated SDK v18 Docker chain, the same worker called `set_weights` twice. At block 49 it published scores directly. After the owner enabled commit/reveal, the call committed an encrypted row at block 56. The test deleted the disposable grader’s private key and withheld the archived beacon pulse from the relay. Once the pulse arrived, the relay used its own key and paid 0.001 SILT at block 64. Repeating the reveal changed neither its balance nor its nonce. The period ending at block 70 paid each of the two graded miners 0.41 GRADES. Separate submissions that missed the coverage minimum, exceeded the share limit or violated the cooldown were rejected. This local run substituted a genuine recorded pulse for the wallet’s projected future round so it could run offline. [Finalized receipt](../localnet/verified-sdk-v18-timed-grades.json) · [Rehearsal](../localnet/sdk_timed_grades.py)
