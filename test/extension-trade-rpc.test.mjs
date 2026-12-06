import test from "node:test";
import assert from "node:assert/strict";
import {market,orderPageView,turnOrderPage} from "../tools/browser-extension/network.js";
import {reviewTrade, submitTrade} from "../tools/browser-extension/trade-rpc.js";
import * as privateWalletTrade from "../tools/silt-wallet/apps/extension/src/ui/domains/Silt/chain/trade-rpc.js";
import {reviewTransfer, submitTransfer, transferGrains} from "../tools/browser-extension/send-rpc.js";

const account = "01".repeat(32), other = "02".repeat(32);
const hash = n => "0x" + n.toString(16).padStart(64, "0");
const le = (n, width = 8) => Array.from({length:width}, (_, i) => Number(BigInt(n) >> BigInt(8 * i) & 255n));
const wire = (...parts) => "0x" + Buffer.from(parts.flat()).toString("hex");
const order = (id, owner, price, quantity) => [...le(id), ...Buffer.from(owner, "hex"), ...le(price), ...le(quantity)];
const compact = n => n < 64 ? [n * 4] : le(n * 4 + 1, 2);
const args = {genesis:hash(0), account, ticker:"GAMMA", operation:"buy", quantityInput:"1.25"};
const signed = {account, extrinsic:"0x1234", extrinsic_hash:hash(123)};

function fixture(overrides = {}) {
  const s = {height:50, nonce:7, fee:1000000, free:1000000000, alpha:2000000000, lot:1000, pos:true,
    bids:[[1,other,90,1000000000]], asks:[[2,account,100,500000000],[3,other,100,1000000000],[4,other,110,1000000000]],
    sent:[], ...overrides};
  const call = async (method, ...params) => {
    if (method === "chain_getBlockHash") return hash(params[0]);
    if (method === "chain_getFinalizedHead") return hash(s.height);
    if (method === "chain_getHeader") return {number:"0x" + s.height.toString(16)};
    if (method === "state_getRuntimeVersion") return {specName:s.specName ?? "silt-sdk", specVersion:s.version ?? 11, transactionVersion:1};
    if (method === "author_submitExtrinsic") { s.sent.push(params[0]); return s.returned ?? signed.extrinsic_hash; }
    assert.equal(method,"state_call"); assert.equal(params[2],hash(s.height));
    if (params[0] === "SiltApi_consensus_state") return wire(0,0,s.pos ? 1 : 0);
    const kind = Buffer.from(params[1].slice(2), "hex")[0];
    if (kind === 0) return wire(0,Array(56).fill(0),0,le(s.fee));
    if (kind === 1) return wire(1,le(s.free),le(s.nonce));
    if (kind === 2) return wire(2,le(s.alpha),1);
    if (kind === 7) {
      const message=Buffer.from("insufficient funded bids");
      if (!s.bids.some(order=>order[1]!==account)) return wire(13,[message.length*4,...message]);
      const data = Buffer.from(params[1].slice(2), "hex");
      const ticker = data.subarray(2, 2 + data[1] / 4);
      const fills = s.feeFills ?? [[1, 90, 11112000]];
      return wire(7,[ticker.length * 4,...ticker],le(1000),le(1000000),le(11112000),le(1000080),le(80),
        compact(fills.length),fills.flatMap(row => row.flatMap(n => le(n))));
    }
    if (kind === 3) return wire(3,Array(44).fill(0),le(s.lot));
    if (kind === 97 || kind === 98) {
      const data=Buffer.from(params[1].slice(2),"hex");
      let offset=2+data[1]/4, all, after, limit, payload;
      if (kind === 97) {
        const side=data[offset++], hasCursor=data[offset++];
        after=hasCursor ? [Number(data.readBigUInt64LE(offset)),Number(data.readBigUInt64LE(offset+8))] : null;
        offset+=hasCursor ? 16 : 0;
        limit=data.readUInt16LE(offset);
        all=(side ? s.asks : s.bids);
        const rows=all.filter(([id,,price])=>!after || (price===after[0] ? id>after[1] : side ? price>after[0] : price<after[0]));
        const page=rows.slice(0,limit);
        const end=page.at(-1);
        payload=wire(97,le(10000),le(all.length),compact(page.length),page.flatMap(row=>order(...row)),
          rows.length>limit ? [1,...le(end[2]),...le(end[0])] : [0]);
      } else {
        const owner=data.subarray(offset,offset+32).toString("hex"); offset+=32;
        const present=data[offset++]; after=present ? Number(data.readBigUInt64LE(offset)) : 0;
        offset+=present ? 8 : 0;
        limit=data.readUInt16LE(offset);
        all=[...s.bids.map(row=>[0,row]),...s.asks.map(row=>[1,row])].filter(([,row])=>row[1]===owner&&row[0]>after).sort((a,b)=>a[1][0]-b[1][0]);
        const page=all.slice(0,limit);
        payload=wire(98,compact(page.length),page.flatMap(([side,row])=>[side,...order(...row)]),
          all.length>limit ? [1,...le(page.at(-1)[1][0])] : [0]);
      }
      assert.equal(data.length,offset+2);
      (s.pages ||= []).push({kind,after,limit});
      return payload;
    }
    assert.equal(kind,6);
    return wire(6,le(10000),compact(s.bids.length),s.bids.flatMap(a=>order(...a)),compact(s.asks.length),s.asks.flatMap(a=>order(...a)));
  };
  return {s,call};
}

