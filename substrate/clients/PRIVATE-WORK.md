# Authenticate a job on a Silt subnet

A subnet validator can send a signed task to an enrolled miner and check who returned the answer. The worker and validator each sign with their own ML-DSA-65 Silt work key. A task, answer or signature used on a different subnet, chain, or with another counterparty fails verification. Each job gets a fresh 256-bit challenge and an expiry. Each service remembers accepted jobs across restarts.

The current Silt SDK and Stocktensor worker use enrolled work signatures. Silt nodes verify enrollment and the on-chain grade. An independently written HTTP service controls the authentication it applies to its own requests.

## Choose the expected identities

Start with a pinned genesis and a trusted, synced node. Choose the miner UID and grading validator UID in the subnet. Read `Neurons` and `SubnetEpoch` at the **same finalized block**. Check that both UIDs are occupied and that the grader has the required permit according to the subnet's rules. Use the **hotkey** account in each roster row. A UID can pass to another miner and a work key can change. Refresh the snapshot for new work and recheck the relevant roles before submitting a score. An address or UID asserted by an HTTP caller is insufficient.

Use dedicated enrolled **work keys** for these unattended requests. Keep operator custody keys, savings and validator finality/session keys outside the worker. A stolen work key can impersonate that role and authorize the on-chain actions available to it.

Use the current `silt-wallet` native binary and place `substrate/clients` on the Python path. In the examples below, `sdk` is a `SiltSubtensor` connected through a pinned RPC endpoint. On v36 and v37, each process creates its channel using the subnet number and UIDs. The SDK rechecks the finalized account assignments and validator permit when it signs or accepts a request or answer.

```python
scope = dict(netuid=netuid, validator_uid=grader_uid, miner_uid=miner_uid)
```

## Send and answer a job

On the **grader**, persist the request before sending it. Send the returned packet and the exact task bytes through the subnet’s authenticated encrypted connection.

```python
grader = sdk.work_channel(journal="grader-work.sqlite", **scope)
job = b"add 2 and 3"
packet = grader.issue(grader_work_key_path, job, lifetime=60)
```

On the **miner**, verify and accept the request before doing the work. Check the request body against the subnet’s normal task schema and limits. Return the signed answer packet and the exact result bytes.

```python
worker = sdk.work_channel(journal="miner-work.sqlite", **scope)
answer, result = worker.run_job(miner_work_key_path, packet, job, run_subnet_task)
```

On the **grader**, check the returned bytes and accept the answer once. Then run the subnet's scorer. A valid proof authenticates its sender. A response still has to earn its grade.

```python
verified_miner = grader.accept_answer(answer, result)
score = grade(job, result)
```

The application decides where to send packets, how to handle lost work, and when to publish the score. The miner can re-sign the identical result for an accepted request while its deadline is open. If a task fails after acceptance or its deadline passes, the grader can issue a fresh challenge. A duplicate answer cannot claim a second acceptance. Applications that require a score or external payment to survive a crash must persist their grading workflow as well as the replay database.

The Stocktensor grader validates the forecast and then calls `grader.accept_answer(answer, result, record=save_receipt)`. The callback receives the open SQLite connection. It inserts the authenticated input, response and exact oracle reference under a unique forecast slot in the same transaction that consumes the answer. If either write fails, both roll back. On restart, the grader can replay the saved forecast into Stocktensor's task store using its original task ID and signatures. A fresh transport challenge or a replacement key for that slot cannot create a second score. Keep both the grader's `jobs.sqlite` and `forecast.sqlite` when restoring its key. The grader checks the last completed score checkpoint before it imports work. [Stocktensor grader](../localnet/stocktensor_pq_worker.py) · [Concurrent receipt test](../localnet/worker_recovery/receipt_test.py)

