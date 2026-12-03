# Authenticate a job on a Silt subnet

A subnet validator can send a signed task to an enrolled miner and check who returned the answer. The worker and validator each sign with their own ML-DSA-65 Silt work key. A task, answer or signature used on a different subnet, chain, or with another counterparty fails verification. Each job gets a fresh 256-bit challenge and an expiry. Each service remembers accepted jobs across restarts.

This optional Python adapter belongs in the worker and grader applications. Silt nodes verify enrollment and the on-chain grade. An operator running a custom worker protocol chooses whether to verify these off-chain proofs. Existing Bittensor applications using classical signatures need a change to both ends to use this protocol.

## Choose the expected identities

Start with a pinned genesis and a trusted, synced node. Choose the miner UID and grading validator UID in the subnet. Read `Neurons` and `SubnetEpoch` at the **same finalized block**. Check that both UIDs are occupied and that the grader has the required permit according to the subnet's rules. Use the **hotkey** account in each roster row. A UID can pass to another miner and a work key can change. Refresh the snapshot for new work and recheck the relevant roles before submitting a score. An address or UID asserted by an HTTP caller is insufficient.

Use dedicated enrolled **work keys** for these unattended requests. Keep operator custody keys, savings and validator finality/session keys outside the worker. A stolen work key can impersonate that role and authorize the on-chain actions available to it.

Use the updated `silt-wallet` native binary and place `substrate/clients` on the Python path. `WorkChannel` takes 32-byte account IDs in lowercase hexadecimal. `chain` in this example is the Silt SDK’s already connected `Chain`. Each process can derive its own expected scope with the same roster lookup.

```python
from silt_work import WorkChannel

height, block = chain.head()
asset = list(b"WORK")
netuid = chain.query({"Netuid": {"asset": asset}}, block)
roster = {n["uid"]: n for n in chain.query({"Neurons": {"asset": asset}}, block)}
epoch = chain.query({"SubnetEpoch": {"asset": asset}}, block)
if not epoch["members"][grader_uid]["permitted"]:
    raise ValueError("grader lacks a permit at the selected block")
scope = dict(genesis=chain.genesis, netuid=netuid, wallet=chain.wallet,
             validator=bytes(roster[grader_uid]["hotkey"]).hex(),
             miner=bytes(roster[miner_uid]["hotkey"]).hex())
```

## Send and answer a job

On the **grader**, persist the request before sending it. Send the returned packet and the exact task bytes through the subnet’s authenticated encrypted connection.

```python
grader = WorkChannel("grader-work.sqlite", **scope)
job = b"add 2 and 3"
packet = grader.issue(grader_work_key_path, job, lifetime=60)
```

On the **miner**, verify and accept the request before doing the work. Check the request body against the subnet’s normal task schema and limits. Return the signed answer packet and the exact result bytes.

```python
worker = WorkChannel("miner-work.sqlite", **scope)
worker.accept_job(packet, job)
result = run_subnet_task(job)
answer = worker.answer(miner_work_key_path, packet, job, result)
```

On the **grader**, check the returned bytes and accept the answer once. Then run the subnet's scorer. A valid proof authenticates its sender. A response still has to earn its grade.

```python
verified_miner = grader.accept_answer(answer, result)
score = grade(job, result)
```

The application decides where to send packets, how to handle lost work, and when to publish the score. The miner can re-sign the identical result for an accepted request while its deadline is open. If a task fails after acceptance or its deadline passes, the grader can issue a fresh challenge. A duplicate answer cannot claim a second acceptance. Applications that require a score or external payment to survive a crash must persist their grading workflow as well as the replay database.

All replicas serving one role and hotkey must share a durable replay journal or route each challenge to one authoritative service. SQLite supports concurrent processes on the same local disk. A restored or independently replicated old journal can forget a previous acceptance. Keep the journal in a private service directory and synchronize each machine's clock. Retain pending work across normal restarts. After journal loss, wait out the maximum accepted challenge lifetime (15 minutes, allowing for clock error) before accepting old traffic. Expired records are pruned as new work is accepted.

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
