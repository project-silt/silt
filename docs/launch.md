# Run a node

This page is for people who run a Silt node: one that follows the chain, one that serves RPC, or a chain validator. The steps below set up a full node from the signed node release.

## Use an AI agent

You can have an AI coding agent, such as [Claude Code](https://claude.com/claude-code), walk through running your node with you. It can run the commands, read the output and fix problems as they come up. Point it at [siltnetwork.org/llms.txt](https://siltnetwork.org/llms.txt) first. That file lists Silt's key facts and pages in plain text.

**Never paste a seed phrase, password or key file into an agent**, or into any chat. When a step asks for a password, type it yourself at the prompt in your own terminal. An agent never needs your secrets to help, and anything you paste can be stored or logged.

## Kinds of node

- **Observer.** Follows and checks the chain and serves RPC on your machine.
- **Archive, RPC and indexer node.** Keeps full history for others to query. The node already keeps 8 compiled runtimes cached, so you don't need to set `--runtime-cache-size`. [Details](silt-consensus.md#archive-rpc-and-indexer-nodes)
- **Chain validator.** Runs the chain and earns SILT for itself and the people who stake behind it. Silt starts with one chain validator, run by the founder, and more join after testing. [Become a validator candidate](become-validator.md) · [How to start one safely](silt-consensus.md#starting-a-new-validator) · [How validators are chosen](silt-consensus.md)

## Run a full node

A full node follows and checks the chain. It does not validate, so it needs no keys. If you mined on the first Silt chain, use these steps to switch: run the new node on a **new** database folder, not the mining node's.

### Stop any old miner first

If you ran a miner, stop it before you start the new node. The old miner uses the same RPC port (9944), and it restarts by itself.

```bash
sudo systemctl disable --now silt-miner   # if you ran it with systemd
docker rm -f silt-miner                   # if you ran it with Docker
```

Keep its database until your new node is in sync.

### 1. What you need

- To run the node file: a Linux computer with an x86-64 (Intel or AMD) processor. At launch there is no node file for macOS or for ARM computers. The Docker image (see Docker below) is x86-64 only. On an ARM computer it runs only under x86-64 emulation, which is slow and not recommended for a chain validator. An ARM build is planned.
- At least 4 GB of memory (8 GB recommended for a chain validator) and 2 CPU cores.
- At least 100 GB of free disk to start. Plan for about 200 GB for the first year, and watch it: the chain keeps every block. Keeping full history with `--state-pruning archive` needs more.
- Watch memory use. Restart the node during a quiet period if it passes about 70%.
- OpenSSL 3.5 or later, which the signature check needs. Check with `openssl version`. On a Mac, install `openssl@3` with Homebrew: the built-in LibreSSL can't verify these signatures.
- `curl`, `sha256sum` (on a Mac, `shasum -a 256`) and `jq`.

### 2. Download the release

From https://github.com/project-silt/silt/releases/tag/silt-mainnet-v2.0.0, download the node, `node-subtensor-linux-amd64`. Also download `SHA256SUMS`, `SHA256SUMS.sig` and `release-public.pem`.

### 3. Check the key, the signature and the file

Run each check. If any one fails, stop and don't run the file. The copy of the key on the release is only for convenience. What you trust is the fingerprint printed on this page, which comes from siltnetwork.org, a different place from GitHub. Compare the fingerprint first, and only then check the signature.

```bash
# the key's fingerprint must be exactly f0dc3f1501c613848a95a58f9f47e10e823f700362b638d9bd172ce37bac690f
openssl pkey -pubin -in release-public.pem -outform DER | sha256sum

# must print "Signature Verified Successfully"
openssl pkeyutl -verify -rawin -pubin -inkey release-public.pem -in SHA256SUMS -sigfile SHA256SUMS.sig

# must print "node-subtensor-linux-amd64: OK" (on a Mac: shasum -a 256 -c SHA256SUMS --ignore-missing)
sha256sum -c SHA256SUMS --ignore-missing

chmod +x node-subtensor-linux-amd64
```

On macOS, `sha256sum` may warn that 1 line is improperly formatted. That is the image comment line, and it is expected.

### 4. Check the genesis

Download `mainnet-genesis.json`, `mainnet-genesis.sig` and the raw spec, `silt-mainnet-v2.raw.json`, from https://siltnetwork.org/. A copy of all three is at https://raw.githubusercontent.com/project-silt/project-silt.github.io/main/. Then:

```bash
# must print "Signature Verified Successfully"
openssl pkeyutl -verify -rawin -pubin -inkey release-public.pem -in mainnet-genesis.json -sigfile mainnet-genesis.sig

# these two lines must be identical
jq -r .raw_spec_sha256 mainnet-genesis.json
sha256sum silt-mainnet-v2.raw.json | cut -d' ' -f1

# must print silt-mainnet-v2
jq -r .chain mainnet-genesis.json

# the genesis hash
jq -r .genesis_hash mainnet-genesis.json
```

siltcli checks this for you against the signed genesis file. To check by hand, ask any node:

```bash
curl -s -H 'Content-Type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"chain_getBlockHash","params":[0]}' https://rpc.siltnetwork.org
```

The result must equal `genesis_hash` in the signed `mainnet-genesis.json`.

### 5. Start the node

```bash
./node-subtensor-linux-amd64 --chain silt-mainnet-v2.raw.json --base-path ~/silt-node \
  --name "<your node name>" \
  --rpc-port 9944 --rpc-methods safe
```

- Replace `<your node name>` with a name you choose.
- Without `--validator` this is a full node.
- The startup log (and the `system_version` RPC) shows the node's build, `4.0.0-dev-b9b5ca7f170`, while the chain runs runtime spec 508 (`state_getRuntimeVersion`). That is expected. The node has no `--version` flag; in Docker, read the build with `docker logs silt-node 2>&1 | grep -m1 version`. It doesn't mean you downloaded the wrong file.
- Output from this binary's benchmark, measure and dev-chain commands reflects that build, not the live chain. Read live values from the chain itself.
- If you add your own `--bootnodes` or `--reserved-nodes`, also give `--pq-peer-pin <peer id>=<pin>` for each, or the node refuses to start. The pins for the published boot nodes are in the signed raw spec, which you checked against the signed manifest in step 4.
- The two boot nodes are carried in the published chain spec, so the node finds them by itself. They are listed here so you can compare them with the spec:

```
/dns4/boot1.siltnetwork.org/tcp/30333/p2p/12D3KooWEifqScBC1LbHKd1B2Hiyxnno6Gu6EnUwL3nG22w16Yvv
/dns4/boot2.siltnetwork.org/tcp/30333/p2p/12D3KooWLHy4GyuiJ25xZxwHYDkEq1FjSqQJJxBCe3ds7eQdP8uf
```

- If the node won't start, or finds no peers after a few minutes, see "If the node won't start or finds no peers" below. Don't add `--bootnodes` by hand.
- RPC listens on your own computer only. Don't expose it.
- Other nodes may see your node name, so keep it free of anything personal.
- Press Ctrl-C to stop. Run the same command to resume.

### If the node won't start or finds no peers

Every link between Silt nodes uses post-quantum encryption, and each boot node, reserved node and sentry node is pinned to its post-quantum key. A node refuses to start if one of them has no pin. The error reads:

```
every reserved, sentry and boot node needs a post-quantum key pin (--pq-peer-pin or the chain spec's siltPqPeerPins); missing: …
```

To fix it:

1. If you use only the published spec and its boot nodes, download the current signed spec again (step 4). It carries the boot nodes' pins. Don't add `--bootnodes` by hand.
2. For each `--reserved-nodes` entry (or extra `--bootnodes` entry), add `--pq-peer-pin PEER_ID=PIN`. Get the pin from that node's operator. They print it with `node-subtensor pq-pin --chain SPEC_FILE --base-path THEIR_BASE_PATH`.
3. A pin is 64 lowercase hex characters. A peer can have at most two, and the second only while its key is being rotated.
4. If the node starts but gets 0 peers, and `pin_mismatch` shows in `silt_pqnet_refusals_total`, the pin is wrong or the peer changed its key. Get the current pin from the operator, or download the current spec.

### 6. Check that it syncs and finalizes

- The log shows `Imported #N` and `Idle (P peers), best: #B, finalized #F`, with at least one peer and `F` rising.
- The node's block 0 must have the genesis hash from step 4:

```bash
curl -s -H 'Content-Type: application/json' -d '{"id":1,"jsonrpc":"2.0","method":"chain_getBlockHash","params":[0]}' http://127.0.0.1:9944
```

- Once caught up, `isSyncing` must be `false`, and your best block should be close to the one on [Siltapp](https://siltapp.io):

```bash
curl -s -H 'Content-Type: application/json' -d '{"id":1,"jsonrpc":"2.0","method":"system_health","params":[]}' http://127.0.0.1:9944
```

- Finality: get the finalized head, then read its header. The block number is in hex (for example `0x1a4`). Run both commands again after a minute: the number should be larger.

```bash
curl -s -H 'Content-Type: application/json' -d '{"id":1,"jsonrpc":"2.0","method":"chain_getFinalizedHead","params":[]}' http://127.0.0.1:9944
curl -s -H 'Content-Type: application/json' -d '{"id":1,"jsonrpc":"2.0","method":"chain_getHeader","params":["<hash from the line above>"]}' http://127.0.0.1:9944
```

### Docker on a Mac or Linux computer

Do steps 2 to 4 first. You don't need the node file. These steps were tested on a Mac and on Linux. They have not been tested on Windows. Windows users can try WSL2 and follow the Linux steps; that is untested.

The image is `ghcr.io/project-silt/silt-node` (tag `v2.0.0`). It is built for x86-64 (`linux/amd64`) only.

- On an x86-64 Linux PC, Docker runs it directly. On an Intel Mac, Docker Desktop runs it in its Linux VM without emulation.
- On Apple Silicon or another ARM computer, Docker can run the `linux/amd64` image only under emulation (Rosetta or QEMU). It is untested and slower. Use an x86-64 machine for a chain validator or a public RPC. An ARM build is planned.

Pull the image by its digest only. The digest is listed in the signed `SHA256SUMS`. Read it from the file you verified and compare it with the one you pull:

```bash
grep "ghcr.io/project-silt/silt-node@sha256:4d704f840eb38480ccb9f3396e71cbbb591639af5b7f7790c25457e418be84fc" SHA256SUMS   # must print a line (it is a comment line, so sha256sum -c skips it)
```

Put the checked genesis files and raw spec in `$HOME/silt-spec`.

```bash
docker volume create silt-node-data
docker run -d --name silt-node --restart unless-stopped -m 4g \
  -v silt-node-data:/data -v "$HOME/silt-spec":/spec:ro -p 127.0.0.1:9944:9944 \
  ghcr.io/project-silt/silt-node@sha256:4d704f840eb38480ccb9f3396e71cbbb591639af5b7f7790c25457e418be84fc --chain /spec/silt-mainnet-v2.raw.json --base-path /data \
  --name "<your node name>" \
  --rpc-port 9944 --rpc-external --rpc-methods safe
docker logs -f silt-node
```

To accept connections from other nodes, also add `-p 30333:30333` and open TCP port 30333 in your firewall. A node works without it. `--rpc-external` is needed inside the container. `-p 127.0.0.1:` keeps RPC on your own computer. In PowerShell, put the command on one line. Step 6 works the same way.

Your node finds the network by itself. Sync a new node from the network, not over RPC and not from other new nodes. Keep your database and node key on persistent storage, and back up your wallet's recovery phrase: that is the one thing that can't be recovered from the network.

## How upgrades are approved

The chain's rules (its runtime) change only through signed upgrades. Two of three steward keys must approve the exact runtime code, and the upgrade takes effect at once when two of them approve it. The chain enforces no notice period, and the founder holds all three keys today. We announce upgrades in advance when it is safe to. In Silt the keys switch off at block 2,592,000 (the chain's own count; Siltapp shows it as #2,992,000). [Governance](../GOVERNANCE.md)

**Why stewards?** An unscheduled or unsigned change to the rules would be a way to take over the chain. Requiring two signatures on published code makes each change visible and checkable. After block 2,592,000, no key can change the rules.
