import assert from 'node:assert/strict';
import test from 'node:test';
import { NATIVE, credit } from '../src/common.mjs';
import { applyStake, initStake, rewardStake, snapshotStake, stakeHoldings } from '../src/stake.mjs';

const [a, b, c, d, e] = [1, 2, 3, 4, 5].map((n) => n.toString(16).padStart(64, '0'));

function initial(bonds = [[a, 20], [b, 10]]) {
  const state = { balances: {}, config: { minSelfBond: 10, unbondDelay: 3 } };
  for (const owner of [a, b, c, d, e]) credit(state, owner, NATIVE, 100n);
  initStake(state, bonds.map(([validator, value]) => ({ validator, amount: String(value) })));
  return state;
}

const balance = (state, owner) => state.balances[owner]?.[NATIVE] ?? 0n;
const delegate = (state, actor, validator, value, height = 1) =>
  applyStake(state, actor, { type: 'delegate', validator, amount: String(value) }, height);
const unbond = (state, actor, validator, value, height = 1) =>
  applyStake(state, actor, { type: 'unbond', validator, amount: String(value) }, height);

test('genesis bonds are funded, with distinct validators and a minimum', () => {
  const state = initial();
  assert.equal(balance(state, a), 80n);
  assert.equal(stakeHoldings(state), 30n);
  assert.throws(() => initial([]));
  assert.throws(() => initial([[a, 9]]));
  assert.throws(() => initial([[a, 20], [a, 10]]));
  assert.throws(() => initial([[a, 110]]));
  const unfunded = { balances: {}, config: state.config };
  credit(unfunded, a, NATIVE, 10n);
  assert.throws(() => initStake(unfunded, [
    { validator: a, amount: '10' }, { validator: b, amount: '10' },
  ]), /unfunded/);
  assert.equal(balance(unfunded, a), 10n);
});

test('validator exit releases third-party and own positions to their original owners', () => {
  const state = initial();
  delegate(state, c, a, 1);
  assert.equal(stakeHoldings(state), 31n);
  assert.throws(() => unbond(state, a, a, 11), /remaining self-bond/);
  unbond(state, a, a, 20);
  assert.deepEqual(snapshotStake(state).map((entry) => entry.validator), [b]);
  assert.throws(() => delegate(state, c, a, 1), /unknown validator/);
  assert.throws(() => unbond(state, b, b, 10), /last validator/);
  assert.throws(() => applyStake(state, a, { type: 'withdraw' }, 3), /no matured/);
  assert.equal(stakeHoldings(state), 31n);
  applyStake(state, a, { type: 'withdraw' }, 4);
  assert.equal(stakeHoldings(state), 11n);
  assert.equal(balance(state, c), 99n);
  applyStake(state, c, { type: 'withdraw' }, 4);
  assert.equal(balance(state, c), 100n);
  assert.equal(stakeHoldings(state), 10n);
  assert.throws(() => applyStake(state, c, { type: 'withdraw' }, 4), /no matured/);
});

test('independent withdrawal maturities and immediate vote-power removal', () => {
  const state = initial();
  delegate(state, c, a, 20);
  delegate(state, c, b, 20);
  unbond(state, c, a, 10, 2);
  unbond(state, c, b, 5, 2);
  unbond(state, c, a, 5, 3);
  assert.deepEqual(snapshotStake(state).map((entry) => entry.power), [25n, 25n]);
  assert.equal(stakeHoldings(state), 70n);
  applyStake(state, c, { type: 'withdraw' }, 5);
  assert.equal(balance(state, c), 75n);
  assert.equal(stakeHoldings(state), 55n);
  assert.throws(() => applyStake(state, c, { type: 'withdraw' }, 5), /no matured/);
  applyStake(state, c, { type: 'withdraw' }, 6);
  assert.equal(balance(state, c), 80n);
  assert.equal(stakeHoldings(state), 50n);
});

