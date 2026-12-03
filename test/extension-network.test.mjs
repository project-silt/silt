import test from "node:test";
import assert from "node:assert/strict";
import {accounts, endpointConfig, formatUnits, fromHex, market, Reader, rpc, snapshot, subnetPage, supportsRuntime, supportsSpec, tickerBytes, toHex} from "../tools/browser-extension/network.js";
import {buyTerms} from "../tools/browser-extension/plan-input.js";

const account = "ab".repeat(32);
const hash = height => "0x" + height.toString(16).padStart(64,"0");
const little = (n,width = 8) => Array.from({length:width},(_,i) => Number(BigInt(n) >> BigInt(i*8) & 255n));
const zeros = n => Array(n).fill(0);
const wire = (...fields) => toHex(fields.flat());
const node = {endpoint:"http://127.0.0.1:9944/",genesis:hash(0)};
const snap = (finalHeight,bestHeight,transition) => (endpoint,method,...params) => {
  assert.equal(endpoint,node.endpoint);
  switch (method) {
    case "chain_getBlockHash": return params.length ? hash(params[0]) : hash(bestHeight);
    case "system_chain": return "Silt Test";
    case "state_getRuntimeVersion": return {specName:"silt-sdk",specVersion:11};
    case "chain_getFinalizedHead": return hash(finalHeight);
    case "chain_getHeader": return {number:"0x"+Number(BigInt(params[0])).toString(16)};
    case "state_call": assert.equal(params[0],"SiltApi_consensus_state");
      return wire(0,0,BigInt(params[2]) >= BigInt(transition) ? 1 : 0);
    default: assert.fail(method);
  }
};

test("wallet recognizes the equal-vote and key-migration runtimes", () => {
  for (const version of [29, 30, 31, 32, 33]) assert.equal(supportsRuntime(version), true);
  for (const [specName,specVersion,supported] of [
    ["silt-pq",32,true],["silt-sdk",31,true],["silt-sdk",32,false],["silt-pq",31,false],["silt-pq",33,true],["silt-sdk",33,false],["silt-pq",34,false]
  ]) assert.equal(supportsSpec({specName,specVersion}),supported);
  for (const version of [34, "31", 30.5]) assert.equal(supportsRuntime(version), false);
});

test("only local endpoints permit first-use genesis pinning and HTTP", () => {
  assert.equal(endpointConfig("http://localhost:9944").loopback,true);
  assert.equal(endpointConfig("https://rpc.example.net",hash(3)).genesis, hash(3));
  for (const url of ["http://rpc.example.net","https://rpc.example.net","https://localhost?token=x",
    "https://alice@localhost","file:///tmp/wallet","https://rpc.example.net#pass"]) assert.throws(() => endpointConfig(url));
  assert.throws(() => endpointConfig("http://localhost","not-a-genesis"));
});

test("before handoff show best work provisionally, then wait for finalized PoS", async () => {
  let s = await snapshot(node,snap(5,23,33));
  assert.equal(s.height,23); assert.equal(s.at,hash(23)); assert.equal(s.provisional,true); assert.equal(s.pos,false);
  s = await snapshot(node,snap(32,34,33));
  assert.equal(s.height,32); assert.equal(s.provisional,false); assert.equal(s.pos,false);
  s = await snapshot(node,snap(33,36,33));
  assert.equal(s.height,33); assert.equal(s.pos,true); assert.equal(s.provisional,false);
  await assert.rejects(snapshot({...node,genesis:hash(4)},snap(1,3,33)),/mismatch/);
  await assert.rejects(snapshot({...node,genesis:""},snap(1,3,33)),/pin/);
});

