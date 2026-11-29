import assert from 'node:assert/strict';
import test from 'node:test';
import { ERA_SECONDS, GRAINS, SUPPLY_CAP, scheduled, slotAllowance } from '../src/emission.mjs';

test('one-second slots retain the fractional grain and every supported cadence totals 50 tokens per 600 seconds', () => {
  assert.deepEqual([0, 1, 2].map(i => slotAllowance(i, 1)),
    [83_333_333n, 83_333_333n, 83_333_334n]);
  assert.equal(slotAllowance(0, 3), GRAINS / 4n);
  assert.equal(slotAllowance(0, 6), GRAINS / 2n);
  assert.equal(slotAllowance(0, 12), GRAINS);
  for (const duration of [1, 3, 6, 12, 60, 600]) {
    let total = 0n;
    for (let i = 0; i < 600 / duration; i++) total += slotAllowance(i, duration);
    assert.equal(total, 50n * GRAINS);
  }
});

test('early and late halving boundaries match Bitcoin-style rates at nine decimals', () => {
  assert.equal(ERA_SECONDS, 126_000_000n);
  assert.equal(SUPPLY_CAP, 21_000_000_000_000_000n);
  assert.ok(SUPPLY_CAP > BigInt(Number.MAX_SAFE_INTEGER));
  const perEra = ERA_SECONDS / 12n;
  for (let k = 0n; k < 55n; k++) {
    const denominator = 1n << k;
    const start = k * ERA_SECONDS;
    // Compute the cumulative value from the elapsed side of the geometric sum.
    const expected = SUPPLY_CAP * (denominator - 1n) / denominator;
    assert.equal(scheduled(start), expected);
    if (k < 10n) assert.equal(slotAllowance(k * perEra, 12), GRAINS / denominator);
  }
  assert.equal(scheduled(ERA_SECONDS), 10_500_000n * GRAINS);
  assert.equal(scheduled(2n * ERA_SECONDS), 15_750_000n * GRAINS);
});

test('an eleven-second slot straddling a halving receives both rates with cumulative rounding', () => {
  const k = ERA_SECONDS / 11n;
  const left = ERA_SECONDS - k * 11n;
  const right = 11n - left;
  assert.ok(left > 0n && right > 0n);
  const fullFirstEra = 10_500_000n * GRAINS;
  const startEntitlement = (ERA_SECONDS - left) * GRAINS / 12n;
  const endEntitlement = fullFirstEra + right * GRAINS / 24n;
  assert.equal(slotAllowance(k, 11), endEntitlement - startEntitlement);
});

test('cumulative rounding remains within one grain of the ideal curve throughout every era', () => {
  for (let k = 0n; k < 55n; k++) {
    const scale = 1n << k;
    for (const offset of [1n, 37n, ERA_SECONDS / 3n, ERA_SECONDS / 2n, ERA_SECONDS - 1n]) {
      const denominator = scale * 2n * ERA_SECONDS;
      const idealNumerator = SUPPLY_CAP * ((scale - 1n) * 2n * ERA_SECONDS + offset);
      const released = scheduled(k * ERA_SECONDS + offset);
      const difference = idealNumerator - released * denominator;
      assert.ok(difference >= 0n && difference < denominator);
    }
  }
});

test('a finalized slot receives only its own allowance regardless of prior participation', () => {
  // Miss slots 1 and 2. Slot 3 receives a single second, including only that
  // second's own rounding carry. The two missed allowances permanently lapse.
  const earned = slotAllowance(0, 1) + slotAllowance(3, 1);
  assert.equal(earned, 166_666_666n);
  assert.equal(scheduled(4) - earned, slotAllowance(1, 1) + slotAllowance(2, 1));
});

test('genesis clips gross issuance exactly, including a last grain and a fully allocated genesis', () => {
  const genesis = SUPPLY_CAP - GRAINS - 1n;
  assert.equal(slotAllowance(0, 12, genesis), GRAINS);
  assert.equal(slotAllowance(1, 12, genesis), 1n);
  assert.equal(slotAllowance(2, 12, genesis), 0n);
  assert.equal(slotAllowance(2, 12, SUPPLY_CAP), 0n);
  assert.equal(slotAllowance(54n * ERA_SECONDS, 1, genesis), 0n);
  // An ordinary small genesis leaves early issuance unchanged.
  assert.equal(slotAllowance(0, 12, 100n * GRAINS), GRAINS);
});

test('cumulative issuance ends at exactly 21 million tokens and remains there for arbitrary ages', () => {
  const finish = 55n * ERA_SECONDS;
  assert.equal(scheduled(finish - 1n), SUPPLY_CAP - 1n);
  assert.equal(slotAllowance(finish - 1n, 1), 1n);
  assert.equal(scheduled(finish), SUPPLY_CAP);
  assert.equal(slotAllowance(finish, 1), 0n);
  assert.equal(scheduled(1n << 1024n), SUPPLY_CAP);
  // A single long interval gives the same cap as all of its short subintervals.
  assert.equal(slotAllowance(0, finish + 1n), SUPPLY_CAP);
});

test('negative, fractional and inexact numeric input is rejected before arithmetic', () => {
  for (const bad of [-1, -1n, 1.5, '12', undefined, Number.MAX_SAFE_INTEGER + 1]) {
    assert.throws(() => scheduled(bad), /exact integer/);
  }
  assert.throws(() => slotAllowance(0, 0), /invalid emission/);
  assert.throws(() => slotAllowance(0, 3, SUPPLY_CAP + 1n), /genesis supply/);
  assert.throws(() => slotAllowance(-1, 12), /slot index/);
});
