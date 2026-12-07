import assert from 'node:assert/strict';
import { test } from 'node:test';
import { locatePlanReceipt, readBuyPlan, reviewPlan, submitPlan } from '../tools/browser-extension/plan-rpc.js';

import {reviewTransfer, submitTransfer} from '../tools/silt-wallet/apps/extension/src/ui/domains/Silt/chain/send-rpc.js';

const account = 'aa'.repeat(32);
const txId = 'bb'.repeat(32);
const extrinsicHash = '0x' + 'cc'.repeat(32);
const extrinsic = '0xaabb12';
const nonce = 9007199254740993n;
const fee = 80n;
const at = height => '0x' + (BigInt(height) + 1n).toString(16).padStart(64, '0');
const little = (n, size = 8) => Array.from({length: size}, (_, i) => Number((BigInt(n) >> BigInt(8 * i)) & 255n));
const text = value => [value.length << 2, ...Buffer.from(value)];
const wire = (...parts) => '0x' + Buffer.from(parts.flat()).toString('hex');
const hashBytes = value => [...Buffer.from(value, 'hex')];
const plan = { ticker: 'VEC', bps: 1000, maxPrice: '800', maxSpend: '250000000', pending: '500',
  carry: 3000, nextExecution: 42, last: {height: 24, spent: '20', bought: '100', refunded: '3'} };
const planBytes = [1, ...text('VEC'), ...little(1000, 2), ...little(800), ...little(250000000), ...little(500),
  ...little(3000, 2), 1, ...little(42, 4), 1, ...little(24, 4), ...little(20), ...little(100), ...little(3)];

function receipt({tx = txId, owner = account, seq = nonce, charged = fee, sold = 0, change = 0, error = null} = {}) {
  return wire(5, 1, hashBytes(tx), hashBytes(owner), little(seq), little(charged), little(sold),
    little(change), error === null ? [0] : [1, ...text(error)]);
}

function fixture(options = {}) {
  const state = {height: 30, pos: true, version: 11, free: 1000n, accountNonce: nonce, fee, lot: 100,
    plan: [0], includedAt: null, body: [extrinsic], receipt: receipt(), submitted: [],
    reads: [], hashAt: at, ...options};
  const call = async (method, ...args) => {
    state.reads.push([method, ...args]);
    switch (method) {
      case 'chain_getBlockHash': return state.hashAt(args[0]);
      case 'chain_getFinalizedHead': return at(state.height);
      case 'chain_getHeader': return {number: '0x' + state.height.toString(16)};
      case 'chain_getBlock': {
        assert.equal(args[0], at(state.includedAt));
        return {block: {header: {number: '0x' + state.includedAt.toString(16),
          parentHash: state.parent ?? at(state.includedAt - 1)}, extrinsics: state.body}};
      }
      case 'state_getRuntimeVersion':
        assert.equal(args[0], at(state.height));
        return {specName: state.specName ?? 'silt-sdk', specVersion: state.version, transactionVersion: state.transactionVersion ?? 1};
      case 'state_call': {
        const [api, encoded, block] = args;
        if (api === 'SiltApi_account_nonce') {
          assert.equal(encoded, '0x' + account);
          const height = BigInt(block) - 1n;
          return wire(little(nonce + (state.includedAt !== null && height >= state.includedAt ? 1n : 0n)));
        }
        if (api === 'SiltApi_consensus_state') {
          assert.equal(block, at(state.height));
          return wire(0, 0, state.pos ? 1 : 0);
        }
        assert.equal(api, 'SiltApi_holder_query');
        const kind = parseInt(encoded.slice(2, 4), 16);
        if (kind === 5) {
          assert.equal(block, at(state.includedAt));
          assert.equal(encoded, '0x05' + txId);
          return state.receipt;
        }
        assert.equal(block, at(state.height));
        if (kind === 0) return wire(0, new Array(56).fill(0), 0, little(state.fee));
        if (kind === 1) return wire(1, little(state.free), little(state.accountNonce));
        if (kind === 2) return wire(2,little(1000),0);
        if (kind === 7) {
          if (state.emptyBook) return wire(13,text("insufficient funded bids"));
          return wire(7,text("VEC"),little(10),little(state.fee),little(30),little(90),little(90n-state.fee),4,little(2),little(30),little(30));
        }
        if (kind === 16) {
          assert.equal(encoded, '0x10' + account);
          return wire(17, state.plan);
        }
        if (kind === 3) {
          assert.equal(encoded, wire(3, text('VEC')));
          return wire(3, new Array(44).fill(0), little(state.lot));
        }
        break;
      }
      case 'author_submitExtrinsic':
        assert.equal(args[0], extrinsic);
        state.submitted.push(args[0]);
        if (state.submissionError) throw new Error('Connection lost after sending.');
        return state.returnedHash ?? extrinsicHash;
    }
    throw new Error('Unexpected test RPC request ' + method);
  };
  return {state, call};
}

