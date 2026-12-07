import assert from "node:assert/strict";
import test from "node:test";
import {readStake, reviewStake, submitStake} from "../tools/browser-extension/staking-rpc.js";
import {nativeExit} from "../tools/browser-extension/staking-ui.js";

const who = "33".repeat(32), val = "11".repeat(32), another = "22".repeat(32);
const id = hex => [...Buffer.from(hex,"hex")];
const hash = n => "0x"+n.toString(16).padStart(64,"0");
const le = (n,len=8) => Array.from({length:len},(_,i)=>Number((BigInt(n)>>BigInt(i*8))&255n));
const wire = (...parts) => "0x"+Buffer.from(parts.flat(Infinity)).toString("hex");
const opts = {genesis:hash(0),account:who,ticker:"SILT",validator:val,amountInput:"0.02"};
function fixture() {
  const state={height:40,nonce:3,fee:1000000,free:50000000,alpha:60000000,nomination:10000000,
    targets:[val],active:25000000,bond:0,minimum:150000000,queue:[[39,20000000],[42,3000000]],
    take:1000,epochTake:800,position:20000000,shares:40000000,signed:[]};
  const call=async(method,...args)=>{
    if(method==="chain_getBlockHash")return hash(args[0]);
    if(method==="chain_getFinalizedHead")return hash(state.height);
    if(method==="chain_getHeader")return {number:"0x"+state.height.toString(16)};
    if(method==="state_getRuntimeVersion")return {specName:state.version>=32?"silt-pq":"silt-sdk",specVersion:state.version ?? 14,transactionVersion:1};
    if(method==="author_submitExtrinsic") { state.signed.push(args[0]); return hash(4); }
    if(method==="state_getStorage") {
      if(args[0]==="0x0934b225d29c10c315cd2a2b1fea992b9a6912ecfeb5c6102fecac8201de0a8f")
        return wire(le(0,26),le(state.minimum),le(1,4));
      return wire(4,id(state.selfElected ? who : val),8,id(val),le(20000000),id(who),le(state.active));
    }
    assert.equal(method,"state_call"); assert.equal(args[2],hash(state.height));
    if(args[0]==="SiltStakeExitApi_active")return state.exitMode;
    if(args[0]==="SiltApi_consensus_state")return wire(0,0,1);
    const data=Buffer.from(args[1].slice(2),"hex"), kind=data[0];
    if(kind===101)return wire(101,state.payee ?? 0);
    if(kind===0)return wire(0,le(0,56),0,le(state.fee));
    if(kind===1){
      const self=data.subarray(1).toString("hex")===who;
      return self ? wire(1,le(state.free),le(state.nonce),le(state.bond),1,le(state.nomination),4*state.targets.length,state.targets.map(id),
        state.queue.length*4,state.queue.map(([h,n])=>[le(h,4),le(n)]),id(who),0,le(state.active),0)
        :wire(1,le(18000000),le(0),le(20000000),0,0,id(val),0,le(20000000),0);
    }
    if(kind===2)return wire(2,le(state.alpha),0);
    if(kind===7){
      if (state.emptyBook) return wire(13,24*4,[...Buffer.from("insufficient funded bids")]);
      return wire(7,20,[...Buffer.from("GAMMA")],le(1000),le(state.fee),le(10000000),le(1000000),le(0),4,le(3),le(100),le(10000000));
    }
    if(kind===13)return wire(14,4,id(val),le(state.take,2),le(10,4),le(80000000),le(state.shares,16),le(500000),
      0,le(11796,2),1,le(38,4),4,1,le(state.epochTake,2));
    assert.equal(kind,14);
    return wire(15,le(state.position),le(10000000,16),le(19000000,16),le(0,16),le(1000000,16),le(state.position-2));
  };
  return {state,call,snapshot:()=>({call,at:hash(state.height),height:state.height,version:state.version ?? 14,pos:true,provisional:false})};
}
test("activated exits reconcile frozen voting exposure and release the full older queue",async()=>{
  const {state,call,snapshot}=fixture();
  state.version=29;
  state.exitMode="0x00";
  const previous=await readStake(snapshot(),who);
  assert.equal(previous.withdrawable,"8000000");
  assert.equal(previous.unbondDelay,32);
  const oldReview=await reviewStake(call,{...opts,operation:"unbond",amountInput:"0.01"});
  state.exitMode="0x01";
  const active=await readStake(snapshot(),who);
  assert.equal(active.withdrawable,"23000000");
  assert.equal(active.unbondDelay,0);
  assert.equal(nativeExit(active).held,0n);
  await assert.rejects(submitStake(call,oldReview,{account:who}),/Review the transaction again/);
  state.queue=[];
  state.active=25000000;
  // The earlier election legitimately contains more backing than is currently locked.
  const exit=await reviewStake(call,{...opts,operation:"unbond",amountInput:"0.01"});
  assert.equal(exit.instantExit,true);
  assert.equal(exit.request.amount,"10000000");
  state.exitMode="0xff";
  await assert.rejects(readStake(snapshot(),who),/unstaking rules/);
  assert.deepEqual(state.signed,[]);
});

