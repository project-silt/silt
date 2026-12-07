# Test every siltcli command

The runner exercises the checkout client and its two Docker launchers. Each scenario gets a fresh wallet directory and chain, uses an agreed genesis hash, and checks the result of each workflow. The inventory comes from the shipped argument parsers. Each literal command spelling needs at least one successful execution in a passing scenario, including both subnet prefixes, staking aliases, and commands that also have a bare overview. Help and expected errors are checked separately.

## Run the checks

Run from the checkout on a Docker host. Put matching native `silt-wallet`, `silt-custody` and `silt-sdk-node` in `.runs/siltcli/bin/`. The live suites use the v34 practice image `silt-runtime-payee:upgrade`, the default v33 practice image `silt-sdk:aligned-slots-v33-r4`, and the historical v28 image `silt-sdk:launch-quorum-v28`. The historical Docker check also uses the v31 classical signer from `silt-sdk:key-migration-v31-reviewed` and the wallet library from `silt-bittensor-worker:10.3.0`. These image tags refer to local builds.

The account, market, participant, grading and historical scenarios start with a mining difficulty of 600,000. Each checks that difficulty at genesis, mines its own rewards, funds its validator bond, and waits for finalized staking before testing commands. The node management and overdue-settlement scenarios use their original genesis parameters.