const configure = {operation: 'configure', ticker: 'VEC', genesis: at(0), account};
const signed = {account, extrinsic, extrinsic_hash: extrinsicHash, tx_id: txId};
const pending = {...configure, ...signed, block: at(30), height: 30, nonce: String(nonce), fee: String(fee)};

test("the candidate wallet quotes the runtime fee again across the private upgrade", async () => {
  const {call,state} = fixture({specName:"silt-pq", version:37, free:2_000_000n, fee:1_000_000n});
  const input = {genesis:at(0), account, to:"dd".repeat(32), amountInput:"0.000000010", ticker:"SILT"};
  const old = await reviewTransfer(call,input);
  assert.equal(old.fee,"1000000");
  state.version = 38;
  state.fee = 100_000n;
  await assert.rejects(submitTransfer(call,old,signed), e => e.mayHaveBeenSubmitted === false);
  assert.deepEqual(state.submitted,[]);
  const fresh = await reviewTransfer(call,input);
  assert.equal(fresh.fee,"100000");
  await submitTransfer(call,fresh,signed);
  assert.equal(state.submitted.length,1);
});

test('the installed wallet checks the pinned genesis and runtime again before broadcasting a transfer', async () => {
  const {call, state} = fixture({specName:'silt-pq', version:36});
  const request = {genesis:at(0), account, to:'dd'.repeat(32), amountInput:'0.000000010', ticker:'SILT'};
  for (const version of [36, 37, 38]) {
    state.version = version;
    const review = await reviewTransfer(call, request);
    assert.equal(review.request.amount, '10');
    await submitTransfer(call, review, signed);
  }
  const review = await reviewTransfer(call, request);
  assert.equal(state.submitted.length, 3);
  for (const [change,pattern] of [
    [{hashAt: h => h === 0 ? at(1) : at(h)}, /different genesis/],
    [{specName:'silt-sdk'}, /Unsupported Silt runtime/],
    [{version:39}, /Unsupported Silt runtime/],
    [{transactionVersion:2}, /Unsupported Silt runtime/],
  ]) {
    const bad = fixture({specName:'silt-pq',version:37,...change});
    await assert.rejects(reviewTransfer(bad.call, request), pattern);
    await assert.rejects(submitTransfer(bad.call, review, signed), error =>
      pattern.test(error.message) && error.mayHaveBeenSubmitted === false);
    assert.deepEqual(bad.state.submitted, []);
  }
});

test('review uses finalized NPoS state, exact native fee, nonce and alpha lot', async () => {
  const {call, state} = fixture({plan: planBytes});
  const reviewed = await reviewPlan(call, configure);
  assert.deepEqual(reviewed, {...configure, height: 30, block: at(30), nonce: String(nonce),
    free: '1000', fee: String(fee), lotSize: '100', plan});
  const cancellation = await reviewPlan(call, {...configure, operation: 'cancel'});
  assert.equal(cancellation.lotSize, null);
  assert.deepEqual(cancellation.plan, plan);
  state.plan = [0];
  assert.equal(await readBuyPlan(call, account, at(30)), null);
  await assert.rejects(reviewPlan(call, {...configure, operation: 'cancel'}), /no active/i);
  await assert.rejects(reviewPlan(call, {...configure, genesis: at(1)}), /genesis/i);
  state.pos = false;
  await assert.rejects(reviewPlan(call, configure), /NPoS/);
  state.pos = true;
  state.version = 10;
  await assert.rejects(reviewPlan(call, configure), /supported Silt runtime/);
  for (const version of [12, 13, 14, 15]) {
    state.version = version;
    assert.equal((await reviewPlan(call, configure)).fee, String(fee));
  }
  state.free = fee - 1n;
  await assert.rejects(reviewPlan(call, configure), /fee/);
});

test('submission checks a fresh nonce, fee, funds, lot, account and checkpoint before broadcast', async () => {
  for (const change of [
    s => {s.accountNonce++}, s => {s.fee++}, s => {s.free = 0n}, s => {s.lot = 1000},
    s => {s.hashAt = h => h === 30 ? at(9) : at(h)}, s => {s.height = 29}, s => {s.plan = planBytes},
  ]) {
    const {call, state} = fixture();
    const reviewed = await reviewPlan(call, configure);
    state.height++;
    change(state);
    await assert.rejects(submitPlan(call, reviewed, signed), e => e.mayHaveBeenSubmitted === false);
    assert.deepEqual(state.submitted, []);
  }
  const {call, state} = fixture();
  const reviewed = await reviewPlan(call, configure);
  await assert.rejects(submitPlan(call, reviewed, {...signed, account: '11'.repeat(32)}),
    e => e.mayHaveBeenSubmitted === false);
  assert.deepEqual(state.submitted, []);
  assert.equal(await submitPlan(call, reviewed, signed), extrinsicHash);
  assert.deepEqual(state.submitted, [extrinsic]);
});