test("native nominations distinguish measured active exposure, queue maturity and protected principal",async()=>{
  const {call,state,snapshot}=fixture();
  const s=await readStake(snapshot(),who);
  assert.equal(s.active,"25000000");assert.equal(s.withdrawable,"8000000");assert.equal(s.validators[0].allocation,s.active);
  assert.equal(s.unbondDelay,32);
  assert.deepEqual((await reviewStake(call,{...opts,operation:"nominate"})).request,
    {operation:"nominate",genesis:opts.genesis,nonce:"3",amount:"20000000",validator:val});
  await assert.rejects(reviewStake(call,{...opts,operation:"unbond"}),/exceeds your nominated/);
  assert.equal((await reviewStake(call,{...opts,operation:"withdraw"})).amount,"8000000");
  state.targets=[val,another];
  await assert.rejects(reviewStake(call,{...opts,operation:"nominate"}),/different nomination targets/);
  await assert.rejects(readStake({...snapshot(),provisional:true},who),/finalized/);
});
test("validator self-bond unstake separates principal sources and rechecks the reviewed election impact",async()=>{
  const {state,snapshot,call}=fixture();
  Object.assign(state,{bond:200000000,selfElected:true,queue:[]});
  const options={genesis:opts.genesis,account:who,ticker:"SILT",operation:"unbondSelf",amountInput:"0.05"};
  const partial=await reviewStake(call,options);
  assert.deepEqual(partial.selfExit,{minimum:"150000000",remaining:"150000000",elected:true,sole:true});
  assert.deepEqual(partial.request,{genesis:opts.genesis,nonce:"3",operation:"unbondSelf",amount:"50000000"});
  const funded=await reviewStake(call,{...options,feeChoice:{mode:"token",ticker:"GAMMA"}});
  assert.equal(funded.feeQuote.source,"token"); assert.equal(funded.request.fee.ticker,"GAMMA");
  assert.equal(nativeExit(await readStake(snapshot(),who)).step,"request");
  await assert.rejects(reviewStake(call,{...options,operation:"unbond"}),/exceeds your nominated/);
  await assert.rejects(reviewStake(call,{...options,amountInput:"0.050000001"}),/at least 0.15/);
  await assert.rejects(reviewStake(call,{...options,amountInput:"0.200000001"}),/exceeds your validator self-bond/);
  assert.equal((await reviewStake(call,{...options,amountInput:"0.2"})).selfExit.remaining,"0");
  state.selfElected=false;
  await assert.rejects(submitStake(call,partial,{account:who,extrinsic:"0x04",extrinsic_hash:hash(4)}),/changed/);
  assert.equal(state.signed.length,0);
  state.nomination=0; state.bond=150000000;
  assert.equal(nativeExit(await readStake(snapshot(),who)).step,"request");
  assert.equal((await reviewStake(call,{...options,amountInput:"0.15"})).selfExit.elected,false);
});
test("one SILT unstake view follows finalized maturity, election release and additional requests",async()=>{
  const {state,snapshot} = fixture();
  const view = async additional => nativeExit(await readStake(snapshot(),who),additional);
  state.height = 38;
  assert.deepEqual(await view(false),{step:"wait",canRequest:true,hasQueue:true,ready:0n,held:0n,nextHeight:39});
  assert.equal((await view(true)).step,"request");
  state.height = 40;
  state.active = 33000000;
  assert.deepEqual(await view(false),{step:"wait",canRequest:true,hasQueue:true,ready:0n,held:20000000n,nextHeight:42});
  state.active = 25000000;
  assert.deepEqual(await view(false),{step:"collect",canRequest:true,hasQueue:true,ready:8000000n,held:12000000n,nextHeight:42});
  state.height = 42;
  state.active = 10000000;
  assert.deepEqual(await view(false),{step:"collect",canRequest:true,hasQueue:true,ready:23000000n,held:0n,nextHeight:null});
  const position = {height:42,nominated:"5",withdrawable:"0",unlocking:[]};
  assert.equal(nativeExit(position).step,"request");
  assert.equal(nativeExit({...position,nominated:"0"}).step,"empty");
  const full = {...position,unlocking:Array.from({length:64},(_,i)=>({height:43+i,amount:"1"}))};
  assert.equal(nativeExit(full,true).step,"wait");
  assert.equal(nativeExit(full,true).canRequest,false);
});

test("zero SILT alpha deposit reserves the fee slice and preserves reviewed limits through preflight",async()=>{
  const {state,call}=fixture();
  state.free=0;state.alpha=30000000;
  const args={...opts,ticker:"GAMMA",operation:"delegate",feeChoice:{mode:"auto",ticker:"GAMMA"}};
  const r=await reviewStake(call,args);
  assert.equal(r.feeQuote.source,"token");
  assert.equal(r.request.fee.maxTokens,"10000000");
  assert.equal(r.request.amount,"20000000");
  state.alpha--;
  await assert.rejects(submitStake(call,r,{account:who}),e=>e.mayHaveBeenSubmitted===false && /free alpha balance/.test(e.message));
  state.emptyBook=true;
  await assert.rejects(reviewStake(call,args),/funded bids/);
  assert.deepEqual(state.signed,[]);
});

