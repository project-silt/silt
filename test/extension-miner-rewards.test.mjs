import test from "node:test";
import assert from "node:assert/strict";
import {minerRewards} from "../tools/browser-extension/miner-rewards.js";
import {Reader,tickerBytes,toHex} from "../tools/browser-extension/network.js";
import {decodeEpochReward,decodeSubnetRewards} from "../tools/browser-extension/miner-rewards.js";
import {mountMinerRewards} from "../tools/browser-extension/miner-ui.js";

test("expanding restores the selected miner subnet and starts the read at its saved page",()=> {
  const pageRequests = [], cursors = Array.from({length:37},(_,i)=>"CUR"+i);
  const view = mountMinerRewards({querySelector:()=>({addEventListener(){}})});
  view.restoreSelection("GAMMA",cursors);
  view.update({visible:true,profile:null,snap:null});
  const snap = {at:"head",version:14,pos:true,genesis:"network",call(method,api,payload) {
    pageRequests.push(payload);
    throw new Error("End of this read fixture");
  }};
  view.update({visible:true,profile:{account:"public"},snap});
  assert.equal(view.selectedAsset,"GAMMA");
  assert.deepEqual(view.pageCursors,cursors.slice(-32));
  assert.deepEqual(pageRequests,[toHex([4,1,...tickerBytes(cursors.at(-1)),32,0,0,0])]);
});

const miner = "01".repeat(32), owner = "02".repeat(32), other = "03".repeat(32);
const key = id => Array.from(Buffer.from(id,"hex"));
const le = (n,size) => Array.from({length:size},(_,i)=> Number(BigInt(n) >> BigInt(8*i) & 255n));
const u32 = n => le(n,4), u64 = n => le(n,8);
const hash = h => "0x"+h.toString(16).padStart(64,"0");
const config = [1,...u32(2),1,0,...u32(8),...u32(900000),255,127,255,255];
const vec = rows => [rows.length*4,...rows.flat()];
const option = bytes => bytes ? [1,...bytes] : [0];
function task(id,h,m,bounty,who=miner,accepted=true) {
  return [...u64(id),...u32(1),...key(who),0,accepted ? 0 : 1,...u32(h),...u64(m),...u64(bounty),...u64(m),...u64(0),...u64(0),...u64(0)];
}
function round(id,h,m) {
  return [...u64(id),...u32(1),0,...u32(h),0,...vec([[...key(other),...u64(2)],[...key(miner),...u64(m)]]),
    ...vec([[...key(miner),...u64(11)]]),...u64(3),...u64(m+16)];
}
function subnet({born=5,epoch=true,issued=0,taskData=null,roundData=null,active=null,openRound=null}={}) {
  return [...key(owner),...u32(born),...u64(1_000_000_000),...u64(1000),0,...u32(1),
    ...(epoch ? [3,...config] : [0]),...le(4100,2),...le(4100,2),...le(1800,2),0,
    ...u32(0),...u64(issued),...u64(0),...option(active),...option(taskData),...option(openRound),...option(roundData),...u64(0),...u64(0)];
}
function epoch(through,credit,burn=0) {
  return [1,0,...config,...u32(through),0,
    ...vec([[1,...key(miner),...u32(1),...u32(1),1,0,0]]),
    ...option(credit === null ? null : [...u32(through),...u64(100),...u64(100),...u64(10),
      ...vec([[...key(miner),...u64(credit),...u64(90-credit-burn)]])])];
}
function mock(end,atHeight) {
  const stateReads=[];
  return {at:hash(end),height:end,finalHeight:end,pos:true,provisional:false,version:11,stateReads,
    async call(method,...args) {
      if(method==="chain_getBlockHash") return hash(args[0]);
      assert.equal(method,"state_call"); assert.equal(args[0],"SiltApi_holder_query");
      const h = Number(BigInt(args[2])); assert.ok(h>=5 && h<=end);
      const state=atHeight(h), type=parseInt(args[1].slice(2,4),16);stateReads.push([type,h]);
      return type===3 ? toHex([3,...subnet(state)]) : toHex([16,...epoch(state.through,state.credit)]);
    }};
}

