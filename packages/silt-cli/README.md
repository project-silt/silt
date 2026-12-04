# Install the Silt CLI from a wheel

A wheel installs the `siltcli` command without a source checkout. The Apple Silicon candidate bundles Silt’s native wallet and custody tools. Account creation and backup verification work offline. Commands that read balances or submit transactions need a running Silt node. Standalone mining and validating also require a matching node binary. The Docker network-management commands run from the source checkout. The wheel exposes the CLI. Python subnet applications currently use the client modules in the checkout.

## Try the local candidate

Use Python 3.9 or later on an Apple Silicon Mac. The local build writes `dist/siltcli/project_silt_cli-0.1.0rc2-py3-none-macosx_11_0_arm64.whl`. The path below assumes you copied that file into the current directory. It also works with its full path.

```sh
python3 -m venv silt-env
silt-env/bin/python -m pip install --no-index --no-deps ./project_silt_cli-0.1.0rc2-py3-none-macosx_11_0_arm64.whl
silt-env/bin/siltcli --help
silt-env/bin/siltcli --account learner wallet create
silt-env/bin/siltcli --account learner wallet show
```

Account creation prompts for a password. Back up the encrypted wallet file and keep the password separately. To read the network, set `SILT_RPC` to the operator’s endpoint and `SILT_GENESIS` to the network hash you independently confirmed. Run `silt-env/bin/siltcli status`. [CLI guide](../../docs/siltcli.md)

## Build and verify the candidate

Use a reviewed checkout, native Apple Silicon Rust toolchain, Xcode command line tools, and Python with `wheel` installed. Build in a neutral staging directory so dependency builds do not embed personal checkout paths. From the staged checkout root run:

```sh
cargo build --locked --release --manifest-path substrate/clients/wallet/Cargo.toml --target-dir build/native
python3 packages/silt-cli/build_macos_wheel.py --version 0.1.0rc2 --native-bin-dir build/native/release --output dist/siltcli
python3 packages/silt-cli/verify_install.py dist/siltcli/project_silt_cli-0.1.0rc2-py3-none-macosx_11_0_arm64.whl
```

The builder checks both helpers’ architecture, minimum macOS deployment target and dynamic libraries. It copies the client modules and the notices for the bundled native dependencies. Keep Cargo’s dependency cache from the locked build available for the offline inventory. Use the same `cargo` and `rustc` throughout. If the compiler installation omits its documentation, pass `--rust-library-notices` with `share/doc/rust/COPYRIGHT-library.html` from that exact compiler release.

The install test creates an empty environment and temporary account outside the checkout, removes native tools from its path, installs without a package index, and exercises the bundled executables. Add `--rpc URL --genesis HASH` to test the installed client against a live node as well. [First Apple Silicon installation record](verified-install.json)

## Publish the candidate on TestPyPI

The maintainer can publish the tested Apple Silicon wheel directly from this checkout. The upload creates the TestPyPI project on the first successful run. A tester only needs Python and the running node’s connection details. [Using TestPyPI](https://packaging.python.org/en/latest/guides/using-testpypi/)

1. Sign in to TestPyPI or create an account. Verify your email and set up two-factor authentication. [TestPyPI account registration](https://test.pypi.org/account/register/)
2. Create a temporary token on **TestPyPI**. For the first upload, select **Entire account** because the project will be created by the upload. For an existing project you own, select its project scope. [TestPyPI token settings](https://test.pypi.org/manage/account/token/) · [PyPA first-upload instructions](https://packaging.python.org/en/latest/tutorials/packaging-projects/#uploading-the-distribution-archives)
3. On the machine holding the tested wheel, start Docker and ensure the Silt localnet image and `uv` are available. Run the command below from the Silt checkout root. Paste the complete token at the hidden prompt in your own terminal. The helper checks the wheel’s SHA-256 against the [installation record](verified-index-install.json) and sends that one file to TestPyPI. Running the helper without arguments performs a dry run. [uv publishing guide](https://docs.astral.sh/uv/guides/package/#publishing-your-package)

```sh
python3 packages/silt-cli/publish_testpypi.py --upload --verify-localnet
```

4. The helper downloads the public wheel, checks it against the tested bytes, then installs it by name into a fresh environment outside the checkout. It creates a wallet, queries a disposable Docker localnet and prints the path to the result. Revoke the temporary account-wide token in your TestPyPI settings. An identical upload can be retried after an interrupted connection. If you change the wheel, build a new version and rerun the installation check. [Silt CLI on TestPyPI](https://test.pypi.org/project/project-silt-cli/)

To repeat the public download and localnet checks from the maintainer checkout, run the command below. It requires no publishing token.

```sh
python3 packages/silt-cli/publish_testpypi.py --check-published --verify-localnet
```

### Install as a tester after publication

Use an empty directory on an Apple Silicon Mac with macOS 11 or later and a native arm64 Python 3.9 or later. Create a virtual environment and install the pinned release candidate from the test index.

```sh
python3 -m venv silt-env
silt-env/bin/python -m pip --isolated install --index-url https://test.pypi.org/simple/ \
  --no-cache-dir --no-deps --only-binary=:all: 'project-silt-cli==0.1.0rc2'
silt-env/bin/siltcli --account learner wallet create
silt-env/bin/siltcli --account learner wallet show
```

Wallet creation prompts for a password. To inspect a running localnet, replace `RPC_URL` and `GENESIS_HASH` below with the endpoint and full genesis hash provided by its operator. On the same machine a personal localnet usually listens at `http://127.0.0.1:9944`. A tester connecting from another machine needs a reachable endpoint. The status command reports the network, finalized height, and the selected account’s balances.

```sh
silt-env/bin/siltcli --account learner --rpc RPC_URL --genesis GENESIS_HASH status
```

## Distribute a production release

The Python distribution name is `project-silt-cli`, and the command is `siltcli`. GitHub can host the source and a reviewed release workflow. PyPI would serve the uploaded wheels to users of supported platforms. Bittensor now delivers its `btcli` command in the main `bittensor` package. [Bittensor’s package notice](https://pypi.org/project/bittensor-cli/)

Complete the dependency and license review for each native distribution, verify the source and binary provenance, and include the final wheels in the signed release inventory. Build and test separate wheels for any other supported platforms. Rehearse an installation from TestPyPI, then authorize the release workflow as a PyPI Trusted Publisher. Users will be able to install by project name once the production release is available. [Release procedure](../silt-testnet/RELEASE-MANIFEST.md#where-people-get-the-software) · [PyPI Trusted Publishing](https://docs.pypi.org/trusted-publishers/)
