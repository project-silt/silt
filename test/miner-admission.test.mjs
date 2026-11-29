import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import test from 'node:test';
import { minerProofHash } from '../src/admission.mjs';
import { Chain, POS_DEFAULTS as DEFAULTS, auditSupply } from '../src/chain.mjs';
import { balance } from '../src/common.mjs';
import { enrollmentContext, enrollValidator } from '../src/genesis.mjs';
import { legacyWallet, signData, transaction, wallet } from '../src/keys.mjs';
import { contentHash, protocolContentHash } from '../src/subnets.mjs';

const split = {miners: 10000, validators: 0, owner: 0};
const dot = {kind: 'dot'};

function setup() {
  const [owner, miner, other] = [wallet(), wallet(), wallet()];
  const genesis = {network: 'admission-test', startTime: 0, config: {...DEFAULTS, activation: 1,
    registrationFloor: 10, registrationBump: 10, registrationDecayBlocks: 1, txFee: 1, minSelfBond: 100},
    allocations: [owner, miner, other].map(key => ({owner: key.address, amount: '1000000'}))};
  genesis.bonds = [enrollValidator(owner.privateKey, enrollmentContext(genesis), '1000')];
  const chain = new Chain(genesis);
  function include(actor, action) {
    const txs = action ? [transaction(actor.privateKey, chain.id, chain.nonce(actor.address), action)] : [];
    const block = chain.propose(txs, [owner.address], chain.state.slot + 1);
    const signature = signData(owner.privateKey, 'block-vote', chain.check(block));
    chain.finalize({block, signatures: [signature]});
    auditSupply(chain.state);
  }
  const register = (admission, options = {}) => include(owner, {type: 'registerSubnet', subnet: 'INK',
    policy: dot, admission, ...options});
  const join = (actor, version = 1, options = {}) => include(actor, {type: 'registerMiner', subnet: 'INK', version, ...options});
  const leave = (actor, version = 1) => include(actor, {type: 'leaveMiner', subnet: 'INK', version});
  const assign = (actor, version = 1) => include(owner, {type: 'openTask', subnet: 'INK', version,
    worker: actor.address, deadline: chain.height + 4, bounty: '0', spec: {left: [2], right: [3]}});
  const submit = actor => include(actor, {type: 'submitWork', subnet: 'INK', task: chain.state.subnets.INK.serial, result: '6'});
  const revise = (version, admission) => include(owner, {type: 'updateSubnet', subnet: 'INK', version, policy: dot, split, admission});
  include();
  return {owner, miner, other, chain, include, register, join, leave, assign, submit, revise};
}

test('SILT miner admission pays the local owner once, enforces slots and preserves base validator stake', () => {
  const {owner, miner, other, chain, register, join, leave, assign, submit} = setup();
  register({kind: 'fee', asset: 'SILT', amount: '77', capacity: 1});
  assert.throws(() => assign(owner), /registered miner/);
  assert.throws(() => assign(miner), /registered miner/);
  const before = chain.state;
  join(miner);
  assert.equal(balance(chain.state, miner.address, 'SILT'), balance(before, miner.address, 'SILT') - 78n);
  const blockReward = chain.state.nativeMinted - before.nativeMinted;
  assert.equal(balance(chain.state, owner.address, 'SILT'), balance(before, owner.address, 'SILT') + 78n + blockReward);
  assert.equal(chain.state.nativeBurned, before.nativeBurned);
  assert.deepEqual(chain.state.stake, before.stake);
  const filled = chain.state;
  assert.throws(() => join(miner), /already registered/);
  assert.throws(() => join(other), /capacity/);
  assert.deepEqual(chain.state, filled);
  assign(miner);
  assert.throws(() => leave(miner), /assigned miner/);
  submit(miner);
  leave(miner);
  assert.equal(chain.state.subnets.INK.minerCount, 0);
  assert.throws(() => assign(miner), /registered miner/);
  join(other);
  assign(other);
});

test('a fixed own-token admission uses a published seed, then paid registration transfers existing grains', () => {
  const {owner, miner, other, chain, include, register, join, assign, submit} = setup();
  const rule = {kind: 'fee', asset: 'INK', amount: '7', capacity: 2};
  assert.throws(() => register(rule), /eligible bootstrap miner/);
  const rules = 'Review the assigned artifact.';
  const policy = {kind: 'review', rules, rulesHash: protocolContentHash(5, rules), reviewers: [miner.address], threshold: 1};
  assert.throws(() => register(rule, {bootstrapMiner: miner.address, policy}), /eligible bootstrap miner/);
  register(rule, {bootstrapMiner: miner.address});
  assert.equal(chain.state.subnets.INK.minerCount, 1);
  assert.throws(() => assign(owner), /registered miner/);
  assert.throws(() => join(other), /insufficient INK/);
  assign(miner);
  submit(miner);
  include(miner, {type: 'transfer', asset: 'INK', to: other.address, amount: '7'});
  const supply = chain.state.supply.INK;
  join(other);
  assert.equal(balance(chain.state, owner.address, 'INK'), 7n);
  assert.equal(balance(chain.state, other.address, 'INK'), 0n);
  assert.equal(chain.state.supply.INK, supply);
  assert.equal(chain.state.subnets.INK.minerCount, 2);
  assign(other);
});

