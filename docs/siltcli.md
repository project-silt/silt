# siltcli

siltcli is the command line for Silt. It creates wallets, sends SILT, stakes and nominates, registers on subnets, and trades alpha on the order book. It is a fork of the Bittensor command line, so people who know it will find the same commands where Silt has the same feature. This page covers installing it, the options every command takes, and the everyday jobs. [Every command and option](siltcli-reference.md) is in the reference.

## Install and check

siltcli needs Python 3.10 to 3.14 and OpenSSL 3.5 or later. Install it from the signed files on the [Silt release page](https://github.com/project-silt/silt/releases/tag/siltcli-2.0.5), after checking them.

### Download and check the files

From https://github.com/project-silt/silt/releases/tag/siltcli-2.0.5 download:

- `siltcli-2.0.5-py3-none-any.whl` (its SHA-256 is `ed886e830cf49ffb89c31ea02891d19bdb8203a4aede40b27cb6996a68d12c17`)
- one `silt_core-1.0.1` file for your computer: `silt_core-1.0.1-cp310-abi3-macosx_11_0_arm64.whl` (Apple Silicon Mac, macOS 11 or later), `silt_core-1.0.1-cp310-abi3-manylinux_2_34_x86_64.whl` (Linux x86-64) or `silt_core-1.0.1-cp310-abi3-manylinux_2_34_aarch64.whl` (Linux ARM64)
- `SHA256SUMS`, `SHA256SUMS.sig` and `release-public.pem`

You need Python 3.10 to 3.14 and OpenSSL 3.5 or later (the signature check needs it). Check the key first. Its fingerprint must be exactly this, which is the same key as for the node release:

```bash
openssl pkey -pubin -in release-public.pem -outform DER | shasum -a 256
# must print f0dc3f1501c613848a95a58f9f47e10e823f700362b638d9bd172ce37bac690f
```

Then check the signature and the files:

```bash
openssl pkeyutl -verify -rawin -pubin -inkey release-public.pem -in SHA256SUMS -sigfile SHA256SUMS.sig
shasum -a 256 -c SHA256SUMS --ignore-missing
```

The first command must say the signature is verified. The second must say `OK` for each file you downloaded. On Linux you can use `sha256sum` in place of `shasum -a 256`.

### Install

Install both wheels, by path, into a new virtual environment. Use your own `silt_core` file name in place of the example:

```bash
python3 -m venv ~/.siltcli && . ~/.siltcli/bin/activate
pip install ./siltcli-2.0.5-py3-none-any.whl ./silt_core-1.0.1-cp310-abi3-manylinux_2_34_x86_64.whl
siltcli --version
```

The last command prints `2.0.5`.

Always name both files. Never install by name (`pip install siltcli`, `pip install silt-core` or `--find-links`), and never run `pip install -U siltcli`. To upgrade, download the new release, check it the same way and install its two files by path.

## Mainnet, and your wallets

siltcli uses Silt mainnet unless you choose another network, and every review screen shows the network by name before you sign. The first row is `network`, for example `network  silt-mainnet`. When siltcli knows the network's identity, the next rows are `genesis` and `known as  silt-mainnet (signed by the Silt release key)`. Check them before you sign. The examples on this page name it with `--network silt-mainnet` so they are clear on their own. Other networks you can name are `local`, `dev` and `silt-testnet`, or a `ws://` endpoint. You can also set `SILT_NETWORK`.

The first time you use mainnet, siltcli reads the network's signed genesis file from siltnetwork.org and checks it against the Silt release key. If it says "Silt mainnet hasn't started yet", wait until Silt has started and the signed genesis is published, then run the command again. There is nothing to install. If it says it "could not reach siltnetwork.org or GitHub", check your internet connection and try again.

siltcli keeps its wallets in its own folder, apart from any Bittensor wallets. Choose a wallet with `--wallet NAME` or `-w NAME`. A wallet has a coldkey, which holds your SILT and signs, and a hotkey, which a validator or miner uses to run. Create one with `siltcli wallet create`. It prints 24 recovery words. Write them down somewhere safe: they are the only way to recover the account. siltcli asks for passwords and words at a hidden prompt. It never takes them as arguments, and you should never paste them anywhere else.

An account you mined with on the first Silt chain keeps its address and balance. `siltcli wallet import-v1` adds it: see its entry in the [command reference](siltcli-reference.md#siltcli-wallet-import-v1).

## Your Silt address

Your Silt address starts with `5`. Share it to receive SILT.

Only send to Silt addresses. Bittensor, Polkadot and many exchanges also use addresses that start with `5`. SILT sent to one of those is lost for good. If an address has never been used on Silt, the wallet asks you to confirm it came from a Silt wallet.

siltcli does the same. An address counts as seen only if it has signed a transaction on Silt or came from the first Silt chain. A balance doesn't count, because anyone can send SILT to any address. For an address Silt has never seen, it shows this warning: "Silt hasn't seen this address before. If it came from Bittensor, Polkadot or an exchange, SILT sent to it is lost for good." In a terminal it asks you to tick that you've checked the address comes from a Silt wallet, and the answer is No unless you say yes. Anywhere else, such as a script, add `--expect-new-address` followed by that same address. `--yes` never ticks the box for you, and no setting or environment variable does either. The tick clears if the address changes. If siltcli can't look the address up, it treats it as one Silt hasn't seen. Review screens always show the full `5…` address. An address with a typo is refused: "This address has a typo: its check digits don't match. Copy it again." Subnet and serving hotkey fields, such as the hotkey you register or serve with or stake to, don't get this check, because those hotkeys are often new, but siltcli still refuses addresses from other networks. Proxy delegates and a new coldkey do get it. Child hotkeys are switched off on the chain, so siltcli doesn't offer them.

## The everyday jobs

The examples below use mainnet. Add `--dry-run` to any command that changes something to see the fee and the effects without sending it.

| To | Run |
| --- | --- |
| See your SILT and alpha | `siltcli --network silt-mainnet wallet balance` |
| Send SILT | `siltcli --network silt-mainnet wallet transfer --dest ADDRESS --amount 1.5` |
| Bond SILT for staking | `siltcli --network silt-mainnet stake bond --amount 100` |
| Choose validators to back | `siltcli --network silt-mainnet stake nominate --validators ADDRESS1,ADDRESS2` |
| Get SILT back from staking | `siltcli --network silt-mainnet stake unstake --amount 50` |
| See your rewards | `siltcli --network silt-mainnet stake rewards` |
| List validators | `siltcli --network silt-mainnet validator list` |
| List subnets | `siltcli --network silt-mainnet subnets list` |
| Buy alpha with SILT | `siltcli --network silt-mainnet market buy --netuid 3 --amount 10 --price 0.25` |
| Sell alpha for SILT | `siltcli --network silt-mainnet market sell --netuid 3 --amount 40 --price 0.25` |
| Stake alpha you hold | `siltcli --network silt-mainnet alpha stake --netuid 3 --amount 40` |
| Look at an order book | `siltcli --network silt-mainnet market book --netuid 3` |
| Add a saved address | `siltcli --network silt-mainnet addr add NAME ADDRESS` |

Staking works as Silt describes it: bonded SILT stays in your account but can't be spent, a nominator can unstake at once, and a validator's bond unbonds over 28 eras. [Staking](stake-day-1.md) explains how rewards are paid. Prices are SILT per alpha, and siltcli prints the exact price it sends before you sign. Silt has no pools, so a trade is always a deal with other people's offers. [The Alpha Market](alpha-markets.md) explains the order book.

Registering on a subnet burns a small amount of SILT. It has no refund. `siltcli --network silt-mainnet subnets burn-cost NETUID` shows the current price.

Don't announce a coldkey swap yet. Changing an account's main key (a coldkey swap, including moving an account into a protected account) is unavailable until the network runs upgrade 514 ([Network upgrades](network-upgrades.md)). Before then, an announcement locks the account for about 6 days without completing, and it can only be cleared after that waiting period. If you use siltcli 2.0.4, update to 2.0.5: from upgrade 512 on, 2.0.4 no longer stops a coldkey swap announcement.

**Unstake and stop validating before you swap a coldkey.** A swap doesn't move your SILT stake, your nominations or your validator role; they stay with the old coldkey. Do it before you announce the swap, because an announcement locks the account. A validator's bond takes 28 eras to unbond.

## Options for every command

These go before the command, for example `siltcli --network silt-mainnet --json wallet balance`.

| Option | What it does |
| --- | --- |
| `--network`, `-n` | The network name, or a `ws://` endpoint. Env: `SILT_NETWORK`. |
| `--fallback-endpoints` | Other `ws://` endpoints to try if the first can't be reached. `none` turns this off. |
| `--archive-endpoints` | Archive endpoints for reads older than the first endpoint keeps. `none` turns this off. |
| `--retry-forever` | Never give up on connection failures; keep trying the endpoints. |
| `--wallet`, `-w` | The wallet name. Env: `SILT_WALLET`. |
| `--wallet-hotkey`, `-H` | The hotkey name inside the wallet. |
| `--wallet-path` | The folder that holds the wallets. |
| `--json` | Print machine-readable JSON. |
| `--quiet`, `-q` | Print less. |
| `--verbose`, `-v` | Log more on stderr: `-v` connections, `-vv` full debug, `-vvv` raw frames. |
| `--yes`, `-y` | Skip the confirmation prompts. Use it only in scripts you have already checked. |
| `--dry-run` | Show the fee and effects without sending. |
| `--max-registration-deposit` | Allow up to this much SILT to be locked for registering a recipient automatically. |
| `--max-controller-refill`, `--no-refill-controller` | Limit or turn off automatic top-ups of a protected account's controller. |
| `--mev-shield` | Not available on Silt. Transactions are sent in the clear. Shielded transactions are removed in runtime 514. |
| `--signer`, `--signer-address`, `--extension-source`, `--extension-browser`, `--extension-bridge` | Sign with a browser extension, a Ledger or Polkadot Vault instead of the wallet's own key. |

## For scripts and agents

Every command takes `--json`. `siltcli tools` prints a machine-readable list of every operation, for agents. `siltcli explain CODE` explains an error code in plain words, and `siltcli query`, `siltcli tx` and `siltcli call` reach any chain read or call directly. Check a transaction in a finalized block before you treat it as final. [RPC and extrinsics](developers.md) shows how.

## Older versions

The tool for the first Silt chain is archived: [siltcli for Silt v1](archive-siltcli.md).
