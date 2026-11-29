import assert from 'node:assert/strict';
import test from 'node:test';
import { NATIVE, balance, credit } from '../src/common.mjs';
import { applySubnet, contentHash, initSubnets, subnetHoldings } from '../src/subnets.mjs';
import { mineProgram } from '../src/work.mjs';
import { verifyData, legacyWallet as wallet } from '../src/keys.mjs';

const addr = i => i.toString(16).padStart(64, '0');
const owner = addr(1), miner = addr(2);
const reviewers = [addr(3), addr(4), addr(5), addr(6)];
const rules = 'Two human editors verify the response against the published brief.';
const review = {kind: 'review', reviewers, threshold: 3, rules, rulesHash: contentHash(rules)};
const half = {miners: 5000, validators: 5000, owner: 0};
const minerOnly = {miners: 10000, validators: 0, owner: 0};
const ownerOnly = {miners: 0, validators: 0, owner: 10000};
const validatorOnly = {miners: 0, validators: 10000, owner: 0};
const brief = {briefHash: contentHash('Assignment')};
const artifact = contentHash('Submitted work');

function stateWith(reward = 64) {
  const state = {protocol: 2, config: {registrationFloor: 10, registrationBump: 10, registrationDecayBlocks: 4,
    activation: 1, subnetHalving: 100_000, subnetReward: reward}, nativeMinted: 1n, nativeBurned: 0n,
    registration: {lastHeight: 0, premium: 0n, burned: 0n}, balances: {}, supply: {[NATIVE]: 1000n}};
  credit(state, owner, NATIVE, 1000n);
  initSubnets(state);
  return state;
}
function act(state, actor, type, params, height = 2) {
  return applySubnet(state, actor, {type, subnet: 'LAB', ...params}, height);
}
function assign(state, spec, height, options = {}) {
  const net = state.subnets.LAB;
  act(state, owner, 'openTask', {worker: miner, bounty: '0', deadline: height + 2, spec, version: net.version, ...options}, height);
}
function submit(state, result, height, worker = miner) {
  act(state, worker, 'submitWork', {task: state.subnets.LAB.serial, result}, height);
}
function ballot(state, index, approve, height) {
  act(state, reviewers[index], 'voteWork', {task: state.subnets.LAB.serial, result: artifact, approve}, height);
}
function checkBalances(state) {
  for (const [asset, supply] of Object.entries(state.supply)) {
    const owned = Object.values(state.balances).reduce((sum, row) => sum + (row[asset] ?? 0n), 0n);
    assert.equal(owned + (subnetHoldings(state).get(asset) ?? 0n), supply);
  }
}

test('registered policies expose exact public code or text and enforce complete valid splits', () => {
  const state = stateWith();
  const reg = options => act(state, owner, 'registerSubnet', {policy: review, ...options});
  for (const policy of [
    {kind: 'review', reviewers, threshold: 3, rulesHash: review.rulesHash}, {...review, rules: rules + '!'},
    {...review, rules: ' '.repeat(9)}, {...review, rules: 'r'.repeat(8193)},
    {kind: 'dot', verifier: 'other'},
  ]) assert.throws(() => reg({policy}));
  for (const split of [null, {}, {miners: 3333, validators: 3333, owner: 3333},
    {miners: 9999.5, validators: .5, owner: 0}, {miners: 10001, validators: -1, owner: 0}]) {
    assert.throws(() => reg({split}));
  }
  assert.throws(() => reg({governance: 'unknown'}), /governance/);
  assert.throws(() => reg({split: half, policy: {kind: 'dot'}}), /objective/);
  assert.equal(state.nativeBurned, 0n);
  reg({policy: {kind: 'dot'}});
  const net = state.subnets.LAB;
  assert.deepEqual(net.policy, {kind: 'dot', verifier: 'silt-dot-v1'});
  assert.deepEqual(net.split, minerOnly);
  assert.equal(net.governance, 'fixed');
  assert.equal(net.version, 1);
  assert.equal(net.registrationBurn, 10n);
  assert.equal(net.bond, 0n);
  assert.throws(() => act(state, owner, 'updateSubnet', {version: 1, policy: review, split: half}), /fixed/);
  checkBalances(state);
});

