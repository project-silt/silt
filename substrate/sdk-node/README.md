# Silt SDK node

## Join public mainnet

To sync an observer or mine SILT, verify the signed founding release and use its raw chain specification (`silt-mainnet.raw.json`) with the published bootnodes. Compare your node’s block-zero hash with the verified mainnet genesis before mining. The joining guide provides the release, peer addresses, and commands. [Join Silt mainnet](../../docs/join.md)

## Start an independent test network

This node uses the Polkadot SDK client, ParityDB, Wasm executor, transaction pool, public JSON-RPC, litep2p network and import queue. The Silt queue verifies SHA-384 mining work and stake-elected ML-DSA-65 checkpoint certificates. Nodes execute the runtime stored in the chain. The standalone testnet uses generic SS58 prefix 42 and a Silt-compatible signer.

Build the SDK node with Cargo and a protobuf compiler available on the build path. The operator package includes the tested runtime Wasm and launch parameters. To generate a raw chain specification for your own test network and start its node, run the following commands with your selected paths.

```sh
silt-sdk-node build-spec --parameters parameters.json --runtime-wasm silt_runtime.wasm > raw.json
silt-sdk-node --chain raw.json --database paritydb --base-path ./silt-data \
  --listen-addr /ip4/0.0.0.0/tcp/30333 \
  --bootnodes /ip4/192.0.2.1/tcp/30333/p2p/PEER_ID
```

Replace the example bootnode address with an actual peer and compare the raw specification and genesis hash with other operators. The SDK handles peer identity separately from account and consensus signing. Add `--mine-to ADDRESS` to mine to a Silt wallet. Use `--validator-key KEY_FILE` to vote once the account has earned SILT, bonded, and been elected. The seed file must contain 32 bytes and have owner-only permissions. An observer needs neither flag. The optional `--mine-until HEIGHT` stops local mining at the chosen height while peer import continues.

## First election and recovery

Query `silt_electionManifest` over JSON-RPC. The result is null until the current mining branch has a funded election. Compare its genesis, height, hash and committee with independently verified operator records. Restart with `--election-anchor HEIGHT:0xHASH` to install the agreed checkpoint. The database retains this choice across restarts. A conflicting configured election is rejected. Mining may continue provisionally until its terminal height while operators agree. Staking blocks require a certificate from the elected committee.

Keep the node database and the complete `chains/silt-sdk-testnet/silt-votes` directory together. Stop the signing process before moving or backing up its state. Use exactly one active copy of a validator key. The unresolved slot's signing journal and retry state are witnessed by the database before the node returns a ballot. A journal mismatch stops signing. An operator missing recent signing history can run an observer and rotate to a fresh authorized key. Restoring an old database and old journal together requires operator knowledge of subsequent signing activity. The local witness cannot establish what another copy of a key has signed.

Validators retain proposed block bodies for recovery until the corresponding height is finalized. Cleanup uses bounded database transactions and resumes after a restart. The SDK database's selected pruning policy separately controls ordinary blocks and historical state. For an independent testnet, keep an archive available for replay from genesis.

The import queue executes every incoming block. When a certificate selects a mining fork, the node records the certified block and its pending proof together, then finalizes the known block and updates the canonical index atomically. A restart resumes an interrupted finalization. Certified staking blocks require no cumulative mining-work record.

The original partition drill preserved one public database that reported best height 31 and finalized height 32. On a fresh copy the repaired node selected the existing certified block at 32, including its original state root. The [paired Docker observations](tests/verified-terminal-head-recovery.json) record both binaries and their RPC results. With the saved database volume and either recorded image on the local machine, this command reproduces one observation from the repository root.

```sh
docker run --rm --network none \
  --mount type=volume,source=silt-sdk-stalled-public-history-01,target=/evidence,readonly \
  --mount type=tmpfs,target=/scratch,tmpfs-size=900000000 \
  --mount "type=bind,source=$PWD/substrate/sdk-node/tests/inspect_terminal_db.py,target=/probe.py,readonly" \
  --entrypoint python3 IMAGE_ID /probe.py
```