test('an uncertain broadcast result must be checked in finalized history', async () => {
  for (const outcome of [{submissionError: true}, {returnedHash: '0x' + txId}]) {
    const {call, state} = fixture(outcome);
    await assert.rejects(submitPlan(call, await reviewPlan(call, configure), signed), e => e.mayHaveBeenSubmitted !== false);
    assert.deepEqual(state.submitted, [extrinsic]);
  }
});

test('receipt stays pending while the nonce has not advanced', async () => {
  const {call, state} = fixture();
  assert.equal(await locatePlanReceipt(call, pending), null);
  state.height = 45;
  assert.equal(await locatePlanReceipt(call, pending), null);
  assert.equal(state.reads.some(([m]) => m === 'chain_getBlock'), false);
});

test('a reopened wallet finds the first finalized nonce advance and exact receipt', async () => {
  for (const item of [extrinsic, [170,187,18]]) {
    const {call, state} = fixture({height: 250000, includedAt: 50253, body: ['0x88', item]});
    const result = await locatePlanReceipt(call, JSON.parse(JSON.stringify(pending)));
    assert.deepEqual(result, {height: 50253, block: at(50253), fee: String(fee), error: null});
    assert.ok(state.reads.filter(([,api]) => api === 'SiltApi_account_nonce').length <= 20);
    assert.equal(state.reads.filter(([m]) => m === 'chain_getBlock').length, 1);
  }
  const failure = fixture({height: 65, includedAt: 31, receipt: receipt({error: 'invalid plan'})});
  assert.deepEqual(await locatePlanReceipt(failure.call, pending),
    {height: 31, block: at(31), fee: String(fee), error: 'invalid plan'});
  const competitor = fixture({height: 80, includedAt: 40, body: ['0x1234']});
  assert.deepEqual(await locatePlanReceipt(competitor.call, pending),
    {height: 40, block: at(40), fee: null, error: 'Another finalized transaction used this nonce.'});
  assert.equal(competitor.state.reads.some(([,api, encoded]) => api === 'SiltApi_holder_query' && encoded.startsWith('0x05')), false);
});

test('a changed checkpoint, inconsistent block parent, or altered receipt cannot confirm the plan', async () => {
  for (const options of [
    {height: 29}, {hashAt: h => h === 30 ? at(29) : at(h)}, {parent: at(7)},
    ...[wire(5,0), receipt({tx: account}), receipt({owner: txId}), receipt({seq: nonce - 1n}),
      receipt({charged: fee + 1n}), receipt({sold: 1}), receipt({change: 1}), receipt() + '00'
    ].map(malformed => ({receipt: malformed})),
  ]) {
    const {call} = fixture({height: 60, includedAt: 31, ...options});
    await assert.rejects(locatePlanReceipt(call, pending));
  }
});

test('a plan needs no native balance when the signed alpha sale covers its fee; a changed book cannot broadcast', async () => {
  const {call,state}=fixture({free:0n});
  const r=await reviewPlan(call,{...configure,feeChoice:{mode:"auto",ticker:"VEC"}});
  assert.deepEqual(r.feeQuote.limits,{ticker:"VEC",minPrice:"30",maxTokens:"30",maxChange:"10",validUntil:62});
  state.emptyBook=true;
  await assert.rejects(submitPlan(call,r,signed),e=>e.mayHaveBeenSubmitted===false && /funded bids/.test(e.message));
  assert.equal(state.submitted.length,0);
  state.emptyBook=false;
  state.height=61;
  assert.equal(await submitPlan(call,r,signed),extrinsicHash);
  state.height=62;
  await assert.rejects(submitPlan(call,r,signed),/expired/);
  assert.equal(state.submitted.length,1);
});

test('reopened book-fee receipts check the signed lot, caps, expiry and price floor, and report actual proceeds',async()=>{
  const q={ticker:"VEC",lotSize:"10",limits:{minPrice:"30",maxTokens:"30",maxChange:"10",validUntil:62}};
  const tracked={...pending,feeQuote:q};
  const {call,state}=fixture({height:65,includedAt:31,receipt:receipt({sold:30,change:10})});
  assert.deepEqual(await locatePlanReceipt(call,tracked),{height:31,block:at(31),fee:"80",feeTicker:"VEC",assetSold:"30",nativeChange:"10",error:null});
  state.receipt=receipt({sold:20,change:1,error:"subnet eligibility changed"});
  assert.equal((await locatePlanReceipt(call,tracked)).error,"subnet eligibility changed");
  for (const [sold,change] of [[0,0],[21,0],[40,0],[30,11],[30,0]]) {
    state.receipt=receipt({sold,change});
    await assert.rejects(locatePlanReceipt(call,tracked),/signed limits/);
  }
  state.includedAt=63;state.receipt=receipt({sold:30,change:10});
  await assert.rejects(locatePlanReceipt(call,tracked),/signed limits/);
  state.includedAt=null;state.height=61;
  assert.equal(await locatePlanReceipt(call,tracked),null);
  state.height=62;
  assert.deepEqual(await locatePlanReceipt(call,tracked),{height:62,block:at(62),fee:null,error:"Fee quote expired before inclusion. No fee was charged."});
});