test('miner, participating subnet validators and owner receive the configured minted roles', () => {
  for (const split of [minerOnly, half, ownerOnly, validatorOnly, {miners: 2500, validators: 2500, owner: 5000}]) {
    const state = stateWith();
    act(state, owner, 'registerSubnet', {policy: review, split});
    assign(state, brief, 3);
    submit(state, artifact, 3);
    ballot(state, 0, true, 3); ballot(state, 1, true, 3); ballot(state, 2, true, 3);
    const reward = key => 64n * BigInt(split[key]) / 10000n;
    assert.equal(balance(state, miner, 'LAB'), reward('miners'));
    assert.equal(balance(state, owner, 'LAB'), reward('owner'));
    assert.equal(reviewers.reduce((sum, who) => sum + balance(state, who, 'LAB'), 0n), reward('validators'));
    assert.equal(balance(state, reviewers[3], 'LAB'), 0n);
    assert.deepEqual(state.subnets.LAB.lastSettlement.roleRewards,
      {miners: reward('miners'), validators: reward('validators'), owner: reward('owner')});
    assert.equal(state.supply.LAB, 64n);
    checkBalances(state);
  }
});

test('a funded bounty stays with the miner, and timely dissent participates in an accepted reward', () => {
  const state = stateWith(40);
  act(state, owner, 'registerSubnet', {policy: review, split: ownerOnly, governance: 'owner'});
  assign(state, brief, 3); submit(state, artifact, 3);
  for (const i of [0, 1, 2]) ballot(state, i, true, 3);
  act(state, owner, 'updateSubnet', {version: 1, policy: review, split: validatorOnly}, 4);
  assign(state, brief, 4, {bounty: '11'});
  submit(state, artifact, 4);
  ballot(state, 3, false, 4);
  for (const i of [0, 1, 2]) ballot(state, i, true, 4);
  assert.equal(balance(state, miner, 'LAB'), 11n);
  assert.equal(balance(state, owner, 'LAB'), 29n);
  for (const key of reviewers) assert.equal(balance(state, key, 'LAB'), 10n);
  assert.equal(state.supply.LAB, 80n);
  checkBalances(state);
});

test('single-unit subsidies track fractions across settlements and reviewer dust rotates', () => {
  const state = stateWith(1);
  act(state, owner, 'registerSubnet', {policy: review, split: half, governance: 'owner'});
  for (let h = 3; h < 15; h++) {
    assign(state, brief, h); submit(state, artifact, h);
    for (const i of [0, 1, 2]) ballot(state, i, true, h);
    checkBalances(state);
  }
  assert.equal(balance(state, miner, 'LAB'), 6n);
  for (const i of [0, 1, 2]) assert.equal(balance(state, reviewers[i], 'LAB'), 2n);
  act(state, owner, 'updateSubnet', {version: 1, policy: review, split: ownerOnly}, 15);
  assign(state, brief, 15); submit(state, artifact, 15);
  for (const i of [0, 1, 2]) ballot(state, i, true, 15);
  assert.equal(balance(state, owner, 'LAB'), 1n);
  assert.equal(balance(state, miner, 'LAB'), 6n);
  assert.equal(state.subnets.LAB.lastSettlement.version, 2);
  checkBalances(state);
});

