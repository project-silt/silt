// Replay the observer's three pinned RPC replies through the shipping browser wallet's decoder.
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {market} from "../../tools/silt-wallet/apps/extension/src/ui/domains/Silt/chain/network.js";

const data = JSON.parse(readFileSync(0, "utf8"));
const replies = data.observer.walletResponses;
const book = await market({
  at: data.block,
  version: data.runtime,
  call(method, api, request, block) {
    assert.equal(method, "state_call");
    assert.equal(api, "SiltApi_holder_query");
    assert.equal(block, data.block);
    assert.ok(Object.hasOwn(replies, request));
    return replies[request];
  },
}, data.ticker, Buffer.from(data.maker).toString("hex"));

assert.equal(book.counts.Buy, data.count);
assert.equal(book.sideCapacity, 1024);
assert.equal(book.ownOrders.length, data.count);
assert.deepEqual(book.bids, [{price: 3000000n, quantity: BigInt(data.count) * book.lot}]);
console.log(JSON.stringify({decoder: "Silt Talisman fork", count: book.counts.Buy, sideCapacity: book.sideCapacity,
  lotGrains: String(book.lot), aggregatedAmountGrains: String(book.bids[0].quantity),
  siltGrainsPerAlpha: String(book.bids[0].price)}));
