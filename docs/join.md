# Mine SILT on mainnet

Silt mainnet has been live since December 4, 2026. It is a CPU proof-of-work chain, and anyone can mine. You need a Linux computer (x86-64 or ARM64), or Docker on a Mac or Windows PC, and the signed **v47** release. There was no presale and there is no founder allocation. Until block 400,000, mining is the only way new SILT is created. [Live explorer](https://siltapp.io/#explorer) · [Download v47](https://github.com/project-silt/silt/releases/tag/silt-mainnet-v47-linux)

**v47 is required before block 300,000 (around December 15, 2026).** Block 300,000 is where the chain installs the v47 rules on itself. Nodes on v46 or older can't follow it past that block. Don't install v46. If you already mine, keep your payout address and database and switch to v47. See [Upgrade an existing node](#upgrade-an-existing-node).

## Use an AI agent

You can have an AI coding agent, such as [Claude Code](https://claude.com/claude-code), walk through these steps with you. It can run the commands, read the output and fix problems as they come up. Point it at [siltnetwork.org/llms.txt](https://siltnetwork.org/llms.txt) first. That file lists Silt's key facts and pages in plain text.

**Never paste a seed phrase, password or key file into an agent**, or into any chat. When a step asks for a password, type it yourself at the prompt in your own terminal. An agent never needs your secrets to help, and anything you paste can be stored or logged.

## Key facts

| Item | Value |
| --- | --- |
| Release | v47, tag `silt-mainnet-v47-linux`, runtime `silt-pq` spec 47. Required before block 300,000. |
| Platforms | Linux x86-64 and Linux ARM64 (native programs). Mac and Windows through Docker. |
| Genesis hash | `0x3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b` |
| Release manifest SHA-256 | `5611970d4afeffc6f22ec03bbe8e865c94771827cf3d0fedebd750cf7f5da24c` |
| Release key fingerprint | `f0dc3f1501c613848a95a58f9f47e10e823f700362b638d9bd172ce37bac690f` |
| Block reward | 0.25 SILT per mined block, spendable after 100 more blocks |
| Block target | 3 seconds on average |
| Last mined block | 400,000. Mining stops there permanently. |
| Peer port | TCP 30333. Outbound access is enough to mine. |
| Local RPC | `http://127.0.0.1:9944` |
| Public RPC | `https://rpc.siltnetwork.org/` and `wss://rpc.siltnetwork.org/ws` |
| Bootnodes (built into the release) | `/dns4/boot.siltnetwork.org/tcp/30333/p2p/QmWao7WASL63Z55Bq6L5mW9tMKPRsH2eqH6g2s6kMLQH6J` and `/ip4/137.184.226.45/tcp/30334/p2p/QmXbeofBrb87FKdTiBygpMG8iFkh8epYLcrFfVmcFTYLVT` |

## What you need

- A Linux machine (x86-64 or ARM64) with Python 3.9 or later, `curl` and `tar`. On a Mac or Windows PC, install Docker Desktop and follow [Mine with Docker](#mine-with-docker-mac-or-windows).
- OpenSSL 3.5 or later to check the release signature. It is the first OpenSSL version that supports ML-DSA-65, the post-quantum signature Silt uses. Debian 13 includes it. On an older system, run the check inside a `debian:trixie-slim` container.
- Disk space for a full copy of the chain's history. It keeps growing as the chain does.
- One CPU core per node. A node mines on one thread. More hashing power gives a better chance of winning each block.

## Step 1: download and verify the release

Work in a new, empty folder. These commands download the four release files and the verification script from the exact v47 source commit. They then check the release signature twice: before and after unpacking.

```sh
mkdir -p ~/silt/release && cd ~/silt/release
R=https://github.com/project-silt/silt/releases/download/silt-mainnet-v47-linux
for f in release.json release.sig release-public.pem operator.tar.gz; do curl -fLO "$R/$f"; done
curl -fL --create-dirs -o packages/mainnet/sign-scp-release.py \
  https://raw.githubusercontent.com/project-silt/silt/f6e9248b1289ce44056b0a1a029842596264f07a/packages/mainnet/sign-scp-release.py
M=5611970d4afeffc6f22ec03bbe8e865c94771827cf3d0fedebd750cf7f5da24c
python3 packages/mainnet/sign-scp-release.py verify-archive "$M" --bundle "$PWD"
tar -xzf operator.tar.gz
python3 packages/mainnet/sign-scp-release.py verify "$M" --bundle "$PWD"
```

Both checks must end with `SIGNATURE VERIFIED`. Keep the script in `packages/mainnet/` as shown, because it looks for its default paths relative to that folder. The release key fingerprint above is built into the script. Before you rely on it, compare it with a copy from someone you trust.

If your OpenSSL is older than 3.5, run the same commands (from `R=` on) inside a container started from `~/silt/release` with `docker run --rm -it -v "$PWD:/r" -w /r debian:trixie-slim bash`. First run `apt-get update && apt-get install -y curl python3 openssl ca-certificates`.

**Why verify?** The node program decides which chain you follow and where your rewards go. A tampered download could mine for someone else or follow a fake chain. The signature proves the files came from the Silt release key. The manifest hash proves they are exactly the files that were reviewed.

## Step 2: get a payout address

Your rewards go to a Silt address. If you already have one from Silt Wallet, siltcli or an earlier miner, use it and skip this step. Mining needs only the public address. The private key never has to be on the mining machine.

To make a new encrypted key with the tool included in the release:

```sh
mkdir -p -m 700 ~/silt/keys
python3 -c 'import getpass, json; print(json.dumps({"password": getpass.getpass("New wallet password: ")}))' \
  | artifacts/bin/silt-wallet keygen-encrypted ~/silt/keys/miner.key
artifacts/bin/silt-wallet address ~/silt/keys/miner.key
```

The last command prints your address, which starts with `5`. Check that you remember the password:

```sh
python3 -c 'import getpass, json; print(json.dumps({"password": getpass.getpass("Wallet password: ")}))' \
  | artifacts/bin/silt-wallet verify-backup ~/silt/keys/miner.key
```

Copy `~/silt/keys/miner.key` to offline storage. Anyone with the file and the password can spend your SILT. Without both, nobody can, including the Silt team. Silt keys use ML-DSA-65, a post-quantum signature, so a Bittensor or Polkadot key won't work here. [Use siltcli instead](siltcli.md) · [Use the browser wallet instead](browser-wallet.md)

## Step 3: sync the chain

Start the node without mining first. It catches up with the network before it spends any effort on blocks.

```sh
cd ~/silt/release
python3 artifacts/run-scp-node.py --base-path ~/silt/node --state ~/silt/state
```

The node finds peers through the bootnodes built into the release and prints `Syncing … target=#…` lines. Check it from a second terminal:

```sh
python3 - <<'EOF'
import json, urllib.request
def rpc(method, params=[]):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    req = urllib.request.Request("http://127.0.0.1:9944", body, {"Content-Type": "application/json"})
    return json.load(urllib.request.urlopen(req, timeout=10))["result"]
print("genesis:", rpc("chain_getBlockHash", [0]))
print("health: ", rpc("system_health"))
print("sync:   ", rpc("system_syncState"))
EOF
```

The genesis must be `0x3ba972a4…ac3b0b`, and `peers` should be at least 1. Wait until `isSyncing` is `false` and `currentBlock` matches the [explorer](https://siltapp.io/#explorer). A new node usually syncs a few hundred blocks per second. If `peers` stays at 0, allow outbound TCP to ports 30333 and 30334.

## Step 4: start mining

Stop the node with Ctrl-C, then start it again with the same folders and your address:

```sh
PAYOUT=5...your address...
python3 artifacts/run-scp-node.py --base-path ~/silt/node --state ~/silt/state --mine-to "$PAYOUT"
```

The node now tries proofs of work continuously. It stops mining by itself after block 400,000. Use the same `--base-path` and `--state` folders each time you restart.

To keep it running after you log out, use a service manager. Here is a systemd example. Replace `you` with your user name:

```ini
# /etc/systemd/system/silt-miner.service
[Unit]
Description=Silt miner
After=network-online.target
Wants=network-online.target

[Service]
User=you
WorkingDirectory=/home/you/silt/release
ExecStart=/usr/bin/python3 artifacts/run-scp-node.py --base-path /home/you/silt/node --state /home/you/silt/state --mine-to 5...your address...
Restart=on-failure
TimeoutStopSec=60

[Install]
WantedBy=multi-user.target
```

Then run `sudo systemctl enable --now silt-miner`, and `journalctl -u silt-miner -f` to watch it.

## Step 5: check your rewards

Paste your address into **Accounts** on Siltapp. It shows each block you mined, the 0.25 SILT reward and the height at which it unlocks. A reward becomes spendable 100 blocks after the block that earned it. [Siltapp accounts](https://siltapp.io/#accounts)

**Why the 100-block wait?** Two miners sometimes find a block at nearly the same moment. The network keeps one and drops the other. The wait means a reward becomes spendable only once its block is safely buried. v47 also has fixed checkpoints at blocks 61,233, 80,000, 82,000, 100,000 and 105,000, and refuses reorganizations deeper than 100 blocks, so the history before them can never be replaced.

## Bond a founding seat (from block 300,000)

From block 300,000, you can permanently bond 10 SILT for a **founding seat**. Under v46 it gives no vote, but it carries over as an eligible Silt v2 seat at block 400,001. [Why founding seats matter](roadmap.md#founding-seats-from-block-300000)

No SILT? The founder gives 11 SILT per person to help people run founding seats. [Founding seat grants](founding-seat-grants.md)

**Before you start:**

- The [explorer](https://siltapp.io/#explorer) shows block 300,000 or later, and your v47 node (Step 3) is synced.
- The account holds at least **10.0001 SILT spendable**: 10 SILT for the bond plus a 0.0001 SILT fee. Mining rewards count once they have matured (100 blocks).
- **The bond is permanent.** The 10 SILT can never be withdrawn or moved, and each account can bond only once.

These steps use the signed siltcli 1.0.0rc5 release next to your v47 node. The bonding flow was tested on local copies of the chain running the real v46 and v47 runtimes. [siltcli 1.0.0rc5 release](https://github.com/project-silt/silt/releases/tag/siltcli-1.0.0rc5)

**1. Download, verify and install siltcli.** It needs Python 3.9 or later, `curl`, and OpenSSL 3.5 or later (as in Step 1). It picks the right file for Linux x86-64, Linux ARM64 or an Apple Silicon Mac.

```sh
mkdir -p ~/silt/siltcli && cd ~/silt/siltcli
R=https://github.com/project-silt/silt/releases/download/siltcli-1.0.0rc5
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)  W=project_silt_cli-1.0.0rc5-py3-none-manylinux_2_36_x86_64.whl ;;
  Linux-aarch64) W=project_silt_cli-1.0.0rc5-py3-none-manylinux_2_36_aarch64.whl ;;
  Darwin-arm64)  W=project_silt_cli-1.0.0rc5-py3-none-macosx_13_0_arm64.whl ;;
esac
for f in release.json release.sig release-public.pem "$W"; do curl -fLO "$R/$f"; done
sha() { python3 -c 'import hashlib,sys; print(hashlib.sha256(sys.stdin.buffer.read()).hexdigest())'; }
openssl pkey -pubin -in release-public.pem -outform DER | sha | grep -qx f0dc3f1501c613848a95a58f9f47e10e823f700362b638d9bd172ce37bac690f \
  && sha < release.json | grep -qx dcab78fd6303952aed674c33c1d95e9137119fbb837644501612550aa81078c9 \
  && openssl pkeyutl -verify -rawin -pubin -inkey release-public.pem -in release.json -sigfile release.sig \
  && grep -q "$(sha < "$W")" release.json && echo "SILTCLI VERIFIED"
python3 -m venv ~/silt/siltcli-env
~/silt/siltcli-env/bin/pip install --no-index --no-deps "./$W"
```

Continue only if it prints `SILTCLI VERIFIED`. The checks confirm the release key, the reviewed manifest, the signature and the wheel's hash. On a Mac, the built-in `openssl` is too old: use Homebrew's (`brew install openssl@3`), or the Node.js check in the release notes.

**2. Point siltcli at your node.** Run these in each new terminal, or add them to your shell profile.

```sh
export SILT_RPC=http://127.0.0.1:9944
export SILT_GENESIS=0x3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b
export SILT_WALLET_BIN=~/silt/release/artifacts/bin/silt-wallet
alias siltcli=~/silt/siltcli-env/bin/siltcli
```

**3. Add your key to siltcli.** This copies the encrypted key from Step 2 into siltcli's wallet folder under the name `miner`. If your key file is somewhere else, change the `cp` line.

```sh
mkdir -p -m 700 ~/.siltcli/accounts/miner
cp ~/silt/keys/miner.key ~/.siltcli/accounts/miner/wallet.key
"$SILT_WALLET_BIN" address ~/.siltcli/accounts/miner/wallet.key \
  | python3 -c 'import json,sys; d=json.load(sys.stdin); print(json.dumps({"name": "miner", "scheme": "ML-DSA-65", **d}))' \
  > ~/.siltcli/accounts/miner/account.json
siltcli --account miner wallet balance
```

Check that the address shown is your mining address and that the balance is at least 10.0001 SILT.

**4. Bond.**

```sh
siltcli --account miner participate
```

siltcli shows **Bond 10 SILT for a seat**, the fee and the total. Type your wallet password at the hidden prompt yourself, then answer `y`. It waits until a mined block includes the bond and prints `Permanent seat bond  10 SILT` with the block number.

**5. Check it.**

```sh
siltcli --account miner status
```

Look for `Seat bond  10 SILT, bonded at block …`. Running `participate` again is refused with `already holds a permanent 10 SILT bond`.

On a Mac or Windows PC, run steps 1 to 5 in a shell inside the same container as your miner: `docker exec -it silt-miner bash`, then `apt-get update && apt-get install -y curl openssl`. Use `/silt/artifacts/bin/silt-wallet` for `SILT_WALLET_BIN`. First copy your key into the container from your computer with `docker cp ~/silt/keys/miner.key silt-miner:/root/miner.key`, and use `/root/miner.key` in the step 3 `cp` line. Delete that copy with `rm /root/miner.key` once step 3 has worked.

## Mine with Docker (Mac or Windows)

The release contains Linux programs. On a Mac (Apple Silicon or Intel) or a Windows PC, run them in a Linux container. Do Step 1 first, using the container command in that step if you need it, and keep the unpacked `~/silt/release` folder. To create a payout address, open a shell from that folder:

```sh
docker run --rm -it -v "$PWD:/silt:ro" -v "$HOME/silt/keys:/keys" -w /silt python:3.12-slim bash
```

Inside it, run the Step 2 commands with `/keys/miner.key` in place of `~/silt/keys/miner.key`, then type `exit`. The key file stays in `~/silt/keys` on your computer.

Then start the miner. Its database lives in a Docker volume called `silt-data`.

```sh
PAYOUT=5...your address...
docker run -d --name silt-miner --restart unless-stopped --stop-timeout 60 \
  -v "$PWD:/silt:ro" -v silt-data:/data python:3.12-slim \
  python3 /silt/artifacts/run-scp-node.py --base-path /data/node --state /data/state --mine-to "$PAYOUT"
docker logs -f silt-miner
```

The container doesn't need any published ports to mine. To sync before mining, start it once without `--mine-to` and wait until the logs show it has caught up. Then run `docker rm -f silt-miner` and start it again with `--mine-to`. The volume keeps the database.

## Upgrade an existing node

If you mined on an earlier release, including v46, stop that node cleanly and keep its database. Verify v47 as in Step 1. Then start v47 with the **same** database folder and the **same** payout address:

```sh
python3 artifacts/run-scp-node.py --base-path "$YOUR_EXISTING_DB" --state ~/silt/state --mine-to "$YOUR_ADDRESS"
```

Your address and balance stay the same. If you only use a wallet, you don't need to do anything.

## After mining ends

Block 400,000 is the last mined block. From block 400,001, Silt v2 takes over: bonded seats produce and finalize blocks instead of miners. Anyone with 10 SILT and a computer that stays online can take a seat and share the block rewards. [What a seat node needs](silt-consensus.md#what-a-seat-node-needs) From block 300,000 you can already bond 10 SILT for a founding seat that carries over to v2. [How to bond](#bond-a-founding-seat-from-block-300000) Mined SILT carries over unchanged. If Silt v2 isn't live at block 400,001, the founding validator finalizes blocks as a bridge, with no block reward paid, so supply stays at about 100,000 SILT until v2 arrives. [The plan](roadmap.md) · [How Silt v2 consensus works](silt-consensus.md)