Historical account linking and terminal import require `bittensor-wallet` and `pexpect` in the test Python. Timed grades use the Quicknet functions from `bittensor-core` or `bittensor-drand` and require access to the public drand beacon. The Docker launcher can build the pinned timed-relay dependency on first use. Generate the 100-subnet cutoff fixture with the `SILT_SCHEDULE_EXIT=1` command in [Subnet scheduling](../SUBNET_SCHEDULING.md#withdraw-during-an-overdue-round-in-sdk-v19).

```sh
cargo build --locked --manifest-path substrate/clients/wallet/Cargo.toml \
  --features historical-sr25519 --bin silt-wallet --target-dir .runs/cli-historical
python3 substrate/localnet/siltcli_checks/run_all.py \
  --historical-wallet-bin .runs/cli-historical/debug/silt-wallet \
  --settlement-fixture /tmp/silt-cutoff.fixture \
  --owner-image "$SILT_V35_IMAGE" --owner-wallet-bin "$SILT_V35_WALLET" \
  --v36-image "$SILT_V36_IMAGE" --v36-wallet-bin "$SILT_V36_WALLET"
```

The runner prints its fresh results directory before startup. An unsuccessful scenario makes the run fail. Each scenario can also be invoked separately. `--plural` repeats the subnet suite with the alternate command spelling, and `--localnet` sends calls through the personal launcher. Use `--installed-client /absolute/path/to/siltcli` on the runner to execute the full standalone suite against an installed distribution. Use `--jobs 2` to run two isolated chains at a time. The following quick check exercises help and bare menus with empty wallet and network directories.

```sh
python3 substrate/localnet/siltcli_checks/command_coverage.py --help-only
```

## Read the evidence

The official Bittensor reference uses published btcli 11.0.1, its matching SDK, pexpect and Docker. It starts the digest-pinned upstream node on a private bridge, supplies public development wallets, and checks owner cancellation, activation, first alpha, participant registration, axon service, staking and a revealed validator weight. The command accepts `--btcli` and `--sdk-python` when these tools are installed in separate environments.

```sh
python3 substrate/localnet/siltcli_checks/bittensor_reference.py --output /tmp/bittensor-reference.json
```

Use `--bootstrap-only` for the matched first-settlement comparison. The owner creates the subnet, enrolls separate miner and validator UIDs before activation, and starts emissions. The runner checks all three coldkey/hotkey stake balances and weight rows before activation and on both sides of the first finalized owner credit. [Matched bootstrap receipt](../verified-bittensor-preactivation-bootstrap.json)

Add `--payout` to trace the first increase in each participant's subnet alpha stake between adjacent finalized blocks. The recorded spec 499 run used local genesis `0x08b6332c0f3f84e179f4c05017499cf8ad89310858b23d24edbeb7cb5b26d341`. The owner received 1,439,963,376 atomic alpha at block 103. The validator bought 835,973,528 atomic alpha at block 202 and received a further 67,024,766 at block 213. It submitted its miner weight at block 282. The miner received 4,100,022,880 at block 283, and the reference eventually observed the revealed row targeting miner UID 1. These are stake credits at each role’s first observed increase. The owner and validator credits preceded the submitted grade. [Official localnet payout receipt](../verified-bittensor-owner-miner-validator-payout.json)

On the fast official test network, the CLI can report successful inclusion of a shielded registration whose inner signature then expires. Bittensor requires the shield for burned registration. The test looks for the participant’s UID in finalized storage and records each attempt and its inclusion block. Use `--registration-attempts` to change the maximum number of attempts per participant. A retry requires finalized chain state confirming the previous signature has expired without an enrollment.

### Four-validator post-quantum payout rehearsal

The local v37 journey starts four independently bonded finality authorities. Each has a separate key, database and isolated network namespace. The twelve directed peer routes require pair-specific ML-DSA-65 certificates and X25519MLKEM768. A Chromium extension signs a funded transfer. An owner registers and starts a subnet, a miner and validator exchange authenticated work, and a salted on-chain reveal leads to settlement. The harness checks both sides of each credited balance change. It verifies each distinct first-payment checkpoint against the four nodes and independently checks the prepare and commit signatures with OpenSSL.

Use the matching native wallet, OpenSSL with ML-DSA support, and the local gateway and browser fixtures used by `sdk_embedded_rpc.py`. `SILT_LEGACY_GRADE_PYTHON` selects a Python environment with the historical Bittensor drand package used to construct valid old calls for the rejection test.

```sh
python3 substrate/localnet/sdk_pq_lifecycle.py --version 37 --multi-finality --browser-sign \
  --image "$(docker image inspect -f '{{.Id}}' silt-sdk:pq-grades-v37-local)" \
  --runtime-code-hash 0xef402870d8e93f291b1eb17d3d31512c64fd40f80075fe2bf7046fd2f3a99638 \
  --wallet "$SILT_TEST_WALLET" --output /tmp/silt-v37-journey.json \
  --save-spec /tmp/silt-v37-public.json --export-observer-db /tmp/silt-v37-observer
```

Choose a new observer export directory for each run. It contains the cleanly stopped node's ParityDB for a same-genesis relay or cold-follower check. The JSON receipt includes the public SCALE checkpoint certificates for the first payouts. [Four-validator lifecycle receipt](../verified-pq-subnet-lifecycle-v37-multi.json)

### Delegated grading on two scoring mechanisms

Use the rebuilt operator that passed the [node isolation check](../../../packages/silt-testnet/docker/README.md). The Silt run funds two unregistered ML-DSA work keys, operates both workers, changes the grants and checks settled alpha balances. Set `SILT_LIFECYCLE_CLI` to an installed executable for the wheel run. The harness uses the native signer supplied with `--wallet` in either configuration. The Bittensor run uses btcli 11.3.8, its Python SDK and the pinned official spec-499 localnet. Its workers authenticate the arithmetic jobs with ML-DSA and exchange them over PQ-authenticated TLS. Upstream hotkeys authenticate the worker enrollment statements and sign the Bittensor transactions.

```sh
python3 substrate/localnet/sdk_pq_lifecycle.py --version 37 --multi-finality --delegated \
  --image "$V37_IMAGE_ID" --runtime-code-hash "$V37_CODE_HASH" \
  --wallet "$SILT_WALLET" --output /tmp/silt-delegated-grading.json
"$BITTENSOR_PYTHON" substrate/localnet/siltcli_checks/bittensor_delegated_payout.py \
  --btcli "$BTCLI" --work-wallet "$SILT_WALLET" --output /tmp/bittensor-delegated-grading.json
python3 -B substrate/localnet/sdk_pq_parity.py check-delegation
```

The final command cross-checks the saved checkout, installed-client, node isolation and upstream receipts in this directory. Pass another directory containing the same receipt filenames to check a fresh set.

### Owner grading before permit election

On a v36 candidate built with the designated-owner grading exception, the following scenario checks that Yuma honors the designated work key before permit election and after reassignment. It checks that an unelected Null owner and the former Yuma owner cannot use that exception.

```sh
python3 substrate/localnet/siltcli_checks/owner_weight_exception.py \
  --image "$SILT_TEST_IMAGE" --wallet-bin "$SILT_TEST_WALLET" --output /tmp/silt-owner-weights.json
```

Run `python3 substrate/localnet/siltcli_checks/owners.py` for the existing v34 owner lifecycle, or add `--image silt-sdk:aligned-slots-v33-r4` for the v33 baseline. The terminal check cancels one registration and verifies the account nonce, signs another with a test account, checks the finalized netuid and burn, and distinguishes an empty epoch from first issuance on a populated roster. These observations describe the current runtimes. [Owner parity results](../../../docs/subnet-owner-parity.md)

To exercise the v35 owner and participant candidate, build its operator image and matching native wallet, then run the owner scenario against them. Allow about 20 minutes for the default 360-block epoch on the three-second local chain.

```sh
docker build -f packages/silt-testnet/docker/SDK.Dockerfile --target default-operator \
  --build-arg SILT_BUILD_STAKING_PAYEE=true --build-arg SILT_BUILD_SUBNET_START=true \
  -t silt-owner-lifecycle:v35-owner-miner .
cargo build --locked --release --manifest-path substrate/clients/wallet/Cargo.toml \
  --bin silt-wallet --target-dir .runs/owner-wallet
python3 substrate/localnet/siltcli_checks/owners.py --image silt-owner-lifecycle:v35-owner-miner \
  --wallet-bin .runs/owner-wallet/release/silt-wallet --output .runs/owner-v35.json
```

The v35 scenario signs through the checkout terminal, cancels both owner actions, registers two permanent netuids from one coldkey and reads both receipts. It measures pending alpha and spendable balances at the first emission block and first default-tempo settlement. Independent miner and validator coldkeys enroll their public hotkeys with their private work keys offline. The miner publishes and resets its endpoint. On the second subnet, the owner selects an eight-block tempo so the test can follow delegation, the validator permit, a signed weight and a positive miner payout. The full runner accepts `--owner-image` and `--owner-wallet-bin` to select these same artifacts.

The full runner also requires a v36 candidate with endpoint, metadata, owner hotkey and designated-owner grading support. It runs endpoint/identity, owner designation, owner grading, owner hyperparameters and funded subnet staking on independently initialized chains. Checkout runs exercise each scenario with both the native CLI and the personal Docker launcher. An installed-client run exercises the native entry point. The endpoint scenario also calls an unmodified Bittensor CLI against the local Silt RPC. Set `--stock-btcli /path/to/btcli` if it is outside PATH. To compare a second upstream version in the same scenario, use `--upstream-btcli /path/to/another/btcli`.

```sh
python3 substrate/localnet/siltcli_checks/run_all.py --scope v36 \
  --v36-image "$SILT_V36_IMAGE" --v36-wallet-bin "$SILT_V36_WALLET" --jobs 2
```

The focused run prints the full command-help counts and the exact commands reached by those scenarios. Its `passed` field concerns the named v36 scenarios. `allActionsExercised`, `missingActions` and each scenario’s `finalizedActions` separately record the action matrix, its gaps and the subset with finalized receipts. Full-scope runs require every literal parser action to have executed successfully.

The [focused v36 run](../verified-silt-v36-cli-flows.json) includes the ten signed-chain reports and their hashes. The [Bittensor walkthrough](../verified-bittensor-owner-and-participant.json) includes its original run and an independent repeat with on-chain participant IDs and revealed validator weights. The [owner grade-limit comparison](../verified-owner-grade-limits.json) records the native and stock query results, owner refusals, and the distinct effects of Silt’s explicit grade policy and Subtensor’s root cooldown setter.

Each scenario writes a JSON receipt with the command spellings and public observations. Signed tests verify finalized state at the receipt's block where it is available. Mining also checks provisional funding before the election. The five-node restart test checks the common checkpoint and successor across all peers. A historical runtime supplies matured withdrawals, and an overloaded scheduler supplies genuinely overdue settlements. The two account types and both settlement outcomes can therefore be checked under their actual runtime rules.

The aggregate `coverage.json` maps each action to passing scenario receipts, identifies missing commands, and records the digest of each receipt. A command added to the parser without a successful scenario causes a failure. Counts include literal aliases and launcher entry points. The private testnet's `cli --` passthrough is one management action with representative wallet and RPC workflows. The suite also checks help for every command forwarded by that entry point.

The December 4 rehearsal records the [checkout command matrix](../verified-siltcli-commands.json) and [installed Apple Silicon command matrix](../verified-siltcli-installed.json).

For the Apple Silicon distribution, `packages/silt-cli/verify_localnet_install.py --wheel WHEEL --output NEW_RECEIPT` installs a candidate by package name in an isolated environment and checks encrypted wallets, a pinned node, and the validator set. The checkout supplies the Docker network launchers.

## Build missing practice images

The SDK Dockerfile selects runtime features at build time. Build any missing local tags before starting the suite.

```sh
sdk=packages/silt-testnet/docker/SDK.Dockerfile
docker build -f "$sdk" --target default-operator --build-arg SILT_BUILD_STAKING_PAYEE=true -t silt-runtime-payee:upgrade .
docker build -f "$sdk" --target default-operator --build-arg SILT_BUILD_ALIGNED_SLOTS=true -t silt-sdk:aligned-slots-v33-r4 .
docker build -f "$sdk" --target default-operator --build-arg SILT_BUILD_LAUNCH_QUORUM=true -t silt-sdk:launch-quorum-v28 .
docker build -f "$sdk" --target default-operator --build-arg SILT_BUILD_LAUNCH_QUORUM=true \
  --build-arg SILT_BUILD_INSTANT_EXIT=true --build-arg SILT_BUILD_EQUAL_VOTES=true \
  --build-arg SILT_BUILD_KEY_MIGRATION=true -t silt-sdk:key-migration-v31-reviewed .
docker build -f packages/silt-testnet/docker/BittensorWorker.Dockerfile -t silt-bittensor-worker:10.3.0 .
```