test('registration, self-bond and delegation require funded positive inputs', () => {
  const state = initial();
  assert.throws(() => applyStake(state, c, { type: 'bond', amount: '9' }, 1), /self-bond/);
  applyStake(state, c, { type: 'bond', amount: '10' }, 1);
  applyStake(state, c, { type: 'bond', amount: '1' }, 1);
  assert.throws(() => delegate(state, c, c, 1), /self-stake/);
  for (const value of ['0', '-5', '1.2']) assert.throws(() => delegate(state, d, c, value));
  assert.throws(() => delegate(state, d, c, 101));
  assert.throws(() => unbond(state, e, c, 1), /insufficient/);
  assert.equal(balance(state, d), 100n);
  assert.equal(snapshotStake(state)[2].power, 11n);
});

test('rewards use parent positions, including an owner delegated to multiple validators', () => {
  const state = initial();
  delegate(state, c, a, 10);
  delegate(state, c, b, 10);
  const snapshot = snapshotStake(state);
  unbond(state, a, a, 20, 2);
  const before = structuredClone(state);
  assert.equal(rewardStake(state, snapshot, [a, b], 11n), 11n);
  assert.deepEqual([a, b, c].map((id) => balance(state, id) - balance(before, id)), [5n, 2n, 4n]);
  assert.equal(rewardStake(before, snapshot, [b], 12n), 5n);
  assert.deepEqual([a, b, c].map((id) => balance(before, id)), [80n, 93n, 82n]);
  const after = structuredClone(state);
  assert.equal(rewardStake(state, snapshot, [a], 0n), 0n);
  assert.deepEqual(state, after);
  for (const invalid of [[a, a], [d], []]) assert.throws(() => rewardStake(state, snapshot, invalid, 1n));
  assert.deepEqual(state, after);
});

test('signer exclusion never reallocates another validator’s subsidy or fees', () => {
  const state = initial([[a, 50], [b, 30], [c, 11]]);
  delegate(state, d, a, 5);
  delegate(state, d, c, 8);
  delegate(state, e, b, 20);
  const snapshot = snapshotStake(state);
  // Different integer pots represent fees and issuance, apportioned separately.
  for (const pot of [1n, 4n, 19n, 100n, 51_000_003n]) {
    const solo = [a, b, c].map(validator => {
      const paidState = { balances: {} };
      const paid = rewardStake(paidState, snapshot, [validator], pot);
      return { validator, paidState, paid };
    });
    assert.equal(solo.reduce((sum, one) => sum + one.paid, 0n), pot);
    for (const roster of [[a, b], [b, c], [c, a], [a, b, c]]) {
      const earned = { balances: {} };
      const participants = solo.filter(one => roster.includes(one.validator));
      assert.equal(rewardStake(earned, snapshot, roster, pot),
        participants.reduce((sum, one) => sum + one.paid, 0n));
      for (const owner of [a, b, c, d, e]) {
        assert.equal(balance(earned, owner),
          participants.reduce((sum, one) => sum + balance(one.paidState, owner), 0n));
      }
    }
  }
});

test('integer payout agrees with successive highest quotients, including small subsidies and ties', () => {
  const owners = [a, b, c, d];
  const weights = [1n, 21n, 1n, 43n];
  const snapshot = [{
    validator: e, power: weights.reduce((total, weight) => total + weight, 0n),
    positions: owners.map((owner, i) => ({ owner, amount: weights[i] })),
  }];
  const expected = owners.map(() => 0n);
  for (let subsidy = 0n; subsidy <= 150n; subsidy++) {
    const state = { balances: {} };
    rewardStake(state, snapshot, [e], subsidy);
    assert.deepEqual(owners.map((id) => balance(state, id)), expected);
    let winner = 0;
    for (let i = 1; i < owners.length; i++) {
      if (weights[i] * (expected[winner] + 1n) > weights[winner] * (expected[i] + 1n)) winner = i;
    }
    expected[winner]++;
  }
  const state = { balances: {} };
  const huge = 10n ** 28n + 1n;
  rewardStake(state, snapshot, [e], huge);
  assert.equal(owners.reduce((sum, id) => sum + balance(state, id), 0n), huge);
});
