import assert from 'node:assert/strict';
import test from 'node:test';
import { NATIVE, balance, credit, debit, digest } from '../src/common.mjs';
import { initSubnets, applySubnet, subnetHoldings } from '../src/subnets.mjs';

const addr = i => i.toString(16).padStart(64, '0');
const owner = addr(1), worker = addr(2), stranger = addr(3);
const reviewers = [addr(4), addr(5), addr(6)];
const dot = {kind: 'dot'};
const review = {kind: 'review', rulesHash: digest('Apply the published rubric.'), reviewers, threshold: 2};
const briefHash = digest('Label specimen 014.');
const artifact = digest('worker findings');

function genesis() {
  const state = {
    config: {activation: 100, registrationBond: 10, subnetReward: 32, subnetHalving: 4},
    nativeMinted: 100n, balances: {}, supply: {[NATIVE]: 1000n},
  };
  credit(state, owner, NATIVE, 1000n);
  initSubnets(state);
  return state;
}

function register(state, policy = dot, subnet = 'LAB') {
  applySubnet(state, owner, {type: 'registerSubnet', subnet, policy}, 10);
}

function open(state, spec, options = {}) {
  const {subnet = 'LAB', height = 10, deadline = height + 5, bounty = '0', actor = owner, assignee = worker} = options;
  applySubnet(state, actor, {type: 'openTask', subnet, spec, deadline, worker: assignee, bounty}, height);
}

function submit(state, result, {subnet = 'LAB', height = 10, task = 1, actor = worker} = {}) {
  applySubnet(state, actor, {type: 'submitWork', subnet, task, result}, height);
}

function vote(state, actor, approve, {height = 10, task = 1, result = artifact} = {}) {
  applySubnet(state, actor, {type: 'voteWork', subnet: 'LAB', task, result, approve}, height);
}

function checkConservation(state) {
  const locked = subnetHoldings(state);
  for (const [asset, supply] of Object.entries(state.supply)) {
    const free = Object.values(state.balances).reduce((sum, row) => sum + (row[asset] ?? 0n), 0n);
    assert.equal(free + (locked.get(asset) ?? 0n), supply);
  }
}

test('registration opens at post-genesis issuance threshold and locks one bond per distinct subnet', () => {
  const state = genesis();
  state.nativeMinted = 99n;
  assert.throws(() => register(state), /registration/);
  state.nativeMinted++;
  register(state);
  register(state, dot, 'TWO');
  for (const invalid of ['SILT', 'abc', 'A B', '__proto__', 'constructor', 'LAB', 'ONE\n']) {
    assert.throws(() => register(state, dot, invalid));
  }
  assert.equal(subnetHoldings(state).get(NATIVE), 20n);
  assert.equal(balance(state, owner, NATIVE), 980n);
  checkConservation(state);
});

test('only the owner assigns a task, only its worker can submit and the chain checks the dot product', () => {
  const state = genesis();
  register(state);
  const spec = {left: [2, -8], right: [1, 3]};
  assert.throws(() => open(state, spec, {actor: stranger}), /owner/);
  assert.throws(() => open(state, {...spec, right: [1]}), /dimensions/);
  assert.throws(() => open(state, spec, {deadline: 10000}), /deadline/);
  open(state, spec);
  assert.throws(() => submit(state, '-22', {actor: stranger}), /assigned worker/);
  assert.throws(() => submit(state, '0'), /incorrect/);
  submit(state, '-22');
  assert.equal(balance(state, worker, 'LAB'), 32n);
  assert.equal(state.supply.LAB, 32n);
  assert.equal(state.subnets.LAB.lastSettlement.verdict, 'accepted');
  assert.throws(() => submit(state, '-22'), /active task/);
  assert.throws(() => open(state, spec), /paid/);
  checkConservation(state);
});

test('each subnet has an independent wall-height subsidy and skipped rewards cannot accumulate', () => {
  const state = genesis();
  register(state);
  register(state, dot, 'TWO');
  const spec = {left: [2], right: [4]};
  open(state, spec);
  submit(state, '8', {height: 14}); // crossing the first halving during the task
  open(state, spec, {subnet: 'TWO', height: 14});
  submit(state, '8', {subnet: 'TWO', height: 14});
  assert.equal(state.supply.LAB, 16n);
  assert.equal(state.supply.TWO, 16n);
  open(state, spec, {height: 30});
  submit(state, '8', {height: 30, task: 2}); // 32 >> 5
  assert.equal(state.supply.LAB, 17n);
  debit(state, worker, 'LAB', 3n);
  credit(state, owner, 'LAB', 3n);
  open(state, spec, {height: 34, bounty: '3'});
  assert.equal(subnetHoldings(state).get('LAB'), 3n);
  submit(state, '8', {height: 34, task: 3});
  assert.equal(state.supply.LAB, 17n);
  assert.equal(balance(state, worker, 'LAB'), 17n); // bounty after terminal halving
  checkConservation(state);
});