test("transfers retain grain precision and refund an alpha fee sale without spending the principal twice", async () => {
  assert.equal(transferGrains("0.000000001"), 1n);
  assert.equal(transferGrains("18446744073.709551615"), 2n**64n - 1n);
  for (const value of ["0","0.0000000001","18446744073.709551616","1e-9","-1"," 1"]) {
    assert.throws(() => transferGrains(value));
  }
  const {call,s} = fixture({free:0n,alpha:11112001n,version:20});
  const input = {genesis:args.genesis, account, to:other, ticker:"GAMMA", amountInput:"0.000000001",
    feeChoice:{mode:"auto",ticker:"GAMMA"}};
  const review = await reviewTransfer(call,input);
  assert.equal(review.request.amount,"1");
  assert.equal(review.request.to,other);
  assert.equal(review.request.fee.maxTokens,"11112000");
  assert.equal(review.feeQuote.nativeChange,"80");
  s.alpha--;
  await assert.rejects(submitTransfer(call,review,signed), error => error.mayHaveBeenSubmitted === false && /free GAMMA balance/.test(error.message));
  s.alpha++; s.bids=[];
  await assert.rejects(reviewTransfer(call,input),/funded bids/);
  await assert.rejects(submitTransfer(call,review,signed), error => error.mayHaveBeenSubmitted === false && /funded bids/.test(error.message));
  assert.deepEqual(s.sent,[]);
});

test("transfer preflight keeps a native fee native and checks the sender nonce and approved checkpoint", async () => {
  const {call,s} = fixture({free:1000001n,version:20});
  const input = {genesis:args.genesis, account, to:other, ticker:"SILT", amountInput:"0.000000001",
    feeChoice:{mode:"auto",ticker:"GAMMA"}};
  const review = await reviewTransfer(call,input);
  assert.equal(review.feeQuote,undefined);
  s.free--;
  await assert.rejects(submitTransfer(call,review,signed), /free SILT balance/);
  s.free++; s.nonce++;
  await assert.rejects(submitTransfer(call,review,signed), /changed/);
  s.nonce--;
  await assert.rejects(submitTransfer(call,{...review,block:hash(2)},signed), /changed/);
  assert.deepEqual(s.sent,[]);
  await submitTransfer(call,review,signed);
  assert.deepEqual(s.sent,[signed.extrinsic]);
});

