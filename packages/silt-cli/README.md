# Install the Silt CLI from a wheel

A wheel installs the `siltcli` command without a source checkout. The Apple Silicon candidate bundles Silt’s native wallet and custody tools. Account creation and backup verification work offline. Commands that read balances or submit transactions need a running Silt node. Standalone mining and validating also require a matching node binary. The Docker network-management commands run from the source checkout. The wheel exposes the CLI. Python subnet applications currently use the client modules in the checkout.

## Try the local candidate

Use Python 3.9 or later on an Apple Silicon Mac. The local build writes `dist/siltcli/project_silt_cli-0.1.0rc1-py3-none-macosx_11_0_arm64.whl`. The path below assumes you copied that file into the current directory. It also works with its full path.

```sh
python3 -m venv silt-env
silt-env/bin/python -m pip install --no-index --no-deps ./project_silt_cli-0.1.0rc1-py3-none-macosx_11_0_arm64.whl
silt-env/bin/siltcli --help
silt-env/bin/siltcli --account learner wallet create
silt-env/bin/siltcli --account learner wallet show
```

Account creation prompts for a password. Back up the encrypted wallet file and keep the password separately. To read the network, set `SILT_RPC` to the operator’s endpoint and `SILT_GENESIS` to the network hash you independently confirmed. Run `silt-env/bin/siltcli status`. [CLI guide](../../docs/siltcli.md)

## Build and verify the candidate

Use a reviewed checkout, native Apple Silicon Rust toolchain, Xcode command line tools, and Python with `wheel` installed. Build in a neutral staging directory so dependency builds do not embed personal checkout paths. From the staged checkout root run:

```sh
cargo build --locked --release --manifest-path substrate/clients/wallet/Cargo.toml --target-dir build/native
python3 packages/silt-cli/build_macos_wheel.py --version 0.1.0rc1 --native-bin-dir build/native/release --output dist/siltcli
python3 packages/silt-cli/verify_install.py dist/siltcli/project_silt_cli-0.1.0rc1-py3-none-macosx_11_0_arm64.whl
```

The builder checks both helpers’ architecture, minimum macOS deployment target and dynamic libraries. It copies an explicit list of runtime modules. The install test creates an empty environment and temporary account outside the checkout, removes native tools from its path, installs without a package index, and exercises the bundled executables. Add `--rpc URL --genesis HASH` to test the installed client against a live node as well. [Local installation record](verified-install.json)

## Publish on PyPI

The candidate has only been distributed locally. The proposed Python distribution name is `project-silt-cli`, and the command is `siltcli`. No public name has been claimed by this rehearsal. GitHub can host the source and a reviewed release workflow. PyPI would serve the uploaded wheels to users of supported platforms. Bittensor now delivers its `btcli` command in the main `bittensor` package. [Bittensor’s package notice](https://pypi.org/project/bittensor-cli/)

Complete the dependency and license review for each native distribution, verify the source and binary provenance, and include the final wheels in the signed release inventory. Build and test separate wheels for any other supported platforms. Rehearse an installation from TestPyPI, then authorize the release workflow as a PyPI Trusted Publisher. Users will be able to install by project name once the production release is available. [Release procedure](../silt-testnet/RELEASE-MANIFEST.md#where-people-get-the-software) · [PyPI Trusted Publishing](https://docs.pypi.org/trusted-publishers/)
