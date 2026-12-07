import test from 'node:test';
import assert from 'node:assert/strict';
import {quoteBookFee} from '../tools/browser-extension/fee-rpc.js';

const account = '9d'.repeat(32), at = '0x'+'9a'.repeat(32);
const u64 = n => { const bytes = Buffer.alloc(8); bytes.writeBigUInt64LE(BigInt(n)); return [...bytes]; };
const text = s => [s.length*4,...Buffer.from(s)];
const encoded = bytes => '0x'+Buffer.from(bytes).toString('hex');

function state({height=40, floor=1, error, lot=1000, sold=17000, proceeds=105, change=5,
  fills=[[3,7,3000],[5,6,14000]], responseTicker='GAMMA', nativeFee=100} = {}) {
  return {height,at,async call(method,api,payload,block) {
    assert.deepEqual([method,api,payload,block],['state_call','SiltApi_holder_query',
      encoded([7,...text('GAMMA'),...Buffer.from(account,'hex'),...u64(floor)]),at]);
    if (error) return encoded([13,...text(error)]);
    return encoded([7,...text(responseTicker),...u64(lot),...u64(nativeFee),...u64(sold),...u64(proceeds),...u64(change),
      fills.length*4,...fills.flatMap(row=>row.flatMap(u64))]);
  }};
}

test('book fee uses the smallest whole lots, carries change, and signs all limits',async () => {
  const q=await quoteBookFee(state(),account,'GAMMA',100n);
  assert.deepEqual(q,{ticker:'GAMMA',lotSize:'1000',nativeFee:'100',tokensSold:'17000',nativeProceeds:'105',nativeChange:'5',
    firstFill:{id:'3',price:'7',quantity:'3000'}, limits:{ticker:'GAMMA',minPrice:'6',maxTokens:'17000',maxChange:'5',validUntil:72}});
  const fresh=await quoteBookFee(state({floor:6,height:71,sold:10000,proceeds:100,change:0,fills:[[1,10,10000]]}),
    account,'GAMMA',100n,q.limits);
  assert.deepEqual(fresh.limits,q.limits);
  assert.equal(fresh.tokensSold,'10000');
  await assert.rejects(quoteBookFee(state({height:72}),account,'GAMMA',100n,q.limits),/expired/);
  await assert.rejects(quoteBookFee(state({floor:6,sold:17000,proceeds:102,change:2,fills:[[1,6,17000]]}),account,'GAMMA',100n,
    {...q.limits,maxTokens:'16000'}),/reviewed fee limits/);
  await assert.rejects(quoteBookFee(state({floor:6,sold:6000,proceeds:108,change:8,fills:[[1,18,6000]]}),
    account,'GAMMA',100n,q.limits),/reviewed fee limits/);
});

test('empty bid book and inconsistent or non-minimal quotes fail closed',async () => {
  await assert.rejects(quoteBookFee(state({error:'insufficient funded bids'}),account,'GAMMA','100'),/not enough funded bids/);
  for (const options of [{sold:16000},{proceeds:106},{change:6},{nativeFee:105},{responseTicker:'VEC'},{lot:11},
    {fills:[[3,7,3000],[3,6,14000]]},{fills:[[3,7,3100],[4,6,13900]]},{fills:[[5,6,14000],[3,7,3000]]},
    {change:15,sold:5000,proceeds:115,fills:[[1,23,5000],[2,1,1000]]},
    {change:11,sold:18000,proceeds:111,fills:[[3,7,3000],[5,6,15000]]}]) {
    await assert.rejects(quoteBookFee(state(options),account,'GAMMA',100n));
  }
});

test('all quantities remain exact beyond JavaScript safe integers',async () => {
  const large=9007199254740993n;
  const q=await quoteBookFee(state({lot:1,sold:1,nativeFee:large,proceeds:large,change:0,fills:[[1,large,1]]}),
    account,'GAMMA',large);
  assert.equal(q.limits.minPrice,String(large));
  assert.equal(q.nativeChange,'0');
});
