# Earn and spend subnet tokens on the SDK testnet

A chain validator secures blocks and earns SILT. A subnet validator reviews work under that subnet’s published rules and earns its token. A participant can do both with the appropriate stake and permissions. This walkthrough uses a funded subnet owner, a worker starting with zero SILT, a reviewer starting with zero SILT and a service provider. Each signs locally with a different key.

## Set up your wallet

Use Bash or Zsh, Python 3.9 or newer, the release’s silt-wallet on PATH and a synced SDK RPC after the first staking block. Enter a fresh writable directory for this exercise. On each participant’s machine set CLIENTS to the absolute path of the release’s substrate/clients directory, RPC to the local HTTP endpoint, GENESIS to the independently verified genesis hash, and TICKER to the same unused uppercase ASCII ticker. Set the four public addresses OWNER, WORKER, REVIEWER and PROVIDER. Each participant sets only their own private key path, such as WORKER_KEY. A fresh participant creates a key with the first command below and shares the address printed by the second. An existing holder uses their existing key.

~~~sh
silt-wallet keygen holder.key
silt-wallet address holder.key
export CLIENTS RPC GENESIS TICKER OWNER WORKER REVIEWER PROVIDER
w() { python3 "$CLIENTS/sdk_wallet.py" --rpc "$RPC" --genesis "$GENESIS" "$@"; }
r() { python3 "$CLIENTS/sdk_round.py" --rpc "$RPC" --genesis "$GENESIS" --ticker "$TICKER" "$@"; }
h() { python3 "$CLIENTS/sdk_holder.py" --rpc "$RPC" --genesis "$GENESIS" --ticker "$TICKER" "$@"; }
printf '"Supply"\n' > supply-query.json
w query supply-query.json
~~~

One SILT and one whole subnet token each contain 1,000,000,000 grains of their own asset. The rehearsal fee is 1,000,000 SILT grains. For the complete example, the owner needs the chosen registration burn plus **8 fees** of free SILT. That covers registration, opening the round, two grants including their escrow, and posting and funding one bid. The provider needs **4 fees** for publication, two reserved fees and delivery. If the owner funds the provider too, add those 4 fees and a transfer fee to the owner's budget. Obtain funds from matured mining rewards, staking income or a funded holder. No founding allocation is assumed.

The holder helper reads finalized state and prints JSON for the wallet to preview or sign. A funding holder may use the following transfer for the provider. Set FUNDER_KEY to the local funding key. The provider amount here assumes the rehearsal fee above.

~~~sh
h fund --to "$PROVIDER" --amount 4000000 > fund-provider.json
w send "$FUNDER_KEY" fund-provider.json
~~~

## Register and open a reviewed round

The owner inspects next_registration in the supply query and chooses the maximum SILT they will burn. The example cap is 1 SILT. Another registration can move the price before inclusion. The runtime burns the execution price if it is within the signed cap. A failed included action can still cost its fee. Registration starts the subnet at zero issuance. There is no inter-registration cooldown once the chain opens registration.

Save and distribute exactly the same rules.txt and brief.txt bytes. This example uses one reviewer, a 50/50 worker/reviewer split and open admission. The owner takes zero. Adding --fixed to the register command makes the rules final at registration. The default allows the owner to submit Subnet.Edit with the current version and a complete rules object, or permanently Subnet.Freeze that version, while the subnet is idle. A fixed policy can still accept new tasks under those rules. The runtime supports its published review, dot-product and bounded-program policy types. See the [wallet and policy reference](../../substrate/clients/SDK-WALLET.md).

~~~sh
MAX_BURN=1000000000
printf '%s\n' 'Give a positive score for a correct sum with a derivation. Otherwise score zero.' > rules.txt
printf '%s\n' 'Show the sum of the first four positive integers.' > brief.txt
h register --reviewer "$REVIEWER" --rules rules.txt --max-burn "$MAX_BURN" > register.json
w preview "$OWNER_KEY" register.json
w send "$OWNER_KEY" register.json > registration-receipt.json
h status
h open --worker "$WORKER" --brief brief.txt --submit-blocks 120 --review-blocks 240 > open.json
w send "$OWNER_KEY" open.json > open-receipt.json
~~~

The finalized subnet query shows registration_burn, fixed, version and the issued counter. Its round field shows the assigned worker, deadlines and terms commitment. Adjust the deadlines for the human work involved. Both deadlines together must fit within 4,096 blocks from opening.

## Submit, review and receive the token

On the worker’s machine, save the answer as result.txt. The preparation command checks the rules and the assigned brief against finalized state. It outputs a public request binding the exact call, account, nonce and expiry. Give the owner worker-request.json. Give the reviewer the brief and result bytes. Only the worker holds WORKER_KEY.

~~~sh
printf '%s\n' '1 + 2 + 3 + 4 = 10.' > result.txt
r --key "$WORKER_KEY" --rules rules.txt submit --brief brief.txt --artifact result.txt > worker-request.json
~~~

The owner inspects the account, call and expiry and runs the first command. Once that grant finalizes, the worker runs the second. Each command checks the genesis and current nonce before signing. A participant whose nonce changed prepares a fresh request. The sponsor can reclaim unused escrow using the paid Revoke call with the original worker account and nonce.

