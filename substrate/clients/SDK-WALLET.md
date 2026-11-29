# Use a Silt SDK wallet

Build the offline executable with `cargo build --locked --release --manifest-path substrate/clients/wallet/Cargo.toml --bin silt-wallet`. The candidate image includes it on PATH. Python 3.9 or later runs the network client. The node needs its runtime and a private wallet needs only its own seed. Check the expected genesis hash with another operator before signing.

```sh
silt-wallet keygen holder.key
silt-wallet address holder.key
python3 substrate/clients/sdk_wallet.py --rpc http://127.0.0.1:9944 --genesis "$GENESIS" query supply.json
python3 substrate/clients/sdk_wallet.py --rpc http://127.0.0.1:9944 --genesis "$GENESIS" preview holder.key action.json
python3 substrate/clients/sdk_wallet.py --rpc http://127.0.0.1:9944 --genesis "$GENESIS" send holder.key action.json
```

For the supply query, put the JSON string `"Supply"` in `supply.json`. All values in actions and receipts are integer grains; 1 SILT is 1,000,000,000 SILT grains. To bond 0.15 mined SILT, put `{"Bond":{"amount":150000000}}` in `action.json` and use `send holder.key action.json --mined` while mining finality is provisional. The wallet checks the account, nonce and execution result at the block that included its exact signed extrinsic. For normal spending, the default waits for finality. A failed included business action can spend its fee. A bid quote includes token grains sold, the native fee, the fills, and change; later orders can change the quote, and the submitted limits remain binding.

The offline signer also accepts JSON on stdin via `silt-wallet sign holder.key` with fields `genesis`, `nonce` and `action`. Its output contains an SDK extrinsic for `author_submitExtrinsic`, a native transaction ID for economic receipts, and the hash of the whole extrinsic. Standard RPC can read the metadata and archived block state. Signed transactions use ML-DSA-65 and prefix-42 Silt account IDs. The online client reads wallet views using `state_call("SiltApi_holder_query", query_scale, block_hash)`. For external clients, the runtime's query and answer enums are the authoritative SCALE schema. Use `silt-wallet query-encode` and `query-decode` to cross-check an implementation.

An inclusion timeout prints the extrinsic hash. Before sending a service action again, check finalized blocks since the preview for an extrinsic whose encoded bytes have that Blake2b-256 hash. If you saved the offline signing output or the finalized receipt, its `tx_id` identifies the runtime receipt. At the inclusion block, run `query receipt.json --at BLOCK_HASH` with `{"Receipt":{"tx":[...]}}` in the file, supplying the 32 bytes of that ID as integers. Check the signer, nonce and error field. Both delivery and refund remove the purchase, so a closed order alone cannot tell you who received the invoice.

## Parallel work

The owner opens an `OpenRound` with a version, a deadline, and up to 32 worker/assignment pairs sorted by account bytes. Every entry has its own worker address and assignment. Workers may submit independently through the inclusive submission deadline. A fixed or owner-editable policy is visible on chain. Edits, freezing, and leaving an assigned worker's slot wait for the active round to finish. The round and each later action identify the exact immutable rules, roster and assignments by a SHA-384 terms hash.

For an objective subnet, the review deadline equals the submission deadline. Correct results share one height's miner allowance equally. Anyone may close after all submissions, or after the deadline with the correct results available. Each worker can submit once; incorrect results can be corrected before expiry.

For a reviewed subnet, use a later review deadline. Each authorized reviewer reads the frozen outputs and submits their own signed score row with `VoteRound`. Use the same roster order as the jobs, include each worker's exact SHA-384 artifact commitment, and use a null commitment and zero score for a missing result. Voting starts when all jobs have a result or the submission deadline passes. Each positive row normalizes to 2³² units, giving each reviewer equal influence regardless of their score scale. All-zero rows are dissent. A published threshold of positive rows is required for issuance. The last vote settles immediately; anyone can close after the review deadline with the votes available. If dissent makes the threshold impossible the outcome is rejected; otherwise missing quorum expires. The published miner/owner/reviewer split applies to the whole subsidy. Miner shares follow the combined weights and the reviewer share is paid equally to timely voters, including dissenters. Whole-grain ties rotate with prior role issuance. For external work the subnet participants assess the work's quality.

Wallet action fields are shown below. Replace capitalized placeholders with JSON values. The jobs use 32-byte account arrays; `silt-wallet decode-address ADDRESS` prints their hex representation. Call and field names match the SCALE schema.

```text
OpenRound   {id,version,submit_until,review_until,jobs:[[worker,assignment],...]}
SubmitRound {id,version,round,terms,output}
VoteRound   {id,version,round,terms,scores:[[digest_or_null,unsigned_16_bit_score],...]}
CloseRound  {id,version,round,terms}
```

Put a subnet call inside `{"Paid":{"fee":"Native","call":{"Subnet":{...}}}}`. A finalized `{"Subnet":{"asset":[83,67,73]}}` query reads SCI's active round and the latest settlement. Confirm the local rules, brief and artifact bytes before signing. An owner can fund the exact signed call of a worker holding zero SILT using a nonce-bound fee grant. Once paid, holders can sell part of their subnet tokens into funded bids to cover another call. Runnable signed examples of both subnets, fee grants, path payments and service purchases are in [the SDK workload](../localnet/sdk_subnet_workload.py).

`sdk_round.py` prepares a participant's public call and nonce-bound sponsorship request from finalized jobs. A research worker supplies `--rules rules.txt submit --brief brief.txt --artifact result.bin`. A reviewer uses `--rules rules.txt vote --scores scores.json`. Both commands take `--genesis`, `--key`, `--ticker`, and the same RPC and wallet options as the client. For a built-in dot-product job, `submit` computes the checked integer directly. For a general bounded checker, use `submit --integer RESULT`.

Each entry in the reviewer’s JSON array specifies `worker` (prefix-42 address or account hex), `brief` (local file path), `artifact` (file path, or null for an absent output), and `score` (0–65,535). Relative paths are resolved next to the score file. The helper orders the resulting ballot by on-chain accounts and verifies every brief and artifact digest plus the published rule text. Participants select their own scores. Inspect the printed call before signing or funding it. A fee grant names the printed account, nonce, call hash and expiry.

The rehearsal starts two copies of `sdk_arithmetic_worker.py`, each with a different key. Each worker reads its own finalized assignment, computes its result and emits a proposed fee grant. After the sponsor funds the exact call, a local `submit` command on stdin releases the worker to sign it. The rehearsal records the two process intervals and both finalized signer receipts. For the one-grain service purchase, the buyer retrieves the result over local HTTP, checks its bytes against the published offer and signs their commitment.