test("immediate buy walks funded asks, skips own supply and signs with a hard maximum and full fill",async () => {
  const {call,s} = fixture();
  const r = await reviewTrade(call,args);
  assert.deepEqual(r.request, {genesis:args.genesis,nonce:"7",ticker:"GAMMA",operation:"buy",quantity:"1250000000",price:"110"});
  assert.equal(r.total,"127500000"); assert.equal(r.maxTotal,"137500000"); assert.equal(r.fee,"1000000");
  s.free=138499999;
  await assert.rejects(reviewTrade(call,args),/maximum order value/);
  s.free=1000000000;
  await assert.rejects(reviewTrade(call,{...args,quantityInput:"2.25"}),/funded asks from other accounts/);
  s.asks=[s.asks[0]];
  await assert.rejects(reviewTrade(call,{...args,quantityInput:"0.25"}),/funded asks/);
});

test("alpha-only accounts fund a resting ask and cancellation; the trade checks its principal separately",async()=>{
  const {call,s}=fixture({free:0n,alpha:1011112000n});
  const ask={...args,operation:"ask",quantityInput:"1",priceInput:"0.1",feeChoice:{mode:"auto",ticker:"GAMMA"}};
  const r=await reviewTrade(call,ask);
  assert.equal(r.request.fee.maxTokens,"11112000");
  assert.equal(r.feeQuote.nativeChange,"80");
  s.alpha--;
  await assert.rejects(submitTrade(call,r,signed),e=>e.mayHaveBeenSubmitted===false && /ask and its fee/.test(e.message));
  await assert.rejects(reviewTrade(call,{...args,feeChoice:ask.feeChoice}),/maximum order value/);
  const cancel=await reviewTrade(call,{...ask,operation:"cancelOrder",orderId:"2"});
  assert.equal(cancel.request.fee.minPrice,"90");
  s.bids=[[1,account,90,1000000000]];
  await assert.rejects(submitTrade(call,cancel,signed),e=>e.mayHaveBeenSubmitted===false && /funded bids/.test(e.message));
  assert.deepEqual(s.sent,[]);
});

test("Silt v21 shows full book depth while quotes limit individual makers at the same price", async () => {
  const asks = Array.from({length:1024}, (_, i) => [i + 1, i < 767 ? account : other, 100, 1000]);
  const {call, s} = fixture({version:21, bids:[], asks});
  const review = await reviewTrade(call, {...args, quantityInput:"0.000256"});
  assert.equal(review.total, "25600");
  await assert.rejects(reviewTrade(call, {...args, quantityInput:"0.000257"}), /256 makers/);
  const ask = {...args, operation:"ask", priceInput:"0.1"};
  await assert.rejects(reviewTrade(call, ask), /book is full/);
  s.asks.pop();
  await assert.rejects(reviewTrade(call, {...args, quantityInput:"0.000257"}), /not enough funded asks/);
  assert.equal((await reviewTrade(call, ask)).side, "Sell");
  s.version = 20;
  await assert.rejects(reviewTrade(call, ask), /SCALE length/);
  s.asks = asks.slice(0, 256);
  await assert.rejects(reviewTrade(call, ask), /book is full/);
});

