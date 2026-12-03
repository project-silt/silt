# Silt participant clients

Subnet teams can use [signed jobs and answers](PRIVATE-WORK.md) to authenticate off-chain work with the enrolled ML-DSA-65 hotkeys and [manual commit/reveal](TIMED-GRADES.md) to keep grade rows private until publication.

For the SDK testnet, follow the [holder walkthrough](../../packages/silt-testnet/SDK-HOLDERS.md) to register a subnet, earn its token and purchase a service. The [SDK wallet reference](SDK-WALLET.md) describes the signer, transaction format and parallel round rules.

## Buy and deliver a file on the historical v8 host

The provider echoes up to 65,536 bytes exactly. The buyer checks the published terms, pins the endpoint, and signs a maximum price in the subnet’s own grains. The provider reserves enough SILT for the purchase fee and a possible refund. The buyer needs the invoice amount in the subnet’s own alpha token and may hold zero SILT.

Use Python 3.9 or later and Bash or Zsh. Run the examples from the extracted source package root. The provider and buyer each use a synced local node on the same v8 genesis after its first finalized staking block. On **each** host set the following values. Change `PORT` if your local RPC uses a different port. Participant calls read from that loopback RPC and sign locally. The remote peer port (normally 30333) accepts signed transactions but serves a smaller API.

```sh
NODE="$PWD/substrate/node/target/release/silt-node"
SPEC="$PWD/testnet-spec.json"
PORT=9944
ASSET=SCI
relay=()
```

The distributed node propagates transactions through outbound peer connections. Keep the empty array for that build. For a historical pull-only observer that cannot propagate transactions, set `relay=(--submit-peer https://your-validator.example)` to the actual public HTTP(S) origin of a connected validator. Keep the service endpoint and validator origin separate.

## Provision the two wallets

