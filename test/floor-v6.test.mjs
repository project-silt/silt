import assert from 'node:assert/strict';
import test from 'node:test';
import { GRAINS } from '../src/emission.mjs';
import { registrationQuote, registrationTermsAtSlot } from '../src/registration.mjs';
import { applySubnet } from '../src/subnets.mjs';

const YEAR = 365 * 24 * 3600;
const WINDOW = 48 * 3600;
const owner = 'pq5_' + 'a'.repeat(96);
const openingSlot = 90;

function fixture(seconds = 3) {
  const supply = 1000n * GRAINS;
  return {protocol: 6, slot: openingSlot, height: 15,
    launch: {openSlot: openingSlot}, config: {slotSeconds: seconds},
    registration: {burned: 0n}, subnets: {}, balances: {[owner]: {SILT: supply}},
    nativeBurned: 0n, supply: {SILT: supply}};
}

function register(state, subnet, maxBurn) {
  const action = {type: 'registerSubnet', subnet, policy: {kind: 'dot'}};
  if (maxBurn !== undefined) action.maxBurn = String(maxBurn);
  return applySubnet(state, owner, action, state.height + 1);
}

test('the v6 opening floor descends between annual milestones and stops at one SILT', () => {
  for (const seconds of [1, 3, 6, 12]) {
    const state = fixture(seconds);
    for (const [age, expected] of [[0, 10n * GRAINS], [YEAR / 2, 7_500_000_000n],
      [YEAR, 5n * GRAINS], [2 * YEAR, 2_500_000_000n], [3 * YEAR, 1_250_000_000n],
      [4 * YEAR, GRAINS], [100 * YEAR, GRAINS]]) {
      const slot = openingSlot + age / seconds;
      assert.deepEqual(registrationTermsAtSlot(state, slot), {floor: expected, price: expected});
    }
    assert.equal(registrationQuote(state), registrationQuote(state, {slot: state.slot + 1}));
    assert.throws(() => registrationQuote(state, state.height + 1), /record/);
    assert.throws(() => registrationQuote(state, {slot: -1}), /quote slot/);
    assert.throws(() => registrationQuote(state, {slot: state.slot, height: 23}), /fields/);
  }
});

test('new subnets open after the certified handoff; each distinct ticker starts with zero supply', () => {
  const state = fixture();
  state.slot = openingSlot - 1;
  state.launch.openSlot = null;
  assert.throws(() => registrationQuote(state), /not opened/);
  assert.throws(() => register(state, 'INK'), /not opened/);
  state.launch.openSlot = openingSlot;
  assert.throws(() => register(state, 'INK'), /not opened/);
  assert.equal(registrationQuote(state), 10n * GRAINS);
  assert.throws(() => registrationQuote(state, {slot: state.slot}), /invalid registration quote slot/);
  state.slot++;
  const paid = registrationTermsAtSlot(state, state.slot).floor;
  assert.equal(paid, 10n * GRAINS);
  assert.equal(registrationQuote(state), 9_999_999_525n); // Three seconds into the first descending year.
  const names = ['VEC', 'EDIT', 'MATH', 'BIO', 'MEDIA', 'LAB999'];
  for (const id of names) register(state, id, 4n * paid);
  const burns = names.map(id => state.subnets[id].registrationBurn);
  assert.deepEqual(burns, [paid, 2n * paid, 4n * paid, 4n * paid, 4n * paid, 4n * paid]);
  const total = burns.reduce((a, b) => a + b, 0n);
  assert.equal(state.registration.burned, total);
  assert.equal(state.nativeBurned, total);
  assert.equal(state.balances[owner].SILT, state.supply.SILT);
  for (const id of names) assert.equal(state.supply[id], 0n);
  assert.throws(() => register(state, 'BIO'), /already registered/);
  assert.equal(state.registration.burned, total);
});

test('congestion halves its gap to the current floor in 24 hours, vanishing at 48 hours', () => {
  const state = fixture();
  state.slot += 4 * YEAR / 3;
  register(state, 'NON');
  const origin = state.slot;
  assert.equal(registrationQuote(state, {slot: origin}), 2n * GRAINS);
  assert.equal(registrationQuote(state, {slot: origin + WINDOW / 6}), 1_500_000_000n);
  assert.equal(registrationQuote(state, {slot: origin + WINDOW / 3}), GRAINS);

  state.slot += WINDOW / 6; // 24 hours later, 1.5 SILT is actually burned.
  register(state, 'TWO', 1_500_000_000n);
  assert.equal(state.subnets.TWO.registrationBurn, 1_500_000_000n);
  assert.equal(registrationQuote(state, {slot: state.slot}), 3n * GRAINS);
  register(state, 'TRE', 3n * GRAINS);
  assert.equal(registrationQuote(state, {slot: state.slot}), 4n * GRAINS);
  assert.equal(registrationQuote(state, {slot: state.slot + WINDOW / 6}), 2_500_000_000n);
  state.slot += WINDOW / 3;
  assert.equal(registrationQuote(state, {slot: state.slot}), GRAINS);
  register(state, 'FOR');
  assert.equal(state.subnets.FOR.registrationBurn, GRAINS);
});

test('a 30-second PoS wallet quote selects the next tradable block on a three-second clock', () => {
  const state = fixture();
  state.config.posTargetSeconds = 30;
  state.slot = openingSlot - 10;
  assert.equal(registrationQuote(state), 10n * GRAINS);
  state.slot = openingSlot;
  register(state, 'FIRST');
  assert.throws(() => registrationQuote(state, {slot: openingSlot + 1}), /scheduled PoS slot/);
  assert.equal(registrationQuote(state), registrationTermsAtSlot(state, openingSlot + 10).price);
});

test('active surcharge scales with the descending base and rounds upward once in grains', () => {
  const state = fixture();
  state.slot += YEAR / 3 - 2;
  register(state, 'ONE');
  const first = state.registration.lastSlot;
  let previous = 100n * GRAINS;
  for (let advance = 0; advance <= WINDOW / 3; advance += 7) {
    const {floor, price} = registrationTermsAtSlot(state, first + advance);
    const numerator = floor * BigInt(2 * WINDOW - advance * 3);
    assert.ok(price * BigInt(WINDOW) >= numerator && (price - 1n) * BigInt(WINDOW) < numerator);
    assert.ok(price <= previous);
    previous = price;
  }
  const nextSlot = first + 2; // annual boundary
  const quoted = registrationQuote(state, {slot: nextSlot});
  state.slot = nextSlot;
  const before = structuredClone(state);
  assert.throws(() => register(state, 'TWO'), /signed maximum/);
  assert.throws(() => register(state, 'TWO', quoted - 1n), /signed maximum/);
  assert.deepEqual(state, before);
  register(state, 'TWO', quoted);
  assert.equal(state.subnets.TWO.registrationBurn, quoted);
});
