# Install siltcli

The Silt CLI can generate a password-protected account offline and connect to a Silt node by RPC. The Apple Silicon wheel includes the wallet codec and custody tools. To mine or validate locally, install the node separately. Linux operators can use the CLI in the operator image. [Account, mining and staking commands](../../docs/siltcli.md) · [Build the operator](../../docs/launch.md)

## Install a verified wheel

Use a wheel for your platform from the signed release bundle. Compare the bundle with the independently authenticated release manifest before installing it. If an official release bundle is unavailable, build from a reviewed source checkout. PyPI is not required.

```sh
python3 -m venv silt-env
silt-env/bin/python -m pip install --no-index --no-deps "$SILT_CLI_WHEEL"
silt-env/bin/siltcli --account learner wallet create
silt-env/bin/siltcli --account learner wallet show
```

Set `SILT_RPC` and `SILT_GENESIS` to your operator's endpoint and the release's verified genesis. Then run `silt-env/bin/siltcli --account learner status` from any directory. The CLI wheel does not include the Docker cluster launchers or a Python distribution of the subnet development SDK. Subnet authors use the Python modules in the chain checkout. [Bring a Bittensor subnet](../../docs/bittensor-pilot.md)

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