A fresh chain has no alpha in circulation. Complete [the reviewed subnet workflow](#run-a-reviewed-subnet-on-the-shared-chain) on this chain and set `ASSET` to its registered ticker. The simplest buyer is the worker who already earned that token. That buyer can pay the one-grain invoice with zero SILT and an empty order book. For a separate new buyer, have that worker transfer one grain to the buyer's public prefix-42 address using the funded-bid and spend commands in the same walkthrough. Use the buyer as the transfer recipient and wait for the finalized transfer.

On the provider host, generate a fresh local key, then share its public address with a funded SILT holder. Set `PROVIDER_KEY` to a private path on this host. On the buyer host, set `BUYER_KEY` to the existing worker key or the separate buyer key that received payment grains.

```sh
"$NODE" keygen "$PROVIDER_KEY"
"$NODE" wallet address --key "$PROVIDER_KEY"
```

In the funded holder's shell, set `FUNDER_KEY` to that holder's local key and `PROVIDER_ADDRESS` to the provider's public address. The example transfers 4,000,000 SILT grains to the provider. That covers a 1,000,000-grain publication fee, 2,000,000 grains of sponsorship and the provider's 1,000,000-grain delivery fee. The funding holder also pays its own transfer fee.

```sh
python3 substrate/clients/research.py --node "$NODE" --genesis "$SPEC" --port "$PORT" \
  --key "$FUNDER_KEY" "${relay[@]}" fund --to "$PROVIDER_ADDRESS" --silt-grains 4000000
```

## Provider

Choose a reachable service origin. On separate machines, configure your HTTPS reverse proxy to forward the service origin to `127.0.0.1:8700` on the provider host. Set `SERVICE_ORIGIN` to that exact origin. For two processes on the same machine use `SERVICE_ORIGIN=http://127.0.0.1:8700`. The stock terms commit to the literal UTF-8 sentence `SILT echo service v1: return the exact requested bytes, up to 65536 bytes.` The provider publishes its SHA-384 digest and the buyer checks the same bytes.

```sh
provider=(python3 substrate/clients/service_provider.py --node "$NODE" --genesis "$SPEC" --port "$PORT" --key "$PROVIDER_KEY" "${relay[@]}")
"${provider[@]}" publish --asset "$ASSET" --price-grains 1 --window 32 \
  --sponsorship-grains 2000000 --endpoint "$SERVICE_ORIGIN" > offer.json
OFFER_ID=$(python3 -c 'import json; print(json.load(open("offer.json"))["offer"])')
"${provider[@]}" serve --offer "$OFFER_ID" --listen 8700
```

Wait for the server's ready message. Share the public offer ID, asset ticker, exact origin and terms with the buyer. The budget covers one sponsored purchase and its possible refund. On delivery the reserved refund fee returns to the provider's free SILT balance. The provider can run `close --offer "$OFFER_ID"` from a second shell to reclaim any unused offer sponsorship. Existing purchases retain their terms and refund reserve.

## Buyer

Set `OFFER_ID`, `ASSET` and `SERVICE_ORIGIN` from the provider. The first command below prints the finalized height and current token balance. It must show at least one grain. Choose `VALID_UNTIL` as the latest height at which you authorize the purchase, allowing time for inclusion. The offer's separate 32-block delivery window begins when the purchase is included. Create a small request or supply an existing file up to 65,536 bytes. Choose fresh paths for the private order record, downloaded file and attestation.

```sh
python3 substrate/clients/research.py --node "$NODE" --genesis "$SPEC" --port "$PORT" \
  --key "$BUYER_KEY" status --asset "$ASSET"
printf '%s\n' 'SILT service check' > request.bin
buyer=(python3 substrate/clients/service_buyer.py --node "$NODE" --genesis "$SPEC" --port "$PORT" --key "$BUYER_KEY" "${relay[@]}")
"${buyer[@]}" buy --offer "$OFFER_ID" --asset "$ASSET" --max-price-grains 1 --valid-until "$VALID_UNTIL" \
  --endpoint "$SERVICE_ORIGIN" --request request.bin --record order.json
"${buyer[@]}" download --record order.json --request request.bin --file received.bin --attestation provider.json
"${buyer[@]}" accept --record order.json --file received.bin --attestation provider.json
```

Each paid command prints the finalized fee and payment preview on standard error before signing. Results and finalized transaction IDs go to standard output.

The buyer commits the SHA-384 digest of the request when purchasing. To download, the buyer answers a fresh, single-use 30-second challenge bound to the genesis and purchase. The client verifies the provider's ML-DSA signature over the purchase and returned bytes. At acceptance it reads the saved file again, verifies the signature, and authorizes delivery. The provider verifies the buyer signature before submitting settlement. The buyer saves the provider’s acknowledged transaction ID and height next to the order in `order.json.settlement.json`, then waits for its local node to finalize that height and checks that the purchase left escrow. If the local verification times out, keep both files and repeat the same `accept` command. It verifies the existing acknowledgement without contacting the provider or submitting another payment. The node needs historical state at the settlement height and its parent for this check. [Lagged-buyer regression](../localnet/verified-service-buyer-lag.json)

If the provider settles the order and its response is lost before the buyer saves `order.json.settlement.json`, the v8 buyer cannot recover that acknowledgement automatically. Ask the provider for the transaction ID and height. Check your node’s finalized records for delivery of that order before retrying or paying for a new purchase.

If the provider is unavailable or the result cannot be authenticated, the buyer can reclaim the invoice after the on-chain deadline. This command talks directly to the public node and can run while the provider is offline.

```sh
"${buyer[@]}" refund --record order.json
```

Network requests use timeouts. The default wait for a finalized transaction or refund eligibility is 90 seconds and `--timeout SECONDS` can change it. A finality timeout after submission reports the transaction ID. Look up the finalized outcome before retrying.

## Reproduce locally

```sh
python3 substrate/localnet/service_http.py --node "$PWD/substrate/node/target/release/silt-node" --report /tmp/silt-service-http-run.json
```

The drill creates two validators, one observer and separate provider and buyer wallet directories. It pays a one-grain invoice after an HTTP download, verifies that changing the saved file stops acceptance, and exercises a separate refund with the provider stopped. The report records finalized hashes, fee previews and balances. All processes in this drill run under one operator.

## Run a reviewed subnet on the shared chain

The following commands connect to the already-running testnet after its first finalized staking block. One owner, one worker and two reviewers use their own local wallet keys. A funded holder supplies the owner’s operating balance. After the worker submits an artifact, both reviewers must approve it to release issuance. The worker earns 50%, the reviewers share 50%, and the owner earns zero. Rules are fixed at registration.

**Set up each participant.** From the extracted package root in Bash or Zsh, set the binary and spec paths below. Use the public RPC port of a synced local node. Set `HOLDER_KEY` to a fresh private path for your role, generate the key once, and keep the file on your own machine. An existing funded holder uses their existing local key. Exchange public prefix-42 addresses, then set `OWNER`, `WORKER`, `REVIEWER_A` and `REVIEWER_B` to the corresponding addresses wherever a command needs them.

```sh
NODE="$PWD/substrate/node/target/release/silt-node"
SPEC="$PWD/testnet-spec.json"
PORT=9944
HOLDER_KEY="$HOME/private-research-wallet.key"
"$NODE" keygen "$HOLDER_KEY"
research() {
  python3 substrate/clients/research.py --node "$NODE" --genesis "$SPEC" --port "$PORT" --key "$HOLDER_KEY" "$@"
}
research status
```

Check the genesis against the distributor’s identifier. Status also reports your account nonce, SILT balance, finalized height and current registration burn. Choose an unused ticker and pay attention to intervening registrations. The following amounts assume a one-SILT burn. The owner signs a maximum and can choose a fresh ticker or retry at a later price.

**Fund and register.** In the funding holder's shell, transfer 1.1 SILT of their existing balance to the owner.

```sh
research fund --to "$OWNER" --silt-grains 1100000000
```

In the owner's shell, choose the ticker, write the public review rules and register. Set `DEADLINE` to a future finalized height sufficient for the human work and two reviews, within 4,096 blocks of assignment. Share the exact brief bytes with the worker and both reviewers. This example uses a two-reviewer rule and open miner admission.

```sh
TICKER=SCI
printf '%s\n' 'Both reviewers independently verify the arithmetic and approve a correct derivation.' > rules.txt
printf '%s\n' 'Give the sum of the first four positive integers with a derivation.' > brief.txt
research register --asset "$TICKER" --rules rules.txt --reviewer "$REVIEWER_A" --reviewer "$REVIEWER_B" --max-burn-grains 1000000000
research open --asset "$TICKER" --worker "$WORKER" --brief brief.txt --deadline "$DEADLINE"
```

**Submit the work.** The worker sets the same `TICKER`, writes the artifact, and prepares a public fee-grant request. The program verifies the brief against the active assignment. It binds the SHA-384 artifact digest to the task, genesis, signing account and current nonce. Give the owner `worker-request.json`. Give each reviewer the exact artifact bytes.

```sh
printf '%s\n' '1 + 2 + 3 + 4 = 10.' > result.txt
research prepare-submit --asset "$TICKER" --brief brief.txt --artifact result.txt --out worker-request.json
```

The owner runs the first command below and waits for its finalized grant receipt. The worker runs the second. The owner prepays this specific submission’s fee. A missing grant, changed call hash or used nonce stops the workflow. The worker sees the exact approved call and fee source before signing. Each command returns a transaction ID, finalized block hash and height.

An unused grant stays under its sponsor’s control. The sponsor can reclaim it with `research revoke --to "$WORKER" --nonce N`, where `N` is the nonce in that worker’s grant request. A revoke is a fee-paying transaction.

```sh
# Owner
research grant --to "$WORKER" --request worker-request.json --valid-until "$DEADLINE"
# Worker
research execute --request worker-request.json --sponsor "$OWNER"
```

**Review independently.** Each reviewer examines the brief, rules and artifact, then chooses `--approve` or `--reject`. These commands illustrate reviewer A. On the second reviewer’s machine use `review-b.json` and use `$REVIEWER_B` in the corresponding owner command. Each reviewer returns their own public request to the owner and signs from their own key after the grant finalizes.

```sh
# Reviewer A
research prepare-vote --asset "$TICKER" --brief brief.txt --artifact result.txt --approve --out review-a.json
# Owner, after receiving the request
research grant --to "$REVIEWER_A" --request review-a.json --valid-until "$DEADLINE"
# Reviewer A
research execute --request review-a.json --sponsor "$OWNER"
research status --asset "$TICKER"
```

On an accepted task in the initial subsidy era, the status records 250,000,000 issued subnet grains, 125,000,000 paid to the worker and 62,500,000 per reviewer. An empty book permits the same work and payouts. With this threshold, one rejection ends the assignment. The owner can open another task and each holder can prepare fresh requests at their current nonce.

**Spend with zero SILT.** As owner, enter a funded bid. As worker, transfer one subnet grain to the owner's address using the book to pay the chain fee. Set `SPEND_UNTIL` to a height by which the worker is willing to trade. At the illustrated price and lot size, preflight shows a fee sale of 500,000 subnet grains and zero SILT change. Other holders can fill that bid before the worker’s transaction lands.

```sh
# Owner
research bid --asset "$TICKER" --quantity-grains 500000 --silt-grains-per-lot 2000
# Worker
research spend --asset "$TICKER" --to "$OWNER" --token-grains 1 --min-price 2000 --max-fee-token-grains 500000 --max-change-grains 0 --valid-until "$SPEND_UNTIL"
research status --asset "$TICKER"
```

Keep the registration, assignment, grant, vote and spend receipts for the reviewer. The participant commands only use the node’s public transaction and state APIs. Reproducing the full setup as a local rehearsal is a separate operator exercise. [Four-validator verification harness](../localnet/research_participants.py)

To submit to a specific validator, put `--submit-peer https://validator.example` before the holder subcommand. This optional route sends the signed SCALE transaction to the validator’s public listener after checking its genesis. The local node still supplies the fee quote, next nonce and independently finalized receipt.