test("a full bid side can reuse a slot cleared by the same signed alpha fee sale", async () => {
  const bids = Array.from({length:1024}, (_, i) => [i + 1, i === 0 ? account : other, 90, 11112000]);
  const {call,s} = fixture({version:21, bids, asks:[], feeFills:[[2,90,11112000]]});
  const bid = {...args, operation:"bid", quantityInput:"1", priceInput:"0.09",
    feeChoice:{mode:"token", ticker:"GAMMA"}};
  const valid = await reviewTrade(call,bid);
  assert.equal(valid.request.operation,"bid");
  assert.equal(valid.request.fee.ticker,"GAMMA");
  assert.equal(valid.feeQuote.firstFill.id,"2"); // the first bid belongs to the payer
  assert.deepEqual(s.sent,[]);
  await assert.rejects(reviewTrade(call,{...bid,feeChoice:{mode:"native"}}),/book is full/);
  await assert.rejects(reviewTrade(call,{...bid,feeChoice:{mode:"token",ticker:"VEC"}}),/book is full/);
  s.asks = Array.from({length:1024}, (_, i) => [i + 1025, other, 100, 1000]);
  await assert.rejects(reviewTrade(call,{...bid,operation:"ask",priceInput:"0.1"}),/book is full/);
  s.height++;
  s.bids[1][3] += 1000; // The same fee still fits its signed maximum but leaves a partial bid.
  await assert.rejects(submitTrade(call,valid,signed),
    e => e.mayHaveBeenSubmitted === false && /book is full/.test(e.message));
  assert.deepEqual(s.sent,[]);
  s.bids[1][3] -= 1000;
  s.feeFills=[[1,90,11112000]]; // a node reporting the payer's own bid cannot grant a slot
  await assert.rejects(reviewTrade(call,bid),/book is full/);
  s.bids[1][3] = 5000000;
  s.feeFills=[[2,90,5000000],[3,90,6112000]]; // fully sweeps one maker before partially filling the next
  assert.equal(await submitTrade(call,valid,signed),signed.extrinsic_hash);
  assert.deepEqual(s.sent,[signed.extrinsic]); // fee and passive bid are one signed operation
});

test("passive orders and cancellation review funded backing, price ticks and identity",async () => {
  const {call,s} = fixture();
  const ask = {...args,operation:"ask",priceInput:"0.1"};
  const bid = {...args,operation:"bid",priceInput:"0.1"};
  assert.equal((await reviewTrade(call,ask)).quantity,"1250000000");
  assert.equal((await reviewTrade(call,bid)).maxTotal,"125000000");
  await assert.rejects(reviewTrade(call,{...ask,priceInput:"0.089"}),/trade immediately/);
  await assert.rejects(reviewTrade(call,{...bid,priceInput:"0.101"}),/trade immediately/);
  await assert.rejects(reviewTrade(call,{...ask,priceInput:"0.100000001"}),/price tick/);
  for (const quantityInput of ["1e-6","0","0.000000001","4.0000000001","18446744073.709551616"]) {
    await assert.rejects(reviewTrade(call,{...bid,quantityInput}));
  }
  const cancel = {...args,operation:"cancelOrder",orderId:"2"};
  const result = await reviewTrade(call,cancel);
  assert.deepEqual(result.request,{genesis:args.genesis,nonce:"7",ticker:"GAMMA",operation:"cancelOrder",orderId:"2"});
  assert.equal(result.side,"Sell"); assert.equal(result.total,"50000000");
  await assert.rejects(reviewTrade(call,{...cancel,orderId:"3"}),/no longer open/);
  s.alpha=1000;
  await assert.rejects(reviewTrade(call,ask),/free alpha balance/);
  s.free=0;
  await assert.rejects(reviewTrade(call,cancel),/free SILT balance is too low for the network fee/);
});

test("recheck prevents stale review and permits price improvements while using the originally signed maximum",async () => {
  const {call,s} = fixture();
  const r = await reviewTrade(call,args);
  s.height++;
  s.asks[2][2]=120;
  await assert.rejects(submitTrade(call,r,signed),e=>e.mayHaveBeenSubmitted===false);
  s.asks[2][2]=105; s.free=135000000;
  await assert.rejects(submitTrade(call,r,signed),e=>e.mayHaveBeenSubmitted===false);
  s.free=200000000;
  await assert.rejects(submitTrade(call,r,{...signed,account:other}),e=>e.mayHaveBeenSubmitted===false);
  s.nonce++;
  await assert.rejects(submitTrade(call,r,signed),e=>e.mayHaveBeenSubmitted===false);
  s.nonce--;
  assert.deepEqual(s.sent,[]);
  assert.equal(await submitTrade(call,r,signed),signed.extrinsic_hash);
  s.returned=hash(666);
  await assert.rejects(submitTrade(call,r,signed),e=>e.mayHaveBeenSubmitted!==false);
  assert.deepEqual(s.sent,[signed.extrinsic,signed.extrinsic]);
});