test("delayed epoch income uses actual settlement, excluding dividends and owner payments", async () => {
  const s=mock(40,h=>h<7?{through:5,credit:null}:h<12?{issued:100,through:7,credit:41}:
    h<39?{issued:200,through:9,credit:25}:{issued:300,through:11,credit:40});
  const r=await minerRewards(s,"GAMMA",miner);
  assert.deepEqual([r.start,r.end,r.amount,r.complete,r.isOwner],[9,40,65n,true,false]);
  assert.deepEqual(r.rows.map(x=>[x.height,x.id,x.amount]),[[39,11,40n],[12,9,25n]]);
  assert.equal((await minerRewards(s,"GAMMA",owner)).amount,0n);
  const early=await minerRewards(s,"GAMMA",miner,r.start-1);
  assert.deepEqual([early.start,early.end,early.amount],[5,8,41n]);
  assert.ok(early.isOwner===false && r.bounties===0n);
});

test("a burn epoch reports zero miner income and the next graded epoch pays the miner",async()=>{
  const s=mock(10,h=>h<6?{through:5,credit:null}:{issued:(h-5)*100,through:h,credit:25});
  s.version=15;
  const call=s.call;
  s.call=async(method,...args)=>{
    if(method==="state_getRuntimeVersion") {
      return {specName:"silt-sdk",specVersion:Number(BigInt(args[0]))<9?14:15};
    }
    if(method==="state_call") {
      const height=Number(BigInt(args[2])), q=parseInt(args[1].slice(2,4),16);
      if(q===15 && height===9) return toHex([16,...epoch(9,0,41)]);
      if(q===21) {
        assert.ok(height>=9);
        const issued=(height-5)*100;
        return toHex([22,...u64(issued),...u64(41),...u64(issued-41),...u64(height===9?41:0)]);
      }
    }
    return call(method,...args);
  };
  const result=await minerRewards(s,"VECTOR",miner);
  assert.equal(result.complete,true);
  assert.deepEqual(result.rows.map(r=>[r.height,r.amount]),[[10,25n],[8,25n],[7,25n],[6,25n]]);
  assert.throws(()=>decodeEpochReward(new Reader(toHex(epoch(9,0,41))),miner,40n),/invalid subnet reward/);
});
test("records from direct tasks and parallel rounds keep accepted work bounties separate", async () => {
  const s=mock(14,h=>({epoch:false,...(h<6?{}:h<8?{taskData:task(1,6,50,11),issued:50}:
    h<10?{taskData:task(2,8,0,7),issued:50}:
    {taskData:task(3,10,0,21,miner,false),issued:h<14?50:72,roundData:h<14?null:round(4,14,6)})}));
  const r=await minerRewards(s,"GAMMA",miner);
  assert.equal(r.amount,56n); assert.equal(r.bounties,18n); assert.ok(r.complete);
  assert.deepEqual(r.rows.map(x=>[x.kind,x.height]),[["Round",14],["Task",8],["Task",6]]);
  const o=await minerRewards(s,"GAMMA",owner);assert.ok(o.isOwner);assert.equal(o.amount,0n);
});
test("a catch-up block can overwrite epoch receipts; report a lower bound", async () => {
  const s=mock(14,h=>h<14?{through:5,credit:null}:{issued:200,through:9,credit:41});
  const r=await minerRewards(s,"GAMMA",miner);
  assert.equal(r.amount,41n); assert.equal(r.complete,false);
});
test("supports empty periods efficiently and propagates unavailable historical state", async () => {
  const s=mock(440,h=>({through:5,credit:null})); s.version=14;
  assert.equal((await minerRewards(s,"GAMMA",miner)).amount,0n);
  assert.ok(s.stateReads.length<=2);
  const read=s.call;
  s.call=async(m,...a)=>{ if(m==="state_call" && a[2]===hash(408))throw new Error("State discarded");return read(m,...a); };
  await assert.rejects(minerRewards(s,"GAMMA",miner),/discarded/);
  await assert.rejects(minerRewards({...s,provisional:true},"GAMMA",miner),/finalized/);
});
test("decodes an active task and parallel round without including pending assignments in income", ()=>{
  const dot=[0,4,...u32(2),4,...u32(3)], integer=[0,...le(5,16)];
  const active=[...u64(1),...u32(1),...key(miner),...u32(30),...dot,...u64(42),...u64(0),...u64(0),...option(integer),0];
  const openRound=[...u64(2),...u32(1),4,42,...u32(31),...u32(41),...vec([[...key(miner),...dot]]),
    ...vec([[...option(integer)]]),...vec([u64(9)]),...vec([[...key(other),1]])];
  const r=decodeSubnetRewards(new Reader(toHex(subnet({epoch:false,active,openRound}))),miner);
  assert.equal(r.issued,0n); assert.ok(!r.task && !r.round);
  assert.throws(()=>decodeEpochReward(new Reader(toHex([...epoch(2,40),0])),miner),/trailing/);
});

