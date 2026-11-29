import assert from 'node:assert/strict';
import test from 'node:test';
import { balance, credit, NATIVE } from '../src/common.mjs';
import { initStake, rewardStake, snapshotStake, stakeHoldings } from '../src/stake.mjs';
import { applySubnet, contentHash, initSubnets, subnetHoldings } from '../src/subnets.mjs';

const addr = i => i.toString(16).padStart(64, '0');
const [owner, miner, both, chainOnly, reviewerOnly, thirdReviewer] = [1, 2, 3, 4, 5, 6].map(addr);
const rules = 'Grade the submitted answer against the assignment.';
const policy = {kind:'review', rules, rulesHash:contentHash(rules), reviewers:[both, reviewerOnly, thirdReviewer], threshold:2};
const split = {miners:5000, validators:5000, owner:0};
const ownerOnly = {miners:0, validators:0, owner:10000};
const briefHash = contentHash('Question');
const result = contentHash('Answer');

function fixture(protocol, initialSplit) {
  const state = {protocol, config:{activation:1, subnetReward:32, subnetHalving:100,
    minSelfBond:100, unbondDelay:5, registrationFloor:10, registrationBump:10, registrationDecayBlocks:4},
    nativeMinted:1n, nativeBurned:0n, registration:{lastHeight:0, premium:0n, burned:0n},
    balances:{}, supply:{SILT:1000n}};
  credit(state, owner, NATIVE, 800n);
  for (const key of [both, chainOnly]) credit(state, key, NATIVE, 100n);
  initStake(state, [both, chainOnly].map(validator => ({validator, amount:'100'})));
  initSubnets(state);
  function act(actor, action, height = 2) {
    return applySubnet(state, actor, {...action, subnet:'GRADE'}, height);
  }
  act(owner, {type:'registerSubnet', governance:'owner', policy, split:initialSplit});
  function open(height, spec = {briefHash}, bounty = '0') {
    return act(owner, {type:'openTask', version:state.subnets.GRADE.version, deadline:height+1, worker:miner, spec, bounty}, height);
  }
  function submit(height) { return act(miner, {type:'submitWork', task:state.subnets.GRADE.serial, result}, height); }
  function vote(reviewer, approve, height) {
    return act(reviewer, {type:'voteWork', task:state.subnets.GRADE.serial, result, approve}, height);
  }
  return {state, act, open, submit, vote};
}

function reconcile(state) {
  const escrow = subnetHoldings(state);
  for (const [asset, issued] of Object.entries(state.supply)) {
    const free = Object.values(state.balances).reduce((sum, row) => sum + (row[asset] ?? 0n), 0n);
    const bonded = asset === NATIVE ? stakeHoldings(state) : 0n;
    assert.equal(free + bonded + escrow.get(asset), issued);
  }
}

test('a key can earn both independent validation rewards, while a single role confers only its own reward', () => {
  const {state, open, submit, vote} = fixture(3, split);
  open(2);
  submit(2);
  assert.throws(() => vote(chainOnly, true, 2), /designated reviewers/);
  vote(both, true, 2);
  vote(reviewerOnly, true, 2);
  // The real PoS reward calculation uses the bonded parent snapshot.
  const snapshot = snapshotStake(state);
  assert.throws(() => rewardStake(state, snapshot, [reviewerOnly], 20n), /unbonded signer/);
  state.supply.SILT += rewardStake(state, snapshot, [both, chainOnly], 20n);
  assert.deepEqual([both, reviewerOnly, chainOnly, miner].map(key =>
    [balance(state,key,'SILT'), balance(state,key,'GRADE')]), [[10n,8n],[0n,8n],[10n,0n],[0n,16n]]);
  reconcile(state);
});

