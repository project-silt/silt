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

On historical `silt-sdk` networks v16–v31 only, use a matching historical codec to work with sr25519 spending signatures. The fresh `silt-pq` runtime and signing tools require ML-DSA-65. `silt-wallet import-sr25519 FILE` reads a JSON object with `uri` and `password` on stdin. Its identity contains a funding-safe Silt `address` and `account`, the original `bittensor_address`, the raw `public_key` and the `sr25519` scheme. `decode-address bittensor:ADDRESS` resolves the same account. `address FILE` reads only public identity information. To sign locally with the encrypted file, supply `wallet_password` in the ordinary signing request. To keep a key in its existing signer, send `genesis`, `nonce` and `action` to `sr-signing-payload`. Decode its hexadecimal `payload` to bytes and sign with a standard Substrate sr25519 key. Pass the same transaction fields plus hex `public_key` and `signature` to `assemble-sr25519`. It verifies the signature and emits the same extrinsic JSON as `sign`. [Named wallet import and receiving addresses](SILTCLI.md#use-an-existing-bittensor-key)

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

Put a subnet call inside `{"Paid":{"fee":"Native","call":{"Subnet":{...}}}}`. A finalized `{"Subnet":{"asset":[83,67,73]}}` query reads SCI's active round and the latest settlement. Confirm the local rules, brief and artifact bytes before signing. An owner can fund the exact signed call of a worker holding zero SILT using a nonce-bound fee grant. Once paid, holders can sell some of the subnet’s alpha into funded bids to cover another call. Runnable signed examples of both subnets, fee grants, path payments and service purchases are in [the SDK workload](../localnet/sdk_subnet_workload.py).

`sdk_round.py` prepares a participant's public call and nonce-bound sponsorship request from finalized jobs. A research worker supplies `--rules rules.txt submit --brief brief.txt --artifact result.bin`. A reviewer uses `--rules rules.txt vote --scores scores.json`. Both commands take `--genesis`, `--key`, `--ticker`, and the same RPC and wallet options as the client. For a built-in dot-product job, `submit` computes the checked integer directly. For a general bounded checker, use `submit --integer RESULT`.

Each entry in the reviewer’s JSON array specifies `worker` (prefix-42 address or account hex), `brief` (local file path), `artifact` (file path, or null for an absent output), and `score` (0–65,535). Relative paths are resolved next to the score file. The helper orders the resulting ballot by on-chain accounts and verifies every brief and artifact digest plus the published rule text. Participants select their own scores. Inspect the printed call before signing or funding it. A fee grant names the printed account, nonce, call hash and expiry.

The rehearsal starts two copies of `sdk_arithmetic_worker.py`, each with a different key. Each worker reads its own finalized assignment, computes its result and emits a proposed fee grant. After the sponsor funds the exact call, a local `submit` command on stdin releases the worker to sign it. The rehearsal records the two process intervals and both finalized signer receipts. For the one-grain service purchase, the buyer retrieves the result over local HTTP, checks its bytes against the published offer and signs their commitment.

## Funded offers and path payments in SDK v11

Every subnet issues its own alpha token and has one market against SILT. In a wallet call, the `asset` field identifies the alpha by its ticker. The market lot is a number of grains of that alpha. Offer quantities and immediate-fill minimums use subnet grains in multiples of that lot. Prices are SILT grains per lot.

| Wallet call under `Paid.call.Market` | Execution |
| --- | --- |
| `Place {asset, side, quantity, price}` | A buy or sell crosses funded offers at their resting prices. Any remainder rests at the signed limit. |
| `Cancel {asset, id}` | The owner releases the unfilled quantity or SILT collateral. |
| `Replace {asset, id, side, quantity, price}` | The owner changes the offer atomically. The replacement receives a new order ID and time priority. An invalid replacement preserves the old offer. |
| `PassiveSell` or `PassiveBuy`, each with `{asset, quantity, price}` | Trades at strictly better prices. It can rest alongside an equal-priced offer on the other side. |
| `Immediate {asset, side, quantity, price, min_fill}` | Fills now within the signed price limit. Any unmatched remainder returns to the wallet. A zero minimum lets the order expire unfilled. A minimum equal to the quantity requires a full fill. |
| `PathPay {sell, buy, recipient, max_input, min_output, valid_until}` | The recipient receives the exact requested destination amount; the payer limits the source spent. Both books settle atomically. |
| `PathSend {sell, buy, recipient, input, min_output, valid_until}` | The payer sells the exact source quantity. The recipient gets the maximum whole destination lots available from those proceeds and must receive the stated minimum. The payer receives SILT too small for the next lot. Insufficient depth rolls the payment back. |

A path payment lets a customer spend one subnet’s alpha and pay someone who wants another’s. A customer holding VEC can pay a seller who accepts SCI. The runtime sells into bids on the first book and buys from asks on the second, using SILT in between. A direct market order only uses one book. Fee sales and both path queries respect available funded depth at the execution block. A failed included business call still pays its transaction fee. The wallet preflights both path variants at a single block using the user's fee choice. [Stellar exchange offers](https://developers.stellar.org/docs/learn/fundamentals/liquidity-on-stellar-sdex-liquidity-pools) · [Stellar path payments](https://developers.stellar.org/docs/build/guides/transactions/path-payments)

For example, the following signed call buys up to 2 VEC and requires at least 1 VEC to fill. It assumes a VEC lot of 1,000 grains. At 800 SILT grains per lot, the most the order could spend is 1.6 SILT before the fee.

```json
{"Paid":{"fee":"Native","call":{"Market":{"Immediate":{"asset":[86,69,67],"side":"Buy","quantity":2000000000,"price":800,"min_fill":1000000000}}}}}
```

Pass the JSON file through `sdk_wallet.py --genesis "$GENESIS" send "$KEY" order.json`. A holder can use the same fee options for subnet delegation and epoch calls. The higher-level commands are described in the [subnet CLI guide](SILTCLI.md#subnet-tokens-and-epoch-scoring).

### Private SCP proof verification

Build the experimental native verifier with `cargo build --locked --manifest-path substrate/clients/wallet/Cargo.toml --features private-scp-native --bin silt-wallet`. Provide an independently trusted private genesis, terminal block hash, validator keys and quorum threshold in the anchor file. The wallet accepts the candidate and its witnesses on standard input. The target height and account come from the caller.

```sh
silt-wallet scp-anchor-key
silt-wallet verify-scp-anchor anchor.json < genesis-proof.json
silt-wallet verify-scp-header anchor.json 400001 < finality.json
silt-wallet verify-scp-transition anchor.json < terminal-transition-proof.json
silt-wallet verify-scp-history anchor.json "$HEIGHT" < headers.ndjson
silt-wallet scp-payout-keys SCPT "$COLD_ACCOUNT" "$OPERATOR"
silt-wallet verify-scp-payout anchor.json "$HEIGHT" SCPT "$COLD_ACCOUNT" "$OPERATOR" < subnet-payout.json
silt-wallet scp-participation-keys "$ACCOUNT"
silt-wallet verify-scp-participation anchor.json 400002 "$ACCOUNT" < attendance-payout.json
```

A genesis proof contains the genesis JSON `header` and the `state_getReadProof` response as `state` for the key returned by `scp-anchor-key`. The wallet recomputes the genesis hash and confirms that its state commits to the initial roster and any preconfigured successor.

A finality witness contains the SDK JSON `parent` and `header`, and the SCP `certificate` for the candidate. For blocks after 400002, include consecutive headers from 400001 through the candidate's grandparent in `ancestry`. For a pinned quorum change, include the old quorum's certificate for the immediate predecessor of the activation block as `handoffCertificate`. The single-witness format accepts up to 2,048 intermediate headers. For longer history, stream one JSON object per line from 400001 through the requested height. Each record has a `header` and may include a `certificate`. The outgoing quorum must certify the block before the scheduled change, and the active quorum must certify the target. The wallet checks every parent and uses bounded memory.

For the coordinated private migration, supply the independently pinned terminal header and a trie proof at that block for the raw ASCII storage key `silt/private-scp/pow-transition/v1` as `{"header":...,"state":...}`. The wallet checks the genesis and roster in the authenticated transition record against its anchor. Independently obtain the canonical terminal hash before relying on that proof.

For a subnet payout, request `state_getReadProof` for the keys returned by the wallet at the parent and the credited block. Add those RPC objects as `before` and `after`. The wallet reconstructs liquid alpha and the redeemable stake in the supplied operator's position. It confirms a fresh epoch distribution when the recorded owner reward, miner income and gross validator dividend match the observed increase. Delegated dividend splits and blocks with other changes to that position need a separate reconciliation.

For a native participation payment, provide the recipient and any other attendance signers to the key command. Include both read proofs and the full `extrinsics` list from the credited block. The wallet checks the ordered extrinsics root, verifies each parent attendance signature and bond, computes the recipient's share of escrow, and checks the free balance increase. This mode expects a block containing an isolated payment to that account. The private runtime pays the subsidy for block 400001 in block 400002.


### Bonded SCP finality on private v43

Build the native wallet with `--features private-scp-bonded`. Use an archive node and an anchor obtained independently of that node. Set `SILT_WALLET_BIN` to the rebuilt executable. From the checkout run:

```sh
./siltcli --rpc "$PRIVATE_RPC" --genesis "$PRIVATE_GENESIS" verify-scp-finality --anchor "$TRUSTED_ANCHOR" --height 400009 --address "$PUBLIC_ADDRESS"
./siltcli --rpc "$PRIVATE_RPC" --genesis "$PRIVATE_GENESIS" status --address "$PUBLIC_ADDRESS"
```

The first command checks the entire post-terminal ancestry through the requested height. The founding keys authorize the first child. For each later block, the wallet verifies a trie proof for the eligible keys in its finalized parent and checks the compact vote certificate. With an address, the first command also proves the account’s free balance, bond height, eligibility and gross payment against the certified state root. The second command reports the node’s snapshot, the next voting roster size and threshold, and the account’s gross vote reward from the previous height. The private runtime can reserve part of that reward for an approved purchase plan.