test("order levels aggregate funded sizes and quote one whole alpha at exact fixed-point prices",async () => {
  const id = [...fromHex("0x" + account)], at = hash(19), lot = 1000;
  const order = (n,price,qty) => [...little(n),...id,...little(price),...little(qty)];
  const bidOrders = [[1,22,2000],[2,30,4000],[3,22,1000]].flatMap(a => order(...a));
  const askOrders = [[4,34,7000],[5,32,3000]].flatMap(a => order(...a));
  const s = {at,call:(method,api,request,block) => {
    assert.equal(method,"state_call"); assert.equal(api,"SiltApi_holder_query"); assert.equal(block,at);
    switch (request) {
      case wire(3,tickerBytes("VEC")): return wire(3,zeros(44),little(lot));
      case wire(2,tickerBytes("VEC"),id): return wire(2,little(9_007_199_254_740_993n),1);
      case wire(6,tickerBytes("VEC")): return wire(6,little(5),3*4,bidOrders,2*4,askOrders);
      default: assert.fail(request);
    }
  }};
  const m = await market(s,"VEC",account);
  assert.equal(formatUnits(m.balance),"9,007,199.254740993");
  assert.deepEqual(m.bids,[{price:30_000_000n,quantity:4000n},{price:22_000_000n,quantity:3000n}]);
  assert.deepEqual(m.asks,[{price:32_000_000n,quantity:3000n},{price:34_000_000n,quantity:7000n}]);
  assert.equal(formatUnits(m.bids[0].price),"0.03");
});

test("market paging follows the last StorageMap cursor after sorting display names",async () => {
  const at = hash(31), tickers = ["VEC","LAB","SCI"], seen = [];
  const s = {at,call:(m,api,payload,block) => {
    assert.equal(block,at); seen.push(payload);
    return seen.length === 1 ? wire(4,12,tickers.flatMap(tickerBytes),1,tickerBytes("SCI")) : wire(4,0,0);
  }};
  const first = await subnetPage(s);
  assert.deepEqual(first,{tickers:["LAB","SCI","VEC"],next:"SCI"});
  assert.deepEqual(await subnetPage(s,first.next),{tickers:[],next:null});
  assert.deepEqual(seen,[wire(4,0,little(32,4)),wire(4,1,tickerBytes("SCI"),little(32,4))]);
});

test("spendable, staked and mining balances query the same selected block; bounded maturity scan is explicit",async () => {
  const s = {at:hash(9),height:9,terminal:null};
  const requestHeights = [];
  s.call = (method,...args) => {
    assert.equal(args.at(-1),s.at);
    if (method === "state_getStorage") return wire(zeros(26),little(150000000),little(12,4));
    const request = fromHex(args[1]);
    if (request[0] === 1) return wire(1,little(101),little(3),little(80),1,little(9),4,zeros(32),8,little(15,4),little(2),little(17,4),little(6),zeros(32),0,little(1),0);
    const unlock = Number(new Reader(toHex(request.slice(1))).int(4)); requestHeights.push(unlock);
    assert.equal(request[0],12);
    return unlock === 12 ? wire(12,1,[...fromHex("0x"+account)],little(250_000_000)) : wire(12,0);
  };
  const balances = await accounts(s,account);
  assert.deepEqual(balances,{free:101n,nonce:3n,bonded:80n,nominated:9n,unlocking:8n,immature:250_000_000n,through:17,complete:false});
  assert.deepEqual(requestHeights,[10,11,12,13,14,15,16,17]);
  s.height = 32; s.terminal = 16; requestHeights.length = 0;
  const post = await accounts(s,account); assert.equal(post.complete,true); assert.equal(post.immature,0n); assert.equal(requestHeights.length,0);
});

test("price controls use basis points, grains and market lot precision without rounding up",() => {
  assert.deepEqual(buyTerms("10.01","0.8","0.250000001","1000"),
    {bps:1001,maxPrice:"800",maxSpend:"250000001",perWhole:"800000000"});
  assert.equal(buyTerms("0.01","0.000000001","0.000000001","1000000000").maxPrice,"1");
  assert.equal(buyTerms("100","9007199.254740993","18446744073.709551615","1000000000").maxPrice,"9007199254740993");
  for (const terms of [["100.01","1","1",1],["0","1","1",1],["1","0.000000001","1",1],
    ["1","1","18446744073.709551616",1],["1","1.0000000001","1",1],["1e1","1","1",1],["1","1","1",0],["1","1","1",7]]) assert.throws(() => buyTerms(...terms));
});

