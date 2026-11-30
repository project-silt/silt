# Run a Silt miner and validator with siltcli

`siltcli` runs the native Silt wallet and node. Each wallet has a name and one public address. Wallets created by this version use quantum-resistant ML-DSA-65 signing and generic Substrate prefix 42.

In the SDK image, use `siltcli` from any directory. In a source checkout, run `./siltcli` from the project root with Python 3.9 or later and the SDK’s `silt-wallet` and `silt-sdk-node` on your path. The checkout launcher also finds locally installed binaries in `.runs/siltcli/bin/`. To build the binaries yourself, use the locked manifests in `substrate/clients/wallet` and `substrate/sdk-node`. [SDK build instructions](../../packages/silt-testnet/SDK-OPERATORS.md)

## Rehearse without creating a personal wallet

With Docker running, the following commands build an image and start a fresh five-node localnet. Run them from the project root. Choose a fresh output filename for each run.

```sh
docker build -t silt-sdk:operator-cli -f packages/silt-testnet/docker/SDK.Dockerfile .
python3 substrate/localnet/sdk_cli_rehearsal.py --image silt-sdk:operator-cli \
  --verify-retention --output /tmp/siltcli-rehearsal.json
```

The rehearsal creates disposable wallets, mines to them, bonds with all four operators, and prints real status before and after the switch. A fifth node checks the fees, election and first staking reward. The longer run also measures how much journal data the validator removes, restarts the signer and checks for a new finalized signature. The harness removes its test containers and volumes when it finishes. To run the handoff only, replace `--verify-retention` with `--packaged`.

The same account went through three observable states in a packaged test.

| Block | Phase | CLI observation |
| ---: | --- | --- |
| 3 | Mining | 0.5 SILT spendable, 0.25 SILT maturing at block 4, no bond or seat |
| 20 | Mining | 0.15 SILT bonded, elected to one of four seats, first certificate pending |
| 34 | Staking | Elected, with prepare and commit signatures in finalized block 34 |

All five nodes agreed on the last mining block at 32. Block 33 added the first 0.25 SILT staking subsidy once. [Full terminal output and receipts](../localnet/verified-siltcli-handoff.json)

## Set up your own account

These commands run inside the SDK image or in a shell with the native binaries. On a source checkout, substitute `./siltcli` for `siltcli`.

```sh
siltcli wallet create
siltcli wallet show
siltcli status
```

The default account is named `operator`. For a second wallet, use `siltcli --account second wallet create`. Set `SILT_ACCOUNT` to select a named account across commands. Set `SILTCLI_HOME` to a persistent directory if the default `~/.siltcli` is unsuitable. The private backup is `accounts/operator/wallet.key` under that directory. It is an unencrypted, owner-only 32-byte key file. Back it up before using its public address. Creating an existing name fails without replacing either file.

`status` connects to the SDK RPC at `http://127.0.0.1:9944` by default. Set `SILT_RPC` to use another endpoint. You can check a public account with `siltcli status --address ADDRESS` or inspect the network before creating a wallet. Printed balances on the provisional mining tip may change if a different branch wins. After the switch the CLI reads the account at a finalized block. Use `--json` for exact integer grain amounts, heights, hashes and the sampled signing evidence.

## Mine, bond and sign

1. **Start mining.** Obtain the testnet’s shared raw chain specification and a reachable bootnode from its operators. Set `SILT_GENESIS` to their independently agreed genesis hash. Use a persistent node data directory. This example also enables validator signing when the account becomes elected.

   ```sh
   siltcli mine --chain ./silt-raw.json --base-path ./private-node --as-validator \
     -- --bootnodes "$BOOTNODE"
   ```

   Leave the process running. For mining alone, omit `--as-validator`. A mining-only machine can use just the public `accounts/operator/account.json` copied into the same relative location under its own CLI home. The miner constructs its blocks with that payout address and never needs the spending key. A validator needs its signing key. Use a separate terminal for status and transactions.

2. **Bond from your wallet.** The short rehearsal requires 0.15 SILT of self-bond. Its first 0.25 SILT subsidy matures one block later and covers the 0.001 SILT fee. The CLI checks the actual network minimum and your spendable balance before submitting.

   ```sh
   siltcli bond 0.15
   siltcli status
   ```

   `bond` adds the specified amount to your existing bond. By default it waits for provisional mined inclusion during bootstrap and finalized inclusion after staking begins. The receipt identifies the transaction and block. If the wallet times out after submission, check the receipt or the bond in `status` before submitting a second transaction.

3. **Agree on the first election.** Once enough candidates have bonded, run `siltcli election --json`. Compare its genesis, height, full hash and committee backing with the other operators. Save the agreed manifest so new participants can check it even after a storage-limited peer has pruned its election state. Restart the same node with the same data directory and add the authenticated anchor. The four-validator rehearsal uses directly connected voting peers. Supply the operator guide’s repeated `--reserved-nodes` arguments as needed.

   ```sh
   siltcli mine --chain ./silt-raw.json --base-path ./private-node \
     --as-validator --election-anchor "$SILT_ELECTION_ANCHOR" -- --bootnodes "$BOOTNODE"
   ```

   Mining stops producing blocks once staking takes over. A funded, elected account can also start with `siltcli validate` using the same chain, base path, anchor and peer options to run just the validator. For a rotated key, select the named wallet that holds the elected signing key.

4. **Check your votes.** Run `siltcli status`. “Elected” means the account holds a seat in the committee shown for that block. “Signing observed” means the public key appeared in a prepare or commit vote in one of the last four finalized blocks on the connected node. A quorum certificate may omit an online validator; the CLI reports what it observed. Read-only status cannot tell which physical machine used the key.

The bootstrap checkpoint must be authenticated once. A normal restart or move after that uses the same chain, anchor, latest node database and signing journal. Stop the old signer before starting another instance. [Quorum, key rotation and recovery](../../packages/silt-testnet/SDK-OPERATORS.md)

## Disk use

The updated node periodically removes old *local signing records* after recording a finalized checkpoint in both the validator directory and the node database. It keeps the recent vote records it needs to restart safely. Public chain data, account state and the signatures required to verify finality remain separate storage costs. Keep the signing journal and database together when moving or backing up a validator. [Retention implementation](../sdk-node/src/journal_retention.rs) · [Operational audit](../../AUDIT.md)

A five-node run reclaimed 499,193 bytes across 31 previously observed checkpoint files. After restart, the same validator signed both voting phases at finalized block 101. Its archive database occupied 14,584 KiB at that point. The public finality proof for that block contained 31,704 bytes. [Measured journal cleanup and restart](../localnet/verified-siltcli-retention.json)

A second storage option is to start a validator with a finite local history. Run the same rehearsal with `--bounded-history` in place of `--verify-retention` to try it. One validator used the SDK options `--blocks-pruning 32 --state-pruning 32` from a fresh database. At finalized block 71 it could still serve and sign the recent block. It kept the header of block 33 while the archive peer supplied the old block body, finality proof and historical state. Transmit node options after `--` in `siltcli mine` or `siltcli validate`. Keep archival peers for old proofs and cold synchronization. The 32-block window was tested with the short local handoff. A longer mining overlap or longer expected outage requires its own retention choice and test. [Bounded validator and archive comparison](../localnet/verified-siltcli-bounded.json)