test('review policy uses a reachable majority and reviewers cannot take a worker assignment', () => {
  const state = genesis();
  for (const policy of [
    {...review, threshold: 1}, {...review, threshold: 4},
    {...review, reviewers: [reviewers[0], reviewers[0], reviewers[2]]},
    {...review, rulesHash: 'hello'},
  ]) {
    assert.throws(() => register(state, policy));
  }
  register(state, review);
  assert.throws(() => open(state, {briefHash}, {assignee: reviewers[1]}), /worker is a reviewer/);
  assert.throws(() => open(state, {briefHash, reviewFeeNative: '900'}), /insufficient/);
  assert.equal(state.subnets.LAB.active, null);
  checkConservation(state);
});

test('review votes bind an immutable submission and pay either verdict from prefunded escrow', () => {
  const state = genesis();
  register(state, review);
  open(state, {briefHash, reviewFeeNative: '2'});
  assert.equal(subnetHoldings(state).get(NATIVE), 16n); // bond + 3 fees
  assert.throws(() => vote(state, reviewers[0], true), /artifact/);
  submit(state, artifact);
  assert.throws(() => submit(state, digest('replacement')), /unsubmitted/);
  assert.throws(() => vote(state, stranger, true), /reviewer/);
  assert.throws(() => vote(state, reviewers[0], true, {result: briefHash}), /artifact/);
  assert.throws(() => vote(state, reviewers[0], true, {task: 2}), /active task/);
  vote(state, reviewers[0], false);
  assert.throws(() => vote(state, reviewers[0], true), /duplicate/);
  vote(state, reviewers[1], true);
  assert.equal(state.supply.LAB, 0n);
  vote(state, reviewers[2], true);
  for (const voter of reviewers) assert.equal(balance(state, voter, NATIVE), 2n);
  assert.equal(balance(state, worker, 'LAB'), 32n);
  assert.equal(subnetHoldings(state).get(NATIVE), 10n);
  assert.throws(() => vote(state, reviewers[2], true), /active task/);
  checkConservation(state);
});

test('rejection and permissionless expiry refund bounty and unused review fees', () => {
  const state = genesis();
  register(state, review);
  open(state, {briefHash});
  submit(state, artifact);
  vote(state, reviewers[0], true);
  vote(state, reviewers[1], true);
  debit(state, worker, 'LAB', 20n);
  credit(state, owner, 'LAB', 20n);
  open(state, {briefHash, reviewFeeNative: '5'}, {height: 11, bounty: '20'});
  submit(state, artifact, {height: 11, task: 2});
  vote(state, reviewers[0], false, {height: 11, task: 2});
  vote(state, reviewers[1], false, {height: 11, task: 2});
  assert.equal(state.subnets.LAB.lastSettlement.verdict, 'rejected');
  assert.equal(balance(state, owner, 'LAB'), 20n);
  assert.equal(balance(state, owner, NATIVE), 980n);
  open(state, {briefHash, reviewFeeNative: '5'}, {height: 12, deadline: 13, bounty: '20'});
  submit(state, artifact, {height: 13, task: 3}); // inclusive deadline
  vote(state, reviewers[0], true, {height: 13, task: 3});
  const expire = h => applySubnet(state, stranger, {type: 'expireTask', subnet: 'LAB', task: 3}, h);
  assert.throws(() => expire(13), /still open/);
  assert.throws(() => vote(state, reviewers[1], true, {height: 14, task: 3}), /deadline/);
  expire(14);
  assert.equal(state.subnets.LAB.lastSettlement.verdict, 'expired');
  assert.equal(balance(state, owner, 'LAB'), 20n);
  assert.equal(balance(state, owner, NATIVE), 975n);
  assert.equal(state.supply.LAB, 32n);
  checkConservation(state);
});

test('all voting patterns for committees up to four settle exactly when the outcome becomes certain', () => {
  for (let count = 1; count <= 4; count++) {
    const members = Array.from({length: count}, (_, i) => addr(10 + i));
    for (let threshold = Math.floor(count / 2) + 1; threshold <= count; threshold++) {
      for (let mask = 0; mask < 2 ** count; mask++) {
        const state = genesis();
        register(state, {...review, reviewers: members, threshold});
        open(state, {briefHash, reviewFeeNative: '3'});
        submit(state, artifact);
        let yes = 0;
        for (let i = 0; i < count; i++) {
          const approve = ((mask >> i) & 1) === 1;
          if (approve) yes++;
          vote(state, members[i], approve);
          const unsettled = yes < threshold && yes + count - (i + 1) >= threshold;
          const net = state.subnets.LAB;
          assert.equal(net.active !== null, unsettled);
          checkConservation(state);
          if (!unsettled) {
            assert.equal(net.lastSettlement.verdict, yes >= threshold ? 'accepted' : 'rejected');
            assert.equal(net.lastSettlement.reviewFeesPaidNative, 3n * BigInt(i + 1));
            assert.equal(balance(state, worker, 'LAB'), yes >= threshold ? 32n : 0n);
            break;
          }
        }
      }
    }
  }
});