test("stake-only fee sales redeem the correct gross alpha when the request is for a net partial or all shares",async()=>{
  const {state,call}=fixture();
  state.free=0;state.alpha=0;
  const args={...opts,ticker:"GAMMA",operation:"undelegate",feeChoice:{mode:"auto",ticker:"GAMMA"}};
  const partial=await reviewStake(call,{...args,amountInput:"0.005"});
  assert.equal(partial.feeQuote.source,"withdrawal");
  assert.equal(partial.request.fee.validator,val);
  assert.equal(partial.request.amount,"5000000");
  await assert.rejects(reviewStake(call,{...args,amountInput:"0.009999999"}),/smaller partial/);
  const full=await reviewStake(call,{...args,amountInput:"all"});
  assert.equal(full.amount,"20000000");assert.equal(full.request.amount,null);
  // Rechecking a withdrawal cannot silently switch to selling the user's liquid tokens.
  state.free=1000000;state.alpha=100000000;
  const signed={account:who,extrinsic:"0x1234",extrinsic_hash:hash(4)};
  assert.equal(await submitStake(call,full,signed),hash(4));
  assert.equal((await reviewStake(call,full)).feeQuote.source,"withdrawal");
  await assert.rejects(reviewStake(call,{...args,operation:"delegate",feeChoice:{mode:"withdrawal",ticker:"GAMMA"}}),/selected validator/);
  await assert.rejects(reviewStake(call,{...opts,operation:"nominate",feeChoice:{mode:"token",ticker:"GAMMA"}}),/requires a SILT fee/);
});
test("subnet staking shows published and earning-window commissions, validates partial withdrawals",async()=>{
  const {call,state,snapshot}=fixture();
  const alpha={...opts,ticker:"GAMMA"};
  const s=await readStake(snapshot(),who,"GAMMA");
  const [v]=s.validators;
  assert.deepEqual([s.free,v.backing,v.allocation,v.earnings,v.commission,v.currentCommission],["60000000","80000000","20000000","1000000",1000,800]);
  const r=await reviewStake(call,{...alpha,operation:"delegate"});
  const signed={account:who,extrinsic:"0x1234",extrinsic_hash:hash(4)};
  state.take=1001; await assert.rejects(submitStake(call,r,signed),e=>e.mayHaveBeenSubmitted===false);
  assert.deepEqual(state.signed,[]);
  state.take=1000; assert.equal(await submitStake(call,r,signed),hash(4));
  const exit=await reviewStake(call,{...alpha,operation:"undelegate",amountInput:"all"});
  assert.equal(exit.request.amount,null);assert.equal(exit.amount,v.allocation);assert.ok(exit.all);
  await assert.rejects(reviewStake(call,{...alpha,operation:"undelegate",amountInput:"0.019999999"}),/smaller partial/);
  assert.equal((await reviewStake(call,{...alpha,operation:"undelegate",amountInput:"0.019999998"})).request.amount,"19999998");
  await assert.rejects(reviewStake(call,{...alpha,operation:"delegate",amountInput:"0.000000001"}),/too small/);
  await assert.rejects(reviewStake(call,{...alpha,operation:"delegate",amountInput:"0.07"}),/exceeds.*alpha/);
  state.free=999999;await assert.rejects(reviewStake(call,{...alpha,operation:"delegate"}),/network fee/);
  state.shares=0;await assert.rejects(readStake(snapshot(),who,"GAMMA"),/share ledger/);
});

test("reward destinations are version-gated, checked against the ledger and bound to one staking approval", async () => {
  const {state,call,snapshot}=fixture();
  Object.assign(state,{version:33,exitMode:"0x01"});
  assert.equal((await readStake(snapshot(),who)).canChoosePayee,false);
  await assert.rejects(reviewStake(call,{...opts,operation:"nominate",destination:"Staked"}),/does not support/);
  state.version=34;
  const plan=await reviewStake(call,{...opts,operation:"nominate",destination:"Staked"});
  assert.deepEqual(plan.request,{genesis:opts.genesis,nonce:"3",operation:"nominate",validator:val,amount:"20000000",destination:"Staked"});
  const changed=await reviewStake(call,{...opts,operation:"setPayee",destination:"Staked"});
  assert.deepEqual(changed.request,{genesis:opts.genesis,nonce:"3",operation:"setPayee",destination:"Staked"});
  state.payee=1;
  await assert.rejects(submitStake(call,changed,{account:who}),/already selected/);
  const cash=await reviewStake(call,{...opts,operation:"setPayee",destination:"Free"});
  assert.equal(cash.previousDestination,"Staked");
  state.payee=2;
  await assert.rejects(readStake(snapshot(),who));
  assert.deepEqual(state.signed,[]);
});
