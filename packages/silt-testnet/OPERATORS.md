# Run a SILT testnet node

This package launches a short, empty v8 chain. Mine SILT, bond matured rewards and compare the first funded election with the other operators. Every node verifies the agreed mining history and elects validators from the on-chain bonds. The package contains no launch manifest, validator roster, signing seeds or shared operator password.

## Prepare a node

Compare the archive SHA-256 with the checksum supplied by your release contact. On macOS use `shasum -a 256 ARCHIVE.tar.gz`. On Linux use `sha256sum ARCHIVE.tar.gz`. After unpacking, verify the included file inventory from the archive root with `shasum -a 256 -c FILES.sha256` or `sha256sum -c FILES.sha256`. Check the source or use a verified binary built for your platform. From an unpacked source release you can build with `cargo build --release --locked --manifest-path substrate/node/Cargo.toml`. The helper requires Python 3.9 or later and the node uses a Unix-like host. Run the examples from the directory containing `silt_operator.py` and `testnet-spec.json`. Replace the binary path and peer addresses with your own.

```sh
node_home="$PWD/private-node"
python3 silt_operator.py --home "$node_home" init \
  --node ./substrate/node/target/release/silt-node \
  --peer-listen 0.0.0.0:30333 \
  --peer peer-b.example:30333 --peer peer-c.example:30333 --peer peer-d.example:30333
python3 silt_operator.py --home "$node_home" run --mine
```

The first command creates a new private directory and prints the public prefix-42 address, consensus account, binary SHA-256 and genesis hash. Each operator initializes their own directory on their own machine. Exchange only public addresses, hashes and reachable peer endpoints. Allow inbound TCP on your chosen peer port. The operator port defaults to 9944 on loopback and has a separate control token. The examples use a foreground node. Use a second terminal with the same `node_home` to issue commands. To change peers at restart, pass repeated `--peer ADDRESS:PORT` arguments to `run`.

TCP peer traffic uses plain HTTP and the protocol verifies consensus certificates and signed transactions independently of network addresses. Operators can connect peers over an authenticated private network. A remote connection receives only the peer protocol allowlist. A DNS peer name is resolved on startup. For IPv6 use `--peer-listen '[::]:30333'` and peers such as `--peer '[2001:db8::42]:30333'`. Port-only peer arguments address local loopback peers. An observing operator may add `--observer` during initialization and run without `--mine`.

## Mine and bond

Launch the miners on the same genesis while their links are connected. Each miner uses its own generated account. A given block pays the miner that found the accepted PoW, so operators may earn at different times. At the beginning each canonical block issues 0.25 SILT. In this profile a mining reward matures in the next block. Three seconds is a local proposal interval. The supplied testnet uses fixed SHA-384 difficulty 256 and a short handoff rehearsal.

```sh
python3 silt_operator.py --home "$node_home" status
python3 silt_operator.py --home "$node_home" bond --grains 150000000
python3 silt_operator.py --home "$node_home" status
```

One SILT equals 1,000,000,000 grains. The minimum self-bond is 0.15 SILT and a signed call costs 0.001 SILT. Wait for at least 151,000,000 mature free grains. A node with insufficient funds can keep mining or receive an ordinary signed transfer from a funded participant. A submitted bond becomes effective when included in a canonical block. Confirm `self_bond` in a later status. Bonding locks funds while mining continues. Up to four seats are elected. The chain waits for a funded election meeting the three-signer and 450,000,000-grain minimum. Certificates also require strictly more than two thirds of elected backing. Keep enough elected stake online.

## Agree on the launch election

The minimum first election height is 20. If funding arrives late, the subsequent checkpoints and handoff move by the same number of blocks. Finality waits for the common launch manifest. Operators can leave mining on while comparing the provisional histories.

```sh
python3 silt_operator.py --home "$node_home" election --out candidate.json
```

Each operator compares the candidate's genesis, height, full election hash and elected account/weight list over an independently authenticated channel. The saved candidate file contains the three public manifest fields the node understands. Participants choose one common mined election. An operator who sees a different history can inspect peer connectivity and wait for the histories to reconcile. Different trusted election hashes can create permanently different networks.

```sh
python3 silt_operator.py --home "$node_home" install --manifest candidate.json
python3 silt_operator.py --home "$node_home" status
```

Install the agreed file after the comparison. This command checks the local candidate and commits the choice to the data directory. The node rejects attempts to replace that anchor. A new observer, or an operator that deliberately follows the agreed history after a pre-election split, can instead start with `run --manifest agreed-launch.json`. The node authenticates the genesis and replays the selected election. A node with a conflicting committed anchor needs a separate clean observer directory to investigate.

