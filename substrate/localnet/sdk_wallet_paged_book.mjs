import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import * as popup from "../../tools/browser-extension/network.js";
import * as talisman from "../../tools/silt-wallet/apps/extension/src/ui/domains/Silt/chain/network.js";
import {reviewTrade as popupReview} from "../../tools/browser-extension/trade-rpc.js";
import {reviewTrade as talismanReview} from "../../tools/silt-wallet/apps/extension/src/ui/domains/Silt/chain/trade-rpc.js";

const data = JSON.parse(readFileSync(0,"utf8"));
const maker = Buffer.from(data.maker).toString("hex");
function call(method,...args) {
  if (method === "chain_getBlockHash" && args[0] === 0) return data.genesis;
  if (method === "chain_getFinalizedHead") return data.block;
  if (method === "chain_getHeader" || method === "state_getRuntimeVersion") {
    assert.equal(args[0],data.block);
    return method === "chain_getHeader" ? data.header : data.version;
  }
  assert.equal(method,"state_call");
  assert.equal(args[2],data.block);
  if (args[0] === "SiltApi_consensus_state") return data.consensus;
  assert.equal(args[0],"SiltApi_holder_query");
  assert(Object.hasOwn(data.wire,args[1]),"unrecorded wallet call");
  return data.wire[args[1]];
}
assert.equal(data.version.specVersion,22);
const height = Number.parseInt(data.header.number,16);
for (const [implementation,reviewTrade] of [[popup,popupReview],[talisman,talismanReview]]) {
  const snap = {at:data.block,height,genesis:data.genesis,version:data.version.specVersion,call};
  const book = await implementation.market(snap,data.ticker,maker);
  assert.equal(book.counts.Buy,1026n);
  assert.equal(book.counts.Sell,0n);
  assert.equal(book.pages.Buy.rows.length,16);
  assert.deepEqual(book.pages.Buy.rows.map(r=>Number(r.id)),[1025,1026,...Array.from({length:14},(_,i)=>i+1)]);
  assert.equal(book.ownOrders.length,16);
  const deeper = await implementation.turnOrderPage(book,"Buy",null,true);
  assert.equal(deeper.page.rows[0].id,15n);
  const owned = await implementation.turnOrderPage(book,"Own",null,true);
  assert.equal(owned.page.rows[0].id,17n);
  const cancel = await reviewTrade(call,{genesis:data.genesis,account:maker,ticker:data.ticker,
    operation:"cancelOrder",orderId:"1024"});
  assert.equal(cancel.orderId,"1024"); assert.equal(cancel.side,"Buy"); assert.equal(cancel.quantity,"1000");
}
console.log(JSON.stringify({runtime:22, block:data.block, decodedBy:["Silt popup","Silt Talisman fork"],
  totalBids:1026, shownOnFirstPage:16, firstBidOnNextPage:15, firstOwnOrderOnNextPage:17, reviewedCancellationId:1024}));