test('only an idle owner-governed subnet can change version; a freeze is permanent', () => {
  const state = stateWith();
  const old = {kind: 'dot'};
  act(state, owner, 'registerSubnet', {governance: 'owner', policy: old});
  const spec = {left: [2], right: [3]};
  assert.throws(() => act(state, owner, 'openTask', {worker: miner, bounty: '0', deadline: 6, spec}), /bind/);
  assign(state, spec, 3);
  const update = {version: 1, policy: review, split: half};
  assert.throws(() => act(state, owner, 'updateSubnet', update, 3), /active task/);
  assert.throws(() => act(state, owner, 'freezeSubnet', {version: 1}, 3), /active task/);
  submit(state, '6', 3);
  assert.throws(() => act(state, miner, 'updateSubnet', update, 4), /owner/);
  assert.throws(() => act(state, owner, 'updateSubnet', {...update, split: {miners: 0, validators: 0, owner: 0}}, 4), /basis points/);
  assert.equal(state.subnets.LAB.policy.kind, 'dot');
  act(state, owner, 'updateSubnet', update, 4);
  assert.equal(state.subnets.LAB.policy.rules, rules);
  assert.throws(() => act(state, owner, 'updateSubnet', update, 4), /stale/);
  assert.throws(() => assign(state, spec, 4, {version: 1}), /bind/);
  act(state, owner, 'freezeSubnet', {version: 2}, 4);
  assert.equal(state.subnets.LAB.version, 3);
  assert.throws(() => act(state, owner, 'updateSubnet', {...update, version: 3}, 4), /fixed/);
  assign(state, brief, 4);
  assert.throws(() => act(state, miner, 'submitWork', {task: 1, result: artifact}, 4), /unknown active task/);
  assert.equal(state.subnets.LAB.active.version, 3);
  submit(state, artifact, 4);
  for (const i of [0, 1, 2]) ballot(state, i, true, 4);
  checkBalances(state);
});

test('worker and validators execute the published bounded program and respect policy changes', () => {
  const state = stateWith();
  const minerKey = wallet();
  const add = {kind: 'program', arity: 2, expression: ['add', ['input', 0], ['input', 1]]};
  act(state, owner, 'registerSubnet', {policy: add, governance: 'owner'});
  assign(state, {inputs: [7, 9]}, 3, {worker: minerKey.address});
  const chain = {id: 'a'.repeat(64), nonce: () => 1, state: {...state, height: 3}};
  const submitted = mineProgram(chain, minerKey.privateKey, 'LAB');
  verifyData(minerKey.address, 'transaction', submitted.body, submitted.signature);
  assert.throws(() => submit(state, '17', 4, minerKey.address), /incorrect program/);
  applySubnet(state, minerKey.address, submitted.body.action, 4);
  assert.equal(state.subnets.LAB.lastSettlement.result, '16');
  const multiply = {...add, expression: ['mul', ['input', 0], ['input', 1]]};
  act(state, owner, 'updateSubnet', {version: 1, policy: multiply, split: minerOnly}, 5);
  assign(state, {inputs: [7, 9]}, 5);
  assert.throws(() => submit(state, '16', 5), /incorrect program/);
  submit(state, '63', 5);
  checkBalances(state);
});

test('rejection and expiry never mint role allocations', () => {
  const state = stateWith();
  act(state, owner, 'registerSubnet', {policy: review, split: validatorOnly});
  assign(state, brief, 3);
  submit(state, artifact, 3);
  ballot(state, 0, false, 3); ballot(state, 1, false, 3);
  assert.equal(state.subnets.LAB.lastSettlement.verdict, 'rejected');
  assign(state, brief, 4);
  act(state, miner, 'expireTask', {task: 2}, 7);
  assert.equal(state.subnets.LAB.lastSettlement.verdict, 'expired');
  assert.equal(state.supply.LAB, 0n);
  checkBalances(state);
});

test('legacy registrations retain the old schema and cannot opt into v2 semantics', () => {
  const state = stateWith();
  delete state.protocol;
  state.config.registrationBond = 5;
  const {rules: unused, ...previousPolicy} = review;
  assert.throws(() => act(state, owner, 'registerSubnet', {policy: review}));
  assert.throws(() => act(state, owner, 'registerSubnet', {policy: previousPolicy, split: half}));
  act(state, owner, 'registerSubnet', {policy: previousPolicy});
  assert.equal(state.subnets.LAB.bond, 5n);
  assert.equal(state.subnets.LAB.version, undefined);
  assert.throws(() => act(state, owner, 'updateSubnet', {version: 1, policy: review, split: half}));
  checkBalances(state);
});