test("the private v37 browser wallet rechecks both sides and sends the original signed order on improvement", async () => {
  for (const operation of ["buy", "sell"]) {
    const {call,s} = fixture({version:37, specName:"silt-pq", asks:[[3,other,100,2000000000]],
      bids:[[4,other,100,2000000000]]});
    const book = operation === "buy" ? s.asks : s.bids;
    const review = await privateWalletTrade.reviewTrade(call, {...args, operation});
    s.height++;
    book[0][3] = 1000000000;
    await assert.rejects(privateWalletTrade.submitTrade(call,review,signed), e => e.mayHaveBeenSubmitted === false);
    book[0][3] = 2000000000;
    book[0][2] = operation === "buy" ? 101 : 99;
    await assert.rejects(privateWalletTrade.submitTrade(call,review,signed), e => e.mayHaveBeenSubmitted === false);
    assert.deepEqual(s.sent, []);
    book[0][2] = operation === "buy" ? 99 : 101;
    assert.equal(await privateWalletTrade.submitTrade(call,review,signed), signed.extrinsic_hash);
    assert.deepEqual(s.sent, [signed.extrinsic]);
  }
});

test("stale cancellation or newly crossing passive order are rejected before broadcast",async () => {
  const {call,s}=fixture();
  const bid=await reviewTrade(call,{...args,operation:"bid",priceInput:"0.095"});
  const cancel=await reviewTrade(call,{...args,operation:"cancelOrder",orderId:"2"});
  s.asks[0][3]-=1000;
  await assert.rejects(submitTrade(call,cancel,signed),e=>e.mayHaveBeenSubmitted===false);
  s.asks[0][2]=93;
  await assert.rejects(submitTrade(call,bid,signed),e=>e.mayHaveBeenSubmitted===false);
  s.pos=false;
  await assert.rejects(reviewTrade(call,args),/NPoS/);
  s.pos=true;s.version=32;
  await assert.rejects(reviewTrade(call,args),/supported Silt runtime/);
  assert.deepEqual(s.sent,[]);
});


test("v22 paginates a deep book at one snapshot and can cancel a personal order off the first page",async()=>{
  const asks=Array.from({length:1250},(_,i)=>[i+1,account,i<80?50:51,1000]);
  const {call,s}=fixture({version:22,asks,bids:[]});
  const book=await market({at:hash(s.height),height:s.height,version:22,genesis:args.genesis,call},"GAMMA",account);
  assert.equal(book.counts.Sell,1250n);
  assert.equal(book.asks[0].quantity,16000n);
  assert.equal(s.pages.length,3);
  const nav=await turnOrderPage(book,"Sell",null,true);
  assert.equal(nav.page.rows[0].id,17n);
  assert.match(orderPageView(book,"Sell",nav).label,/17–32 of 1250/);
  assert.equal(await turnOrderPage(book,"Sell",nav,false),null);
  const own=await turnOrderPage(book,"Own",null,true);
  assert.equal(own.page.rows[0].id,17n);
  const cancel=await reviewTrade(call,{...args,operation:"cancelOrder",orderId:"1240"});
  assert.equal(cancel.orderId,"1240");
  assert(s.pages.some(p=>p.kind===98 && p.after===1239 && p.limit===1));
  s.asks=s.asks.filter(row=>row[0]!==1240);
  await assert.rejects(submitTrade(call,cancel,signed),e=>e.mayHaveBeenSubmitted===false);
  assert.equal(s.sent.length,0);
});