test('owner changes and freeze preserve existing slots and bind the price paid by new entrants', () => {
  const {owner, miner, other, chain, include, register, join, assign, revise} = setup();
  const initial = {kind: 'fee', asset: 'INK', amount: '4'};
  register(initial, {governance: 'owner'});
  assert.throws(() => include(owner, {type: 'freezeSubnet', subnet: 'INK', version: 1}), /eligible bootstrap miner/);
  const fee = {kind: 'fee', asset: 'SILT', amount: '10', capacity: 3};
  revise(1, fee);
  join(miner, 2);
  join(owner, 2);
  assert.throws(() => revise(2, {...fee, capacity: 1}), /below occupied/);
  revise(2, {...fee, amount: '20'});
  const before = chain.state;
  assert.throws(() => join(other, 2), /stale/);
  assert.deepEqual(chain.state, before);
  join(other, 3);
  assert.equal(balance(chain.state, other.address, 'SILT'), balance(before, other.address, 'SILT') - 21n);
  include(owner, {type: 'freezeSubnet', subnet: 'INK', version: 3});
  assert.throws(() => revise(4, {kind: 'open'}), /fixed/);
  assert.equal(chain.state.subnets.INK.minerCount, 3);
  assign(miner, 4);
});

test('proof of work admits a miner under a specified subnet, identity, policy and account nonce', () => {
  const {owner, miner, other, chain, register, join, leave, include, revise} = setup();
  const bits = 6, rule = {kind: 'pow', bits, capacity: 2};
  register(rule, {governance: 'owner'});
  const accountNonce = chain.nonce(miner.address);
  const input = [chain.id, 'INK', miner.address, 1, accountNonce];
  const changes = [[0, 'other-chain'], [1, 'OTHER'], [2, other.address], [3, 2], [4, accountNonce + 2]];
  const meets = (args, proof) => Number.parseInt(minerProofHash(...args, proof).slice(0, 2), 16) < 2 ** (8 - bits);
  let proofNonce;
  for (let n = 0; n < 100000; n++) {
    const text = String(n);
    if (meets(input, text) && changes.every(([index, value]) => !meets(input.with(index, value), text))) {
      proofNonce = text;
      break;
    }
  }
  assert.ok(proofNonce !== undefined, 'expected a scoped six-bit test solution');
  assert.throws(() => join(other, 1, {proofNonce}), /insufficient miner admission proof/);
  for (const bad of ['01', '18446744073709551616', 0]) assert.throws(() => join(miner, 1, {proofNonce: bad}), /proof nonce/);
  join(miner, 1, {proofNonce});
  leave(miner);
  assert.throws(() => join(miner, 1, {proofNonce}), /insufficient miner admission proof/);
  revise(1, {kind: 'open'});
  assert.throws(() => join(other, 2), /requires no miner registration/);
  include(owner, {type: 'openTask', subnet: 'INK', version: 2, worker: other.address, deadline: chain.height + 4,
    bounty: '0', spec: {left: [1], right: [4]}});
});

test('admission validates limits, asset denomination and bootstrap binding before burning SILT', () => {
  const {register, chain, miner} = setup();
  const before = chain.state;
  for (const rule of [null, {kind: 'pow', bits: 0}, {kind: 'pow', bits: 33}, {kind: 'pow', bits: 1.5},
    {kind: 'free'}, {kind: 'fee', asset: 'VEC', amount: '1'}, {kind: 'fee', asset: 'SILT', amount: '0'},
    {kind: 'fee', asset: 'SILT', amount: '01'}, {kind: 'fee', asset: 'SILT', amount: '1', capacity: 0},
    {kind: 'open', amount: '5'}]) assert.throws(() => register(rule));
  assert.throws(() => register({kind: 'pow', bits: 8}, {bootstrapMiner: miner.address}), /bootstrap miner/);
  assert.throws(() => register({kind: 'fee', asset: 'INK', amount: '1'}, {bootstrapMiner: legacyWallet().address}),
    /post-quantum address/);
  assert.deepEqual(chain.state, before);
});

test('v5 review rules, briefs and artifact commitments use SHA-384 over the exact bytes', () => {
  const {owner, miner, other, chain, register, include} = setup();
  const text = 'Check the numerical answer.', expected = createHash('sha384').update(text).digest('hex');
  assert.equal(protocolContentHash(5, text), expected);
  assert.equal(protocolContentHash(5, Buffer.from(text)), expected);
  assert.equal(protocolContentHash(4, text), contentHash(text));
  assert.equal(contentHash(text).length, 64);
  const policy = {kind: 'review', rules: text, rulesHash: expected, reviewers: [other.address], threshold: 1};
  assert.throws(() => register({kind:'open'}, {policy: {...policy, rulesHash: contentHash(text)}}), /SHA-384/);
  const classical = legacyWallet();
  assert.throws(() => register({kind:'open'}, {policy: {...policy, reviewers: [classical.address]}}), /post-quantum address/);
  register({kind: 'open'}, {policy});
  const open = {type: 'openTask', subnet: 'INK', worker: miner.address, deadline: chain.height + 5, bounty: '0'};
  assert.throws(() => include(owner, {...open, worker: classical.address, spec: {briefHash: expected}}), /post-quantum address/);
  assert.throws(() => include(owner, {...open, spec: {briefHash: contentHash('brief')}}), /SHA-384/);
  include(owner, {...open, spec: {briefHash: protocolContentHash(5, 'brief')}});
  const submit = {type: 'submitWork', subnet: 'INK', task: 1};
  assert.throws(() => include(miner, {...submit, result: contentHash('result')}), /SHA-384/);
  const result = protocolContentHash(5, 'result');
  include(miner, {...submit, result});
  include(other, {type: 'voteWork', subnet: 'INK', task: 1, result, approve: true});
  assert.equal(chain.state.subnets.INK.lastSettlement.result, result);
});