test("SCALE readers reject invalid flags, lengths and trailing data",() => {
  assert.throws(() => new Reader("0x02").flag(),/flag/);
  assert.throws(() => new Reader("0x0100").count(16),/length/);
  assert.throws(() => new Reader("0x04").u64(),/truncated/);
  assert.throws(() => new Reader("0x04").done(),/trailing/);
  assert.throws(() => tickerBytes("SILT"),/ticker/);
});

test("a late receipt or stale dismissal for A preserves the pending B in another window", async () => {
  const {finishTracking} = await import("../tools/browser-extension/tracking.js");
  const [pk,rk] = ["pending:genesis:account","receipt:genesis:account"];
  const A = {tx_id:"a",extrinsic:"0x01"}, B = {tx_id:"b",extrinsic:"0x02"};
  const values = {[pk]:B,[rk]:{height:2}};
  let locked = false;
  const locks = {async request(key,run) {
    assert.equal(key,pk); assert.ok(!locked); locked = true;
    try { return await run(); } finally { locked = false; }
  }};
  const db = {
    async get() { assert.ok(locked); return {...values}; },
    async set(patch) { assert.ok(locked); Object.assign(values,patch); },
    async remove(key) { assert.ok(locked); delete values[key]; }
  };
  for (const stale of [A,{...B,extrinsic:"0x03"}]) {
    for (const verified of [{height:10},null]) {
      const result = await finishTracking(db,locks,pk,rk,stale,verified);
      assert.deepEqual(result,{matched:false,pending:B,receipt:{height:2}});
      assert.deepEqual(values,{[pk]:B,[rk]:{height:2}});
    }
  }
  const receipt = {height:18,fee:"11",error:null};
  assert.deepEqual(await finishTracking(db,locks,pk,rk,B,receipt),{matched:true,pending:null,receipt});
  assert.deepEqual(values,{[rk]:receipt});
});

test("only a definite pool payment rejection releases the wallet submission lock immediately", async t => {
  const payment = {code:1010,message:"Invalid Transaction",data:"Inability to pay some fees (e.g. account balance too low)"};
  const mock = t.mock.method(globalThis,"fetch");
  const submit = () => rpc(node.endpoint,"author_submitExtrinsic","0x01");
  const response = (error,extra={}) => mock.mock.mockImplementation(async () => Response.json({jsonrpc:"2.0",id:1,error,...extra}));
  response(payment);
  await assert.rejects(submit,e => e.mayHaveBeenSubmitted === false && /before admission/.test(e.message));
  for (const error of [{...payment,data:"Transaction is outdated"}, {code:1013,message:"Transaction Already Imported"},
    {code:1011,message:"Unknown Transaction Validity"},{code:-32603,message:"Internal error"}]) {
    response(error);
    await assert.rejects(submit,e => e.mayHaveBeenSubmitted !== false);
  }
  response(payment,{result:"0x01"});
  await assert.rejects(submit,e => e.mayHaveBeenSubmitted !== false);
  response(payment,{id:2});
  await assert.rejects(submit,e => e.mayHaveBeenSubmitted !== false);
  mock.mock.mockImplementation(async () => { throw new TypeError("Network timeout"); });
  await assert.rejects(submit,e => e.mayHaveBeenSubmitted !== false);
});

test("market depth totals funded SILT at each bid price, alpha on asks and no spread on a one-sided book", async () => {
  const {bookStats}=await import("../tools/browser-extension/markets-panel.js");
  const book={bids:[{price:90_000_000n,quantity:1_000_000_000n},{price:80_000_000n,quantity:2_000_000_000n}],
    asks:[{price:100_000_000n,quantity:750_000_000n},{price:110_000_000n,quantity:1_000_000_000n}]};
  assert.deepEqual(bookStats(book),{spread:10_000_000n,bidFunds:250_000_000n,askSize:1_750_000_000n});
  assert.deepEqual(bookStats({bids:[],asks:book.asks}),{spread:null,bidFunds:0n,askSize:1_750_000_000n});
});