test('a v3 assignment reserves its bounty and all per-ballot payments in the same subnet asset', () => {
  const {state, act, open, submit, vote} = fixture(3, ownerOnly);
  const spec = {briefHash, reviewFeeSubnet:'2'};
  assert.throws(() => open(2, spec), /insufficient GRADE/);
  assert.throws(() => open(2, {briefHash, reviewFeeNative:'2'}), /fields/);
  open(2);
  submit(2);
  vote(both, true, 2);
  vote(reviewerOnly, true, 2);
  act(owner, {type:'updateSubnet', version:1, policy, split}, 3);
  assert.equal(balance(state,owner,'GRADE'), 32n);
  const before = structuredClone(state);
  assert.throws(() => open(3, spec, '28'), /insufficient GRADE/);
  assert.deepEqual(state, before);
  open(3, spec, '5');
  submit(3);
  assert.equal(subnetHoldings(state).get('GRADE'), 11n);
  assert.equal(subnetHoldings(state).get(NATIVE), 0n);
  vote(both, true, 3);
  assert.equal(balance(state,both,'GRADE'), 2n);
  assert.equal(subnetHoldings(state).get('GRADE'), 9n);
  reconcile(state);
  vote(reviewerOnly, true, 3);
  assert.equal(state.subnets.GRADE.lastSettlement.reviewFeesPaidSubnet, 4n);
  assert.equal(balance(state,owner,'GRADE'), 23n); // 32 - 5 bounty - 4 paid reviews
  assert.equal(balance(state,miner,'GRADE'), 21n); // 16 newly issued + 5 bounty
  assert.equal(balance(state,both,'GRADE'), 10n);
  assert.equal(balance(state,reviewerOnly,'GRADE'), 10n);
  assert.equal(balance(state,both,NATIVE), 0n);
  assert.equal(state.subnets.GRADE.lastSettlement.reviewFeesPaidNative, undefined);
  reconcile(state);
});

test('rejected and expired work pays each recorded reviewer once and returns unused subnet-token escrow', () => {
  const {state, act, open, submit, vote} = fixture(3, ownerOnly);
  open(2);
  submit(2);
  vote(both, true, 2);
  vote(reviewerOnly, true, 2);
  const spec = {briefHash, reviewFeeSubnet:'3'};
  open(3, spec, '5');
  submit(3);
  vote(both, false, 3);
  assert.throws(() => vote(both, false, 3), /duplicate/);
  vote(reviewerOnly, false, 3);
  assert.equal(state.subnets.GRADE.lastSettlement.verdict, 'rejected');
  assert.equal(state.subnets.GRADE.lastSettlement.reviewFeesPaidSubnet, 6n);
  assert.equal(balance(state,owner,'GRADE'), 26n);
  open(4, spec, '5');
  submit(4);
  vote(reviewerOnly, true, 4);
  act(chainOnly, {type:'expireTask', task:3}, 6);
  assert.equal(state.subnets.GRADE.lastSettlement.verdict, 'expired');
  assert.equal(state.subnets.GRADE.lastSettlement.reviewFeesPaidSubnet, 3n);
  assert.equal(balance(state,owner,'GRADE'), 23n);
  assert.equal(balance(state,reviewerOnly,'GRADE'), 6n);
  assert.equal(state.supply.GRADE, 32n);
  assert.equal(subnetHoldings(state).get('GRADE'), 0n);
  reconcile(state);
});

test('v2 preserves native review fees and rejects the v3 denomination field', () => {
  const {state, open, submit, vote} = fixture(2, split);
  assert.throws(() => open(2, {briefHash, reviewFeeSubnet:'2'}), /fields/);
  open(2, {briefHash, reviewFeeNative:'2'});
  assert.equal(subnetHoldings(state).get(NATIVE), 6n);
  submit(2);
  vote(both, true, 2);
  vote(reviewerOnly, true, 2);
  assert.equal(balance(state,reviewerOnly,NATIVE), 2n);
  assert.equal(balance(state,reviewerOnly,'GRADE'), 8n);
  assert.equal(state.subnets.GRADE.lastSettlement.reviewFeesPaidNative, 4n);
  assert.equal(state.subnets.GRADE.lastSettlement.reviewFeesPaidSubnet, undefined);
  reconcile(state);
});