test("v22 exact buy follows cross-page FIFO, caps inspection including self orders, and checks the maker limit",async()=>{
  const asks=Array.from({length:1400},(_,i)=>[i+1,i<768?account:other,10,1000]);
  const {call,s}=fixture({version:22,bids:[],asks});
  const take=async n=>reviewTrade(call,{...args,quantityInput:(n/1e6).toFixed(6)});
  const quote=await take(256);
  assert.equal(quote.total,"2560");
  assert(s.pages.filter(p=>p.kind===97).every(p=>p.limit<=64));
  await assert.rejects(take(257),/1,024-order inspection limit/);
  s.asks=Array.from({length:1400},(_,i)=>[i+1,other,10,1000]);
  await assert.rejects(take(257),/256 makers/);
  s.asks=s.asks.slice(0,256);
  await assert.rejects(take(257),/not enough funded asks/);
  s.asks=Array.from({length:1025},(_,i)=>[i+1,i<1024?account:other,10,1000]);
  await assert.rejects(take(1),/1,024-order inspection limit/);
});

test("v22 rests an alpha-funded ask with more than 1,024 bids and rechecks an empty fee book",async()=>{
  const bids=Array.from({length:1100},(_,i)=>[i+1,other,90,2000000000]);
  const {call,s}=fixture({version:22,bids,asks:[],free:0});
  const ask={...args,operation:"ask",priceInput:"0.1",quantityInput:"1",feeChoice:{mode:"token",ticker:"GAMMA"}};
  const reviewed=await reviewTrade(call,ask);
  assert.equal(reviewed.feeQuote.tokensSold,"11112000");
  assert.equal(reviewed.feeQuote.nativeChange,"80");
  assert.equal(s.pages.length,3);
  s.bids=[];
  await assert.rejects(submitTrade(call,reviewed,signed),error=>error.mayHaveBeenSubmitted===false && /funded bids/.test(error.message));
  assert.equal(s.sent.length,0);
});

test("v22 stops browsing when two replies for a pinned page disagree",async()=>{
  const bids=Array.from({length:40},(_,i)=>[i+1,other,90,1000]);
  const {call,s}=fixture({version:22,bids,asks:[]});
  const book=await market({at:hash(s.height),height:s.height,version:22,genesis:args.genesis,call},"GAMMA",account);
  s.bids.pop();
  await assert.rejects(turnOrderPage(book,"Buy",null,true),/Inconsistent pinned order page/);
});

test("exact sell skips own bids and prices only the bid quantity left after the fee sale", async () => {
  const {call,s} = fixture({version:22, free:0, asks:[], bids:[
    [1,account,120,200000000], [2,other,90,11112000], [3,other,80,5000000],
  ], feeFills:[[2,90,11112000]]});
  const input = {...args, operation:"sell", quantityInput:"0.005", priceInput:"0.08", feeChoice:{mode:"token",ticker:"GAMMA"}};
  const review = await reviewTrade(call,input);
  assert.equal(review.request.price,"80");
  assert.equal(review.feeQuote.tokensSold,"11112000");
  assert.equal(review.total,"400000");
  await assert.rejects(reviewTrade(call,{...input,priceInput:"0.081"}),/below your minimum/);
  await assert.rejects(reviewTrade(call,{...input,quantityInput:"0.005001"}),/enough funded bids/);
  s.bids[2][2]=79;
  await assert.rejects(submitTrade(call,review,signed),e=>e.mayHaveBeenSubmitted===false);
  assert.deepEqual(s.sent,[]);
});

test("a wallet buy respects the imported maximum price even before confirmation", async () => {
  const {call} = fixture({version:22});
  await assert.rejects(reviewTrade(call,{...args,priceInput:"0.109"}),/exceed your maximum/);
  assert.equal((await reviewTrade(call,{...args,priceInput:"0.11"})).request.price,"110");
});