All replicas serving one role and hotkey must share a durable replay journal or route each challenge to one authoritative service. SQLite supports concurrent processes on the same local disk. A restored or independently replicated old journal can forget a previous acceptance. Keep the journal in a private service directory and synchronize each machine's clock. Retain pending work across normal restarts. After journal loss, wait out the maximum accepted challenge lifetime (15 minutes, allowing for clock error) before accepting old traffic. Expired records are pruned as new work is accepted.

A waiting period expires old network packets. Recovering the historical scoring ledger still requires an authoritative copy. A signing key alone cannot tell the grader which forecasts it already credited.

## Protect the job contents

Signatures authenticate the task and result hashes. Hashes of short, predictable inputs can reveal their contents through guessing. Keep the packets, bodies and journal off the public ledger and use a confidential transport. For work that must remain secret against later quantum decryption, use a channel whose key exchange supports post-quantum protection and verify the identity of the endpoint. Enrolled worker signatures continue to protect the application when the endpoint is reached through a relay. Authorize the endpoints of the worker service itself. To use the enrolled miner–grader gateway, follow the [private worker transport guide](../../packages/silt-testnet/PRIVATE-WORK-TRANSPORT.md).

Graders can keep the resulting scores private until their reveal window using `siltcli subnet prepare-reveal` and manual commit/reveal. [Private grade procedure](TIMED-GRADES.md) · [Worker and grader compatibility](SUBTENSOR-COMPAT.md)

## Run the disposable example

Build the operator tools into a **separate local Docker tag**. An existing operator image can have the same v32 runtime and still contain an older wallet binary. Run these commands from the chain source checkout.

```sh
docker build --target default-operator -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:quantum-tools-v32 .
docker run --rm --network none --entrypoint siltcli silt-sdk:quantum-tools-v32 subnet prepare-reveal --help
cargo build --locked --release --bin silt-wallet --manifest-path substrate/clients/wallet/Cargo.toml --target-dir substrate/clients/wallet/target
python3 substrate/localnet/sdk_private_subnet_work.py --image silt-sdk:quantum-tools-v32 --wallet substrate/clients/wallet/target/release/silt-wallet --output /tmp/silt-private-work.json
```

The example creates a disposable localnet, reads the enrolled work keys and validator permit at the same finalized block, authenticates a small arithmetic job and rejects a replay after the grader reopens its journal. It publishes only a commitment during the first epoch, then reveals the score on-chain in the next epoch. Its ordinary run passes packets inside one local process. The miner and validator use separate keys and journals. The worker tools do not change the v32 runtime Wasm or the genesis of an existing network.

In the recorded v32 run, roster block 45 contained miner UID 1 and a permitted grader at UID 0. Both work signatures verified and the persistent validator journal rejected a repeated answer. At block 46 the public commitment contained the hash, epoch and height. At block 54 the validator revealed its full score for UID 1 and the queue emptied. [Signed-work and grade results](../localnet/verified-v32-private-subnet-work.json)

## Discover a v36 worker from its finalized axon

The v36 runtime stores an opaque neuron certificate alongside the IP and port. The Silt worker client defines a compact identifier for a dedicated ML-DSA TLS certification authority in that field. The encoding is a private algorithm byte (0xf0), the three ASCII bytes SW1, then a 48-byte SHA-384 digest. The digest covers the genesis, subnet, enrolled miner account and UID, service IP and port, certificate DNS name, TLS suite and SHA-384 fingerprint of the authority's DER certificate. The compact field holds a commitment. The ML-DSA keys and the TLS handshake keep their full sizes.

The miner publishes with its enrolled work key. Supply a PEM file containing the miner's dedicated ML-DSA-65 CA and the DNS name on its service certificate. The SDK and CLI check the CA using a local OpenSSL build with ML-DSA support. For example, an operator on a private network can run the following command with the appropriate wallet and RPC configuration.

```sh
siltcli axon set --netuid 1 --ip 192.0.2.10 --port 8443 \
  --ca-file miner-ca.pem --tls-name miner.example -w miner
```