With the first funded election at 20, the voters certify mining checkpoints 22, 24 and 32. The first PoS block is 33, paying 0.25 SILT to elected backing. Mining stops on the certified chain. The first 16 staking blocks are 33–48. The outgoing validators certify the election at 48 and the next committee signs block 49. Signing requires the current committee’s keys and sufficient backing. Subnet tokens and work orders can now be used on the chain.

## Restart and recover

For a routine restart, stop the foreground process cleanly, wait for it to exit and rerun `python3 silt_operator.py --home "$node_home" run`. The node reopens its database, retained votes and installed manifest. Stop mining only with `mine-off` if you want the node to remain online. `pause` suspends local proposal production. To simulate taking a particular signing key offline, stop the node process or restart it with `run --observe`.

The default node keeps an archive. For a bounded history window, use the native command and recovery procedure in the [retention guide](../../substrate/localnet/RETENTION.md). Record whether a recovering observer verified from genesis or started from a separately reviewed finalized checkpoint.

For a planned move, stop the old process, disable its service auto-restart and move the complete up-to-date private home through a secure channel. Keep its key, control token, canonical database, launch pin and **entire data/votes directory** together. Preserve owner-only permissions. Keep exactly one active signer for a key. Keep the verified node executable accessible at the path recorded in `operator.json`, or install the same verified bytes at the new path and update the local `binary` entry. Compare binary SHA-256 before starting.

An old database backup can coexist with votes the validator signed later. If the latest signing history is missing or uncertain, start in observer mode without that key and sync the finalized chain. Recover the current signing records or use the staking key-rotation process before signing again. A public evidence file can verify chain agreement. It cannot restore a signing journal.

## Rotate a validator signing key

Run `status` on the original operator home to get the stake account, current `account_nonce` and committee. Set `stash` to its public prefix-42 address or account hex and `nonce` to that nonce. On the machine that will sign future blocks, generate a fresh private key and produce its public authorization.

```sh
./substrate/node/target/release/silt-node keygen next-signing.key
./substrate/node/target/release/silt-node wallet rotation-proof --genesis testnet-spec.json --key next-signing.key --stash "$stash" --nonce "$nonce" > rotation-public.json
```

Transfer the public proof and separately compare the expected new public account. From the original funded stake account, submit the request. The nonce remains valid until another transaction from that account is included.

```sh
python3 silt_operator.py --home "$node_home" rotate --new-account "$new_public_account" --proof rotation-public.json
```

Check the reported transaction ID and wait for the new account to appear in the elected committee. A viable session election activates the pending key. The original account owns the bond and receives its backed rewards. Start the new signer on a synced observer home with its own control token and the agreed launch manifest, or restart the original home with the replacement key.

```sh
python3 silt_operator.py --home "$signer_home" run --signer-key /private/path/next-signing.key
```

For a genuinely fresh key its local signing journal starts empty. Preserve that journal from the first vote onward. Never start a second signer using the same key and an older voting history.

## Export and compare public evidence

```sh
python3 silt_operator.py --home "$node_home" evidence --out operator-a-evidence.json
python3 silt_operator.py compare operator-a-evidence.json operator-b-evidence.json
```

Export after the handoff and again after the first session election. Add `--height H` for a finalized subnet registration, payout, trade, refund or fee event you want the reviewer to check. The report includes public identity, build and spec hashes, selected canonical headers, elected committees, actual certificate signers and issuance. Two valid signature bundles may differ for the same finalized header. The comparison checks the shared height hashes, state roots and first payout. Keep each operator’s original file and checksum and identify who produced it separately.

Each newly initialized home has a random public evidence-source ID. Obtain one report per node. The comparator checks every height seen by two or more reports, including optional heights that a third node omitted. It rejects duplicate reports, repeated source IDs or signing accounts, duplicate heights and blocks above a report's stated finalized tip. For older homes, identical observer exports can be indistinguishable. Include different additional finalized heights in independently collected reports if needed. File comparison alone cannot establish who controlled the machines.

Share the public evidence, candidate manifests, workload transaction IDs and observations requested in [the review record](REVIEW.md). Keep `operator.key`, `control.token`, the node database and the voting journal in your private home. The independent-operator test requires actual separate operators to run this procedure.

## Run a subnet or offer a service

Fund the subnet owner with a signed transfer from an existing testnet balance. The owner, worker and reviewers follow the shared-chain walkthrough against their local synced nodes using this package’s `testnet-spec.json`. They register a reviewed subnet, authorize exact calls from zero-SILT wallets, inspect payouts and spend a subnet grain against a funded bid. The holder programs use public RPC and each participant’s own ML-DSA key. [Shared-chain research commands](../../substrate/clients/README.md#run-a-reviewed-subnet-on-the-shared-chain)

A service provider and buyer can use separate machines and their own reachable endpoints. Use the provider's published terms, retain the buyer's signed receipt, and collect finalized transaction evidence for both delivery and expiry. [Service client instructions](../../substrate/clients/README.md)
