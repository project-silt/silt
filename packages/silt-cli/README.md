# Install siltcli

The Silt CLI can generate a password-protected account offline and connect to a Silt node by RPC. The Apple Silicon wheel includes the wallet codec and custody tools. To mine or validate locally, install the node separately. Linux operators can use the CLI in the operator image. [Account, mining and staking commands](../../docs/siltcli.md) · [Build the operator](../../docs/launch.md)

## Apple Silicon prerelease

Use the signed Apple Silicon wheel to run `siltcli` without Docker. The release page explains how to verify the manifest signature and wheel hash before installation. [Download and verify siltcli 1.0.0rc4](https://github.com/project-silt/silt/releases/tag/siltcli-1.0.0rc4-macos-arm64)

## Install a verified wheel

Use a wheel for your platform from the signed release bundle. Compare the bundle with the independently authenticated release manifest before installing it. If an official release bundle is unavailable, build from a reviewed source checkout. PyPI is not required.

```sh
python3 -m venv silt-env
silt-env/bin/python -m pip install --no-index --no-deps "$SILT_CLI_WHEEL"
silt-env/bin/siltcli wallet
silt-env/bin/siltcli --account learner wallet create
silt-env/bin/siltcli --account learner wallet show
```

Try `silt-env/bin/siltcli wallet balance --wallet learner` to check your mainnet balance, or preview a payment with `silt-env/bin/siltcli wallet transfer --wallet learner --dest ADDRESS --amount 1 --dry-run`. Use a Python build with TLS 1.3 support to connect to the public mainnet RPC.

To select a custom network, set `SILT_RPC` and `SILT_GENESIS` to your operator's endpoint and the release's verified genesis. Then run `silt-env/bin/siltcli --account learner status` from any directory. The CLI wheel does not include the Docker cluster launchers or a Python distribution of the subnet development SDK. Subnet authors use the Python modules in the chain checkout. [Bring a Bittensor subnet](../../docs/bittensor-pilot.md)

## Timed grades and historical wallets

`subnet timed-weights` and `subnet relay-grades` use a Quicknet binding in the Python environment that runs `siltcli`. Install the binding for your interpreter. On Python 3.9, pip builds the binding from source and needs a Rust toolchain. The default relay also needs access to the public Quicknet beacon. [Timed grading](../../substrate/clients/TIMED-GRADES.md) · [Python 3.9 binding](https://pypi.org/project/bittensor-drand/1.3.0/) · [Python 3.10+ binding](https://pypi.org/project/bittensor-core/0.1.14/)

```sh
silt-env/bin/python -m pip install \
  'bittensor-drand==1.3.0; python_version == "3.9"' \
  'bittensor-core==0.1.14; python_version >= "3.10"'
```

The bundled wallet signs ML-DSA-65 accounts. To import or sign with an sr25519 key on a historical `silt-sdk` v16–v31 network, select a matching `silt-wallet` built with the Cargo feature `historical-sr25519` using `--wallet-bin /path/to/silt-wallet`. Linking an existing Bittensor keystore also requires `bittensor-wallet` in the CLI environment. The historical checks use `bittensor-wallet==4.0.1`. [Historical wallet commands](../../substrate/clients/SILTCLI.md#use-an-existing-bittensor-key)

## Test the complete command set

Run the suite from a checkout with Docker, the matching node images, native helpers and the cutoff fixture described in the test guide. Use a test interpreter with the Quicknet binding, `bittensor-wallet` and `pexpect`. The default run exercises the checkout CLI, personal localnet and five-node testnet. [Full CLI test setup](../../substrate/localnet/siltcli_checks/README.md)

```sh
python3 substrate/localnet/siltcli_checks/run_all.py \
  --historical-wallet-bin "$HISTORICAL_WALLET" --settlement-fixture "$CUTOFF_FIXTURE"
```

To exercise each standalone command through the installed wheel, run the same suite with its interpreter and executable. This uses the packaged wallet for current networks and the selected classical wallet for the historical test. Each run prints the path to its receipts and coverage report.

```sh
silt-env/bin/python substrate/localnet/siltcli_checks/run_all.py \
  --installed-client silt-env/bin/siltcli --wheel "$SILT_CLI_WHEEL" \
  --historical-wallet-bin "$HISTORICAL_WALLET" --settlement-fixture "$CUTOFF_FIXTURE"
```

## Build and check an Apple Silicon wheel

Use the matching Rust compiler, Cargo lockfile, Python 3.9 or later and the Python `wheel` build tool. Run from the repository root on an Apple Silicon Mac. Set `SILT_CLI_VERSION` to the intended three-part package version. The build uses the native wallet's linked libraries to determine its minimum macOS version.

```sh
export CARGO_ENCODED_RUSTFLAGS="$(printf '%s\037%s' "--remap-path-prefix=$HOME=/silt/build-home" "--remap-path-prefix=$(pwd -P)=/silt/source")"
CARGO_PROFILE_RELEASE_STRIP=debuginfo cargo build --locked --release --manifest-path substrate/clients/wallet/Cargo.toml
python3 packages/silt-cli/build_macos_wheel.py \
  --native-bin-dir substrate/clients/wallet/target/release \
  --version "$SILT_CLI_VERSION" --output dist/siltcli
```

The compiler flags replace local directory names in the native executables. The packager checks the complete wheel for private markers and checks both helpers for home-directory paths and absolute debug-map paths, including those from another build machine. It publishes the output file only after both checks pass.

If the compiler reports a failure to strip debug information, fix the toolchain and rebuild. For locally built helpers you can also use macOS `strip -S` on separate release copies, then apply the appropriate code signature and verify it with `codesign --verify --strict` before packaging.

Keep Cargo's dependency cache from that build. The packager collects the third-party notices for the actual binary dependencies and Rust standard library. If the compiler installation omits its documentation, supply `--rust-library-notices` with its matching `share/doc/rust/COPYRIGHT-library.html`. Set `SILT_CLI_WHEEL` to the resulting file's full path.

```sh
python3 packages/silt-cli/verify_install.py "$SILT_CLI_WHEEL"
python3 packages/silt-cli/verify_localnet_install.py --wheel "$SILT_CLI_WHEEL" \
  --image "$SILT_IMAGE" --output network-check.json
```

The second check uses a disposable Docker network, installs the wheel in an empty user environment, restores an account and checks the finalized staking head. Choose an unused file for the network check. To publish a wheel, include its hash and platform in the signed release manifest. The optional `publish_testpypi.py` helper is for a packaging rehearsal. [Release signing](../silt-testnet/RELEASE-MANIFEST.md)