~~~sh
# Owner, with the public request
w grant "$OWNER_KEY" worker-request.json > worker-grant-receipt.json
# Worker, after grant finality
w use-grant "$WORKER_KEY" worker-request.json --sponsor "$OWNER" > work-receipt.json
~~~

The reviewer checks the actual artifact against the brief and independently picks the integer score. Set SCORE to that choice, from 0 to 65,535. For a missing submission use a null artifact and zero score after the submission deadline. The regular reviewed example below expects a submitted result.

~~~sh
python3 - "$WORKER" "$SCORE" <<'PY' > scores.json
import json, sys
print(json.dumps([{"worker": sys.argv[1], "brief": "brief.txt",
                   "artifact": "result.txt", "score": int(sys.argv[2])}]))
PY
r --key "$REVIEWER_KEY" --rules rules.txt vote --scores scores.json > reviewer-request.json
# Owner checks the review request and funds its fee
w grant "$OWNER_KEY" reviewer-request.json > reviewer-grant-receipt.json
# Reviewer signs the ballot
w use-grant "$REVIEWER_KEY" reviewer-request.json --sponsor "$OWNER" > vote-receipt.json
~~~

On the owner's machine run h status and inspect last_round. In the initial subsidy era, an accepted round in this example pays 125,000,000 subnet grains to the worker and 125,000,000 to the reviewer. The one authorized ballot settles this round. A zero score rejects it and issues zero grains. The purchase below uses a worker who earned tokens.

## Buy a service for one subnet grain

The provider supplies a reachable SERVICE_ORIGIN, publishes exact terms in service-terms.txt and arranges how to receive requests and deliver bytes. The buyer gets the exact terms, public provider address and finalized offer receipt via their agreed channel. Set SERVICE_ORIGIN on both machines and export it. A 120-block delivery window starts on purchase.

~~~sh
export SERVICE_ORIGIN
h publish --terms service-terms.txt --origin "$SERVICE_ORIGIN" > publish.json
w send "$PROVIDER_KEY" publish.json > offer-receipt.json
~~~

Choose a fee source for this purchase. With an executable bid the **book** sells part of the buyer’s tokens for the chain fee. The buyer needs 1,000,001 subnet grains at the illustrated price. With **service sponsorship** the provider’s reserve pays the fee and reserves a second fee for a possible refund. The buyer only needs the one invoice grain. An empty order book cannot fund a book fee.

For the book choice the owner posts a bid. The quantity is 1,000,000 subnet grains. The price is 1,000 SILT grains per lot of 1,000 subnet grains, so this bid escrows 1,000,000 SILT grains. If another trader fills the bid, the buyer needs another executable bid within the signed limits.

~~~sh
h bid > bid.json
w send "$OWNER_KEY" bid.json > bid-receipt.json
~~~

The buyer saves their request bytes as request.bin. Set PURCHASE_FEE to book or sponsored. Compare the finalized offer with the public provider, currency, terms, endpoint and one-grain price before signing. Review the wallet’s sale and change estimate when using a bid. If the offer was closed, its identifier will have no live offer.

~~~sh
export PURCHASE_FEE
h buy --offer offer-receipt.json --provider "$PROVIDER" --buyer "$WORKER" --terms service-terms.txt \
  --origin "$SERVICE_ORIGIN" --request request.bin --fee "$PURCHASE_FEE" > buy.json
w preview "$WORKER_KEY" buy.json
w send "$WORKER_KEY" buy.json > purchase-receipt.json
~~~

Send the request bytes and public purchase receipt to the provider. The provider can independently query Purchase using the receipt-derived order ID and verify the buyer, offer, deadline and request digest. The chain escrows the invoice while delivery is pending. After receiving and checking the agreed output, the buyer saves the exact accepted bytes in delivered.bin and signs an acceptance. Give acceptance.json and the public purchase receipt to the provider, who also has the delivered bytes. The provider must submit before the delivery window closes.

~~~sh
# Buyer
h accept --order purchase-receipt.json --offer offer-receipt.json --provider "$PROVIDER" \
  --buyer "$WORKER" --request request.bin --result delivered.bin > acceptance-input.json
silt-wallet accept "$WORKER_KEY" < acceptance-input.json > acceptance.json
# Provider
h deliver --order purchase-receipt.json --provider "$PROVIDER" --result delivered.bin \
  --acceptance acceptance.json > deliver.json
w send "$PROVIDER_KEY" deliver.json > delivery-receipt.json
~~~

If delivery fails, the buyer can instead recover the invoice after the finalized height exceeds the on-chain deadline. A sponsored purchase carries its own refund fee. A book-funded purchase needs a fresh funded quote or another eligible fee source. With the illustrated 1,000-grain lots and unit price, another fee bid and at least 1,000,000 remaining buyer grains would cover a book refund.

~~~sh
h refund --order purchase-receipt.json --buyer "$WORKER" > refund.json
w preview "$WORKER_KEY" refund.json
w send "$WORKER_KEY" refund.json > refund-receipt.json
~~~

After a finalized delivery or refund, Purchase returns null for this order. The one invoice grain goes to the provider on delivery or back to the buyer on refund. Store the finalized receipts with the public rules, brief and service commitments. The [SDK acceptance workload](../../substrate/localnet/sdk_subnet_workload.py) exercises independent participants, competing fee sales, service delivery and a timed refund.