The grader calls `sdk.axon_client_config(netuid, miner_uid, tls_name=name, ca_der=miner_ca_der(path))` and mounts that same CA at `/link/peer-ca.pem` on its gateway. This reads the enrolled hotkey and serving record at the same finalized block. Moving the endpoint or rotating its trust anchor requires a new matching commitment. Refresh the client route when those credentials change. The v37 runtime retains Bittensor-compatible raw serving calls, so a raw registry entry alone is insufficient to identify a peer.

The private worker rehearsal uses mutually authenticated TLS 1.3, X25519MLKEM768 and ML-DSA-65. The grader and miner also sign the job and its result with their separate enrolled work keys. The client needs a trusted finalized chain view to resolve the roster. A public RPC pin can authenticate the server delivering that view. [Client verifier](silt_work.py) · [Lifecycle worker](../localnet/lifecycle_worker.py)

## Authorize a delegated grader on v37

Give the miner and grader a trusted finalized RPC connection, the expected grantor UID, mechanism, miner UID and delegated work account. The registered validator is the grantor. Pass the delegate’s lowercase 32-byte work account hex to each process.

```python
channel = sdk.work_channel(netuid, validator_uid=grantor_uid, miner_uid=miner_uid,
                           mechid=mechanism, delegate=delegate_hex, journal=journal)
```

Both processes check the current grant, UID bindings and permit when they handle a job or answer. The signed job digest binds the grantor and mechanism. Changing the grant invalidates outstanding work from the old delegate, including work signed before the change. A subnet that implements its own worker protocol must enforce its own job authentication. [Verifier](silt_work.py) · [CLI grant and reveal procedure](SILTCLI.md#delegate-grading-on-v37)

## Publish a Stocktensor grade after a restart

The packaged grader stores the verified epoch bundle and its original signed jobs before the scoring engine publishes its files. It can recover after a partially written epoch or lost process output. Preserve the grader's state directory, its journal and the host publisher's private directory across restarts. The host uses one publisher journal for every attempt to deliver a given validator epoch. Multiple local processes using that same directory serialize through a file lock. [Worker outbox](../localnet/stocktensor_grade_outbox.py) · [Normal private entry point](../localnet/private_worker_payout.py)

Before submitting, the host checks the bundle using its pinned worker image and verifies the original enrollment against finalized chain history. It records the private salt and the signed transaction bytes before dispatching either the commit or the reveal. After an uncertain acknowledgment it reads finalized block bodies, the signer's nonce and the runtime receipt. On success it returns the same two finalized transaction references to subsequent callers. If an unused commit window expired, the publisher checks finalized history before it can authorize a new commitment. A previously finalized reveal ends delivery even if the recovery happens after its reveal window. [Publisher](../localnet/stocktensor_grade_delivery.py) · [Expired-window regression](../../test/test_stocktensor_grade_delivery.py)

New commitments carry the verified Stocktensor bundle’s integer `scoring_version`. The publisher checks the finalized subnet minimum before committing. If the signed score is too old, publication stops before spending a commitment fee. An existing version-zero journal entry can complete while its version is still allowed. If the minimum rises, the publisher first looks for a finalized reveal. When the old window expires, it can recommit at the original bundle’s scoring version if that version is eligible.

After a lost RPC response or inclusion timeout, the publisher reconciles the journal against finalized history before resending. It makes up to four attempts per invocation and reuses the recorded signed bytes for an eligible, outstanding transaction. If connectivity remains unavailable, resuming from the same directory retains the original transaction and nonce. [Publication recovery tests](../../test/test_stocktensor_grade_delivery.py)

This procedure requires access to the original durable journals and a node retaining the relevant finalized blocks and state. A new machine restored from an older copy, an independent publisher with the same work key, or a direct manual call can have a different view of what has already been published. The Silt runtime stores validator weights, so normal payments can recur each epoch while a grade remains active.
