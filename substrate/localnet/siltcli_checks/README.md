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
  --settlement-fixture /tmp/silt-cutoff.fixture
```

The runner prints its fresh results directory before startup. An unsuccessful scenario makes the run fail. Each scenario can also be invoked separately. `--plural` repeats the subnet suite with the alternate command spelling, and `--localnet` sends calls through the personal launcher. Use `--installed-client /absolute/path/to/siltcli` on the runner to execute the full standalone suite against an installed distribution. Use `--jobs 2` to run two isolated chains at a time. The following quick check exercises help and bare menus with empty wallet and network directories.

```sh
python3 substrate/localnet/siltcli_checks/command_coverage.py --help-only
```

## Read the evidence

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