test("spendable supply excludes stake, ask escrow, services and both funded task amounts", async()=>{
  const {marketSupply}=await import("../tools/browser-extension/markets-panel.js");
  const active=[...u64(1),...u32(1),...key(miner),...u32(30),0,0,0,...u64(12),...u64(3),...u64(6),0,0];
  const net=subnet({epoch:false,issued:150,active});
  net.splice(-16,16,...u64(22),...u64(10));
  let stake=60, burn=12, circulating=138;
  const snap={at:hash(9),call:async(method,api,payload,at)=>{
    assert.equal(method,"state_call");assert.equal(api,"SiltApi_holder_query");assert.equal(at,snap.at);
    if (payload.startsWith("0x15")) return toHex([22,...u64(150),...u64(burn),...u64(circulating),...u64(burn)]);
    return payload.startsWith("0x03")?toHex([3,...net]):toHex([20,...u64(stake),...u64(500)]);
  }};
  assert.deepEqual(await marketSupply(snap,"GAMMA"),{issued:150n,burned:0n,circulating:150n,free:40n,staked:60n,asks:22n,reserved:28n});
  snap.version=15;
  assert.deepEqual(await marketSupply(snap,"GAMMA"),{issued:150n,burned:12n,circulating:138n,free:28n,staked:60n,asks:22n,reserved:28n});
  circulating=139;
  await assert.rejects(marketSupply(snap,"GAMMA"),/Inconsistent subnet/);
  circulating=138;
  stake=120;
  await assert.rejects(marketSupply(snap,"GAMMA"),/Custody exceeds issuance/);
});

test("a high UID survives SCALE vector and payout decoding across the v16 boundary", () => {
  const count = 512, compact = n => [(n << 2 | 1) & 255, n >> 6];
  const slots = [...Array(count - 1).fill(0),1,...key(miner),...u32(1),...u32(1),1,
    4,...le(511,2),...le(65535,2),0];
  const binary = [1,0,...config,...u32(9),0,...compact(count),...slots,1,
    ...u32(9),...u64(100),...u64(100),...u64(10),4,...key(miner),...u64(70),...u64(20)];
  assert.equal(decodeEpochReward(new Reader(toHex(binary)), miner, 0n, 17).amount,70n);
  assert.throws(() => decodeEpochReward(new Reader(toHex(binary)), miner, 0n, 16),/length/);
});

test("v17 miner history reads a small coldkey receipt and excludes dividends", async () => {
  const s = mock(6,h=>h===6?{issued:100,through:6,credit:41}:{through:5,credit:null});
  s.version = 17;
  const previous = s.call;
  s.call = async(method,...args) => {
    if (method === "state_getRuntimeVersion") return {specName:"silt-sdk",specVersion:17};
    if (method === "state_call") {
      const tag = parseInt(args[1].slice(2,4),16);
      if (tag === 29) {
        assert.equal(args[1],toHex([29,...tickerBytes("GAMMA"),...key(owner)]));
        const present = args[2] === hash(6);
        return toHex([30,...option(present ? [...u32(6),...u64(100),...u64(100),
          ...u64(10),...u64(0),...u64(90),...u64(41)] : null)]);
      }
      assert.equal(tag,3);
    }
    return previous(method,...args);
  };
  const history = await minerRewards(s,"GAMMA",owner);
  assert.deepEqual([history.amount,history.complete,history.rows[0].height],[41n,true,6]);
});

test("v16 resolves operator income at settlement and flags unidentified older payouts", async () => {
  const s = mock(6,h=>h===6?{issued:100,through:6,credit:41}:{through:5,credit:null});
  s.version = 16;
  const previous = s.call;
  let known = true;
  s.call = async(method,...args) => {
    if (method === "state_getRuntimeVersion") return {specName:"silt-sdk",specVersion:16};
    if (method === "state_call") {
      const tag = parseInt(args[1].slice(2,4),16);
      if (tag === 21) return toHex([22,...u64(100),...u64(0),...u64(100),...u64(0)]);
      if (tag === 24) return toHex([25,1,...vec(known ? [[...le(1,2),...key(miner),...u64(0),0,0,
        ...key(other),...key(owner),0,0]] : [])]);
    }
    return previous(method,...args);
  };
  assert.deepEqual((await minerRewards(s,"GAMMA",owner)).amount,41n);
  assert.deepEqual((await minerRewards(s,"GAMMA",other)).amount,0n);
  known = false;
  const incomplete = await minerRewards(s,"GAMMA",owner);
  assert.deepEqual([incomplete.amount,incomplete.unattributed,incomplete.complete],[0n,41n,false]);
});
