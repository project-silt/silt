# Launch Silt mainnet

> **Consensus rollout.** This guide describes the original NPoS release rules. The planned Silt Consensus Protocol handoff at block 400,001 awaits an authorized production upgrade. [Design, tradeoffs and rollout status](silt-consensus.md)


Silt starts with zero SILT. One miner can produce the first block, and anyone with the same public chain specification can join. Mining pays participants while stake is distributed. Four funded validators must be elected before the handoff can begin. Subnet registration opens after the first finalized nominated proof-of-stake (NPoS) block. [Issuance and election rules](tokenomics.md)

A chain starts when its first block is mined. Publishing source code, building an image or preparing the genesis does not start it. The steps below can be completed with mining disabled until the announced opening.

## Prepare the release

For quantum-resistant public connections, use the [authenticated RPC, relay and peer launch profile](../packages/mainnet/PQ-ENDPOINTS.md), including its built-in wallet TLS client and reserved peer addresses.

1. **Choose the founding keys.** Three offline ML-DSA steward accounts will control runtime upgrades. Two signatures are required. A single founder can hold all three keys initially; people evaluating the launch should know who holds them. Restore each encrypted backup on its intended device and confirm its public account. Export the three public records and combine them into `stewards.json` using `silt-wallet steward-genesis`. The genesis gives the stewards no SILT. A separate release key signs software downloads. [Steward commands](../substrate/clients/RELEASE-STEWARDS.md) · [Release signing](../packages/silt-testnet/RELEASE-MANIFEST.md)
2. **Choose the opening terms.** Set a UTC opening far enough ahead for others to verify and install the release. Pick the minimum validator self-bond in SILT. The preparation command sets the minimum signing stake to three minimum self-bonds, so any three of four elected validators can sign even if all nominations back the fourth.
3. **Prepare the host.** Use a machine with a persistent disk, an accurate clock and a reachable peer port. Keep at least one archival node for newcomers to sync from. For the authenticated launch profile, expose the bootnode TLS stream on public port 30333 and use its pinned dialer. A node using ordinary discovery on 30333 uses classical transport. The separate gateway for mixed deployments uses port 30334. Keep administrative RPC on loopback. [Public bootnode gateway](../packages/silt-testnet/PUBLIC-BOOTSTRAP.md)
4. **Build and calibrate.** From the reviewed chain checkout, build the operator image. Measure one mining thread on each starting host with the CPU allocation it will actually use. Add those hash rates and multiply by three to estimate initial difficulty. Use an integer from 1 through 4,294,967,295. With one starting miner, use just its measurement. Difficulty adjusts on-chain as hash power changes. [Mining and block times](tokenomics.md#mining-and-block-times)

```sh
export SILT_IMAGE=silt:launch-operator
docker build --target operator -f packages/silt-testnet/docker/SDK.Dockerfile -t "$SILT_IMAGE" .
docker run --rm --network none "$SILT_IMAGE" silt-miner-benchmark 1 1000 32768
```

The build uses the pinned public base images and Cargo lockfiles. The benchmark reports `hashes_per_second`. Use the release build for the platform you will run. A public release needs a tested binary or image for each platform it advertises.

## Make and verify genesis

From the same checkout, set the variables below to the actual agreed values. `OPENING_UTC` uses a UTC timestamp ending in `Z`. `SELF_BOND` is in SILT, `MATURITY` is a positive block count, and `DIFFICULTY` is the calibrated integer. Keep the operator directory outside any public repository.

```sh
umask 077
export SILT_HOME="$HOME/silt-mainnet"
mkdir -p "$SILT_HOME/keys" "$SILT_HOME/signer" "$SILT_HOME/node"
python3 packages/mainnet/prepare.py --image "$SILT_IMAGE" \
  --stewards "$STEWARD_EXPORT" --start "$OPENING_UTC" --difficulty "$DIFFICULTY" \
  --self-bond "$SELF_BOND" --maturity "$MATURITY" --output "$SILT_HOME/public"
export GENESIS=$(jq -er .genesisHash "$SILT_HOME/public/genesis-report.json")
```

To include a founding message, add `--message "Your exact words"` to the preparation command. The text is stored as UTF-8 in block zero, so even a punctuation change produces a different genesis hash. Anyone with the raw specification can read it. An archival node can also return it through `state_getStorage` using the hex encoding of `silt:genesis:message` and the block-zero hash.

The preparation tool checks that four miners could each earn a spendable self-bond plus its 0.001 SILT fee by the block before the earliest election. It counts whole 0.25 SILT mining rewards for each payout address. Actual election timing depends on who mines, acquires SILT and submits a bond. It checks the reviewed runtime fingerprint, constructs the live chain specification and opens it on an offline observer to read block zero. The output contains the public raw spec, runtime Wasm, chosen inputs and genesis report. Keep the original spec. Regenerating it with a different start, difficulty or steward changes the chain.

Start the founding node as an observer to obtain its persistent peer identity. These shell functions use Docker, Python 3.9 or newer, and `jq`. The spending wallet is available only to the CLI. The node mounts an initially empty directory for its future validator signing key.

```sh
start_silt() {
  docker run -d --name silt-mainnet --restart unless-stopped --stop-timeout 45 \
    --user "$(id -u):$(id -g)" -e HOME=/state \
    --mount "type=bind,src=$SILT_HOME/node,dst=/state" \
    --mount "type=bind,src=$SILT_HOME/signer,dst=/signer,readonly" \
    --mount "type=bind,src=$SILT_HOME/public,dst=/chain,readonly" \
    -p 30333:30333 -p 127.0.0.1:9944:9944 "$SILT_IMAGE" \
    silt-sdk-node --chain /chain/silt-mainnet.raw.json --base-path /state \
    --database paritydb --sync full --state-pruning archive --blocks-pruning archive \
    --listen-addr /ip4/0.0.0.0/tcp/30333 --no-mdns --no-telemetry \
    --rpc-external --rpc-methods safe "$@"
}
silt() {
  docker run --rm -it --network container:silt-mainnet \
    --user "$(id -u):$(id -g)" -e HOME=/keys \
    --mount "type=bind,src=$SILT_HOME/keys,dst=/keys" \
    --mount "type=bind,src=$SILT_HOME/signer,dst=/signer" "$SILT_IMAGE" \
    siltcli --home /keys --rpc http://127.0.0.1:9944 --genesis "$GENESIS" "$@"
}
start_silt
```

Read the running node’s genesis and peer identity. The genesis must match the report. For strict transport, distribute the bootnode certificate, hostname and peer ID, and have joiners dial their local connector with `--reserved-only`. For ordinary discovery, give joiners the bootnode address `/dns4/YOUR_PUBLIC_HOST/tcp/30333/p2p/YOUR_PEER_ID`. Check from outside the host that it can be reached. If the only seed is behind a router without port forwarding or a public address, newcomers cannot discover it through that address.

```sh
rpc() {
  curl --fail --silent --show-error -H 'Content-Type: application/json' \
    --data "$(jq -nc --arg m "$1" --argjson p "$2" '{jsonrpc:"2.0",id:1,method:$m,params:$p}')" \
    http://127.0.0.1:9944 | jq -er .result
}
test "$(rpc chain_getBlockHash '[0]')" = "$GENESIS"
rpc system_localPeerId '[]'
```

**Publish before enabling mining.** Distribute a signed manifest covering the operator image or binary, wallet, CLI, raw spec and runtime. Include the genesis hash, UTC opening, bootnode address, maturity and minimum bond. Give people the release-key fingerprint over a separately trusted channel. Build the wallet with the release’s `SILT_MAINNET_RPC`, `SILT_MAINNET_RPC_CERT` and `SILT_MAINNET_GENESIS`. Verify it against the live observer before distributing the wallet build. [Signing and verifying downloads](../packages/silt-testnet/RELEASE-MANIFEST.md) · [Wallet connections](../packages/silt-testnet/TRANSPORT-SECURITY.md)

## Start mining

Create an encrypted ML-DSA account. Copy its encrypted `$SILT_HOME/keys/accounts/operator/wallet.key` to offline storage. Restore a copy under `$SILT_HOME/keys/restored.key` and verify that copy against the account. Read the public receiving address and assign it to `PAYOUT`. The miner receives only this public address. Private wallet material is needed to spend or bond SILT.

```sh
silt wallet create
silt wallet verify-backup /keys/restored.key
silt wallet show
```

Replace the observer process with a miner on the same database. The state, peer identity and keys live in the mounted directories. Start it before the opening if desired. The released node waits for its UTC clock to reach the agreed time. A public genesis fixes the rules in advance; the network can enforce when it accepts a block but cannot certify when somebody began computing its proof.

```sh
docker stop -t 45 silt-mainnet && docker rm silt-mainnet
start_silt --mine-to "$PAYOUT"
silt status
```

Look for a rising best height and a credit to the miner’s payout address. Before the first checkpoint the best chain is provisional. If the sole miner goes offline, no blocks or rewards accrue. Restart on its original disk to continue from the same history. A newcomer runs the same node with the verified raw spec and `--bootnodes "$BOOTNODE"`. It can observe or add `--mine-to` with its own receiving address. [CLI guide](siltcli.md)

To join with Docker on a different host, verify the signed downloads, load the operator image and set `SILT_IMAGE` to its ID from the release report. Create the directories and define `start_silt`, `silt` and `rpc` as above. Set `GENESIS` and `BOOTNODE` from the verified release. An observer joining during the mining phase can then run the following commands. After the switch, add `--election-anchor "$ANCHOR"` to `start_silt` using the published election height and hash.

```sh
mkdir -p "$SILT_HOME/public"
cp downloads/artifacts/silt-mainnet.raw.json "$SILT_HOME/public/"
start_silt --bootnodes "$BOOTNODE"
rpc system_health '[]'
test "$(rpc chain_getBlockHash '[0]')" = "$GENESIS"
```

A participant who has installed the native node and CLI can mine from their terminal. Set `BOOTNODE` to the published multiaddress, keep the raw specification on disk, and leave the mining process running. In a second terminal, `siltcli --genesis "$GENESIS" status` shows the local account and head. Once NPoS is active, a new observer or validator also supplies the published election anchor.

```sh
siltcli wallet create
siltcli mine --chain ./silt-mainnet.raw.json --base-path ./silt-node \
  -- --bootnodes "$BOOTNODE" --state-pruning archive --blocks-pruning archive
```

## Bond, compare the election and switch to staking

Once the spendable balance covers your bond plus its quoted fee, create a separate online session key and authorize it with your spending wallet. Keep the signing seed private, mode 0600. Each validator needs its own session key, peer identity and durable database. A nominator can back a candidate without running a node.

```sh
docker run --rm --network none --user "$(id -u):$(id -g)" \
  --mount "type=bind,src=$SILT_HOME/signer,dst=/signer" "$SILT_IMAGE" \
  silt-wallet keygen /signer/validator.key
silt bond "$SELF_BOND" --session-key /signer/validator.key
silt election
```

Block 371,200 is the earliest founding election. With fewer than four funded candidates, mining continues past height 400,000 if necessary. Once four qualify, each operator reads `silt election` from their independently synchronized node. Compare genesis, election height, exact block hash and committee over an authenticated channel. Two pre-checkpoint mining histories can give different results. Reconcile any disagreement before pinning an election. This one-time human check anchors the funded election.

When the elected operators agree, set `ANCHOR` to the reported `HEIGHT:0xHASH`. On each elected validator, restart with that anchor, the original database and the session key authorized by its bond. Keep mining enabled on at least one node throughout the overlap. Configure direct peer connections between elected signers with the verified addresses of their peers. An observer relays blocks but cannot forward checkpoint votes.

```sh
docker stop -t 45 silt-mainnet && docker rm silt-mainnet
start_silt --mine-to "$PAYOUT" --validator-key /signer/validator.key \
  --election-anchor "$ANCHOR" --reserved-nodes "$PEER_ONE" "$PEER_TWO" "$PEER_THREE"
silt status
silt rewards
```

Set `PEER_ONE`, `PEER_TWO` and `PEER_THREE` to the three other elected validators’ reachable multiaddresses. On a four-seat network three signing validators can continue when one is offline. Two can never finalize alone. Once the election has qualified, the final PoW block is its height plus 28,800. Its child is the first NPoS block. Validators certify mining checkpoints during the overlap, so a functioning signing quorum is needed before the cutoff as well. If the terminal checkpoint cannot be certified, the chain waits there. Verify both hashes, the first staking subsidy and a later finalized head from independent nodes. Publish the agreed election anchor with the joining information. A node joining after the switch supplies both `--bootnodes "$BOOTNODE"` and `--election-anchor "$ANCHOR"` while syncing from the verified raw spec.

After the switch, the mining flag stops searching for work automatically. Eligible validators keep signing. Only a produced block receives the subsidy. NPoS gives each scheduled proposer a turn every three seconds; outages, missed turns and network delays can lengthen the interval between finalized blocks. [Voting and rewards](tokenomics.md#how-votes-and-block-rewards-work)

## Publishing and approving upgrades

Stewards can inspect the roster and prepare proposals during mining. The chain accepts on-chain approvals after the first NPoS block. Two of the three founding stewards can then approve an exact successor runtime. A proposal specifies the chain, roster generation, runtime versions, code hash and activation height. The production notice period is at least 57,600 produced blocks, about two days at target. An incoming steward must prove possession of its own key. Publish the source and candidate Wasm before collecting approvals. Network protocol or host changes also require operators to install compatible node software. [Offline approvals and steward rotation](../substrate/clients/RELEASE-STEWARDS.md)

Back up the stopped validator’s database, signing journal, peer identity, session key and election anchor together. Start only one live signer for a given key. A pruned observer can serve current balances; a new node replaying from genesis needs archival peers. [Pruning and disk measurements](../substrate/localnet/MARKET_DISK.md) · [Current launch assurance](review.md)

## Check the release on your own hardware

The solo rehearsal uses the full mainnet heights and disposable keys. It checks zero issuance at genesis, the announced opening, the first mining retarget, bonding, nomination and a restart on the same database. The second rehearsal shortens the mining window so four validators can complete the handoff in one sitting. It checks that three candidates cannot open NPoS early, the one reward at the switch, and continued finality with one validator offline. Both run locally and write observations to fresh files. [Solo startup results](../packages/mainnet/verified-solo-start.json) · [Four-validator results](../packages/mainnet/verified-short-handoff.json)

```sh
python3 packages/mainnet/rehearse.py --image "$SILT_IMAGE" --output solo-rehearsal.json
python3 substrate/localnet/sdk_launch_quorum.py --image "$SILT_IMAGE" --output handoff-rehearsal.json
```
