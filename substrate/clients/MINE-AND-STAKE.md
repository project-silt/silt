# Historical mining and NPoS staking walkthrough

The staking commands and receipts below describe the earlier NPoS practice launcher. The current checkout creates a private v42 SCP genesis and uses pinned quantum-resistant RPC. Use the current personal guide for a fresh wallet and mining practice. [Private v42 personal localnet](../../packages/silt-testnet/PERSONAL-LOCALNET.md)

On a fresh Silt chain, miners earn the first SILT by producing proof-of-work blocks. A miner can keep that SILT, send it to another account or bond some to become a chain validator. After the handoff to nominated proof of stake (NPoS), elected validators sign blocks and can share rewards with people who nominate them. Both roles earn SILT.

If your existing personal localnet already shows **PoS** and you want to try nominating, keep its current settings and jump to [Stake from a second wallet](#stake-from-a-second-wallet). Each saved localnet retains its original genesis, port and Docker image ID. Changing the image tag in your shell affects new chains only.

## Start a private practice chain

You need Docker running, Python 3.9 or later, and a terminal in the Silt repository root. Run `./siltcli localnet --help` there to check the launcher. Docker supplies both the wallet and the node for this exercise. Select a fresh practice directory and a free local port. If the directory below already contains `localnet.json`, choose another name to start from block zero. In a new terminal, select the intended home again before running any wallet commands. Without that setting the launcher uses `~/.silt/localnet`.

```sh
export SILT_LOCALNET_HOME="$HOME/.silt/mining-practice"
export SILT_LOCALNET_PORT=19944
unset SILT_LOCALNET_IMAGE
./siltcli localnet up
./siltcli localnet wallet create
./siltcli localnet status
```

`up` uses the checkout’s default node image or builds it from this checkout if missing. It prints the RPC endpoint and genesis hash, the fingerprint of this chain. New wallets sign with ML-DSA-65. Save a private offline backup of the key file at the path printed by `wallet create`. Choose a wallet password at the hidden prompt and save it separately. Use `wallet show` when returning to an existing wallet.

## Mine eight blocks

```sh
./siltcli localnet mine --until 8
./siltcli localnet status
```

Mining runs in the background. Repeat `status` until **Best block** reaches 8. The target is three seconds per block on average. Each of these blocks pays 0.25 SILT to the miner who finds it. If you mine all eight, you see **1.75 SILT spendable and 0.25 SILT pending**. The most recent reward matures in the next block. During early mining the finalized height can still read zero.

`--until 8` is an absolute height. The node keeps serving reads at height 8. By default mining pays your selected wallet. To mine for a wallet on another device, start with `./siltcli localnet mine --to "$PAYOUT" --until 8`, setting `PAYOUT` to that wallet’s public **Silt receiving address** first. The miner needs only the address. The recipient uses its private key to spend or bond its earnings.

Use the default payout to follow the validator steps with `operator`. If you chose another destination, view its balance with `./siltcli localnet status --address "$PAYOUT"` and fund the intended validator account before bonding.

## Use the mining wallet to become the validator

```sh
./siltcli localnet mine
./siltcli localnet bond 0.15
./siltcli localnet election
```

The first command resumes mining so a block can include the bond. Bonding reserves 0.15 SILT from the default `operator` wallet. Keep another 0.001 SILT spendable for this practice network’s fee. A mined bond is provisional until finalized. If the command times out, check `status` for the bond before submitting it again.

The earliest funded election here is block 20. If `election` says it is waiting, leave mining running and check again. Once it prints the election height and hash, start the signer.

```sh
./siltcli localnet validate
./siltcli localnet status
```

The same node keeps mining while its elected key begins signing checkpoints. With a funded election at 20, the last mining block is **32** and the first staking block is **33**. A later election moves that boundary later. In `status`, look for **PoS**, an advancing **Finalized block**, **Elected** and an observed signature. The operator’s own bond is enough for this seat. A nominator is optional.

The first validator bond from an encrypted account also authorizes a separate ML-DSA-65 signing key. On a fresh personal localnet, the CLI generates `validator-session.key` beside the encrypted `wallet.key`. The validator container mounts only the session key. Keep this online key private and back it up securely. It can sign consensus votes while the spending wallet stays locked. Rewards belong to the staking address. Older saved networks retain their original runtime and existing keys.

## Stake from a second wallet

These commands assume a new `backer` account. On a chain you have used before, check `./siltcli localnet --account backer wallet show` and `./siltcli localnet --account backer stake` if that name already exists. Each successful transfer sends more SILT, and each nomination adds the requested amount to your existing nomination.

```sh
./siltcli localnet --account backer wallet create
./siltcli localnet transfer 0.10 --to-account backer
./siltcli localnet validators
```

Copy the elected validator’s **staking address** into `VALIDATOR`. This is the public address identifying the validator’s stake. A validator can rotate its signing key while keeping that staking address.

```sh
VALIDATOR='paste the elected staking address here'
./siltcli localnet --account backer nominate 0.05 "$VALIDATOR"
./siltcli localnet --account backer stake
./siltcli localnet --account backer rewards
```

`backer` signs the nomination and controls the 0.05 SILT. The operator runs the node. The backer can close its wallet. `stake` shows the nomination immediately after finalization and shows **active backing** after an election assigns it. This practice chain refreshes the elected backing every 16 staking blocks. Once a qualifying signature earns a credit, `rewards` shows the backer’s share. The default report covers the latest 24 finalized blocks. A missed signature can reduce earnings while leaving nominated principal intact.

With one signer, a 0.15 SILT self-bond and 0.05 SILT in active backing from this wallet, the backer supplies one quarter of the stake. Its share of a 0.25 SILT block reward is **0.0625 SILT**. Transaction fees can also contribute to a payout.

The runtime has capacity for 1,024 funded SILT staking positions on the test network. One validator bond uses one position. One nomination uses one position even when it backs several validators. Someone doing both uses two. The chain reserves room for its configured validator seats as nominations arrive. If all positions for your role are occupied, you can try again after someone fully unbonds. Existing participants can add stake, change nomination targets and leave. This limit bounds the work of each chain election and SILT payout. Subnet alpha staking has its own accounting.

### Unstake your nomination

On a fresh personal localnet, one transaction makes the nominated SILT spendable. Leave enough SILT in the wallet for its fee.

```sh
./siltcli localnet --account backer unstake 0.05
./siltcli localnet --account backer stake
```

On an earlier network, use `unbond 0.05`, check `stake`, then run `withdraw` once the principal is eligible. The v20 example below took 32 blocks plus the collection transaction. Keep the one-seat practice validator signing for transactions to finalize. Its own self-bond secures the only seat, so the nominator can take back the full 0.05 SILT while the validator continues to run.

## Stop and resume

```sh
./siltcli localnet stop
./siltcli localnet up
./siltcli localnet status
```

`stop` keeps the node database, wallets, genesis and saved role. `up` resumes that role. Use the same exported settings in a new terminal. To keep the RPC available while turning off mining or signing, use `./siltcli localnet pause`. After a pause, resume an anchored validator with `./siltcli localnet validate`. A previous signature can remain visible while the chain is paused. Look for a fresh, advancing finalized height when it resumes.

### What happened in the recorded run

| Block | What the wallets saw |
| ---: | --- |
| 8 | The operator had 1.75 SILT spendable and 0.25 pending. |
| 10, 20 | Mining included the self-bond at 10. The election selected the operator at 20. |
| 32, 33 | The last mined block was 32. The first staking block directly extended it. |
| 35, 48, 50 | The backer nominated at 35, had active backing at 48 and earned 0.0625 SILT by 50. |
| 51, 83, 84 | The backer unbonded at 51. The stake matured at 83. The withdrawal returned 0.05 SILT at 84, increasing spendable funds by 0.049 SILT after the fee. |
| 85, 86 | Finality advanced after a full restart, then again after pausing and restarting the signer. |

This was a disposable SDK v20 Docker chain. Heights for your own transactions will vary. [Finalized hashes and wallet receipts](../localnet/verified-sdk-v20-mine-and-stake.json) · [Reproduce the rehearsal](../localnet/sdk_mine_and_stake.py)

## When joining a shared testnet

The personal launcher creates its own genesis. For a shared network, get its authenticated release, RPC endpoint and genesis hash from its operators. Running a node also requires the agreed raw chain specification and reachable bootnodes. Verify the specification against the release checksum before starting the node. Its launch parameters determine the bond, seats and handoff. The numbers above belong to the practice chain.

Use standalone `siltcli` inside the matching SDK environment. **From a source checkout**, run `./siltcli` in place of `siltcli` in the examples below. The checkout uses the native executables on your shell's `PATH`, then looks in `.runs/siltcli/bin`. To select a particular native release, point these settings at the verified executables built for your operating system and CPU. Replace the examples with actual paths and published network values. Run `status` to confirm the network before funding a wallet.

```sh
export SILT_WALLET_BIN='/absolute/path/to/release/bin/silt-wallet'
export SILT_NODE_BIN='/absolute/path/to/release/bin/silt-sdk-node'
export SILTCLI_HOME="$HOME/.silt/shared-testnet-wallets"
export SILT_ACCOUNT=operator
export SILT_RPC='HTTP(S) RPC endpoint supplied by the operators'
export SILT_GENESIS='0x-prefixed genesis hash supplied by the operators'
./siltcli status
```

- **Nominating** takes a funded wallet and access to a synchronized Silt RPC. Use `siltcli wallet create`, `siltcli validators`, `siltcli nominate AMOUNT ADDRESS` and `siltcli stake`. Use an account funded on that shared network. The private practice chain has its own balances. An archive RPC can supply the history for long reward reports. Your wallet only needs to be open when you read or sign.
- **Mining** requires running a synchronized node during the PoW window. From the matching SDK environment, `siltcli mine --chain "$RAW_SPEC" --base-path "$NODE_DATA" -- --bootnodes "$BOOTNODE"` starts the node in the foreground. It pays the selected wallet. A separate mining machine can use only its public `accounts/operator/account.json` under `SILTCLI_HOME`. After NPoS begins, new participants can receive or acquire SILT from existing holders.
- **Validating** requires an eligible self-bond, election and a node with the ML-DSA signing key. Run one signing process for each elected key on a machine that stays awake. Preserve its database and voting journal across restarts. For the inaugural handoff, operators compare the first funded election’s genesis, height, block hash and committee. Restart with the agreed `--election-anchor`, the same database and a direct peer path to enough elected signers. The current multi-operator protocol depends on agreement on that anchor. Additional observer nodes can independently check block ancestry and receipts. [Shared node setup and handoff commands](../../packages/silt-testnet/SDK-OPERATORS.md) · [Standalone CLI guide](SILTCLI.md)

Set `RAW_SPEC` to the verified specification file, `NODE_DATA` to this network’s dedicated node directory and `BOOTNODE` to its published peer multiaddress. The node starts the chain specified by `--chain`. The wallet checks the RPC against `SILT_GENESIS`. If another node already owns RPC port 9944 or peer port 30333, pass free ports with `--rpc-port` and `--port` after the standalone command’s `--`. To check the node you started, set `SILT_RPC` to its local HTTP endpoint and run `siltcli status`.

For a founding operator, once the shared spec, peers and election anchor have been agreed, stop the old foreground node and restart it with the same data directory. Supply the actual peer multiaddresses and repeat `--reserved-nodes` as needed to reach the signing quorum.

```sh
siltcli mine --chain "$RAW_SPEC" --base-path "$NODE_DATA" --as-validator \
  --election-anchor "$SILT_ELECTION_ANCHOR" -- --bootnodes "$BOOTNODE" \
  --reserved-nodes "$VALIDATOR_PEER"
```

This process mines while PoW is active and signs when elected. A validator joining after the switch can run `siltcli validate` with the same chain, data, anchor and peer options, omitting `--as-validator`. Run `siltcli status` in another terminal to confirm that finality advances and the elected key appears in a recent certificate.
