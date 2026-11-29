import assert from 'node:assert/strict';
import test from 'node:test';
import { Chain, V8_DEFAULTS as DEFAULTS, auditSupply } from '../src/chain.mjs';
import { GRAINS, SUPPLY_CAP } from '../src/emission.mjs';
import { signData, transaction, wallet } from '../src/keys.mjs';
import { registrationQuote, registrationTermsAtHeight } from '../src/registration.mjs';
import { applySubnet } from '../src/subnets.mjs';

const firstOwner = 'pq5_' + '8'.repeat(96);
const secondOwner = 'pq5_' + '9'.repeat(96);
const opening = 100;
const cooldown = 7_200;
const reduction = 9_600;

function fixture(seconds = DEFAULTS.powTargetSeconds) {
  return {protocol: 8, slot: 1000, height: opening - 1, launch: {openHeight: opening},
    config: {...DEFAULTS, powTargetSeconds: seconds, posTargetSeconds: seconds}, registration: {burned: 0n}, subnets: {},
    balances: {[firstOwner]: {SILT: SUPPLY_CAP / 2n}, [secondOwner]: {SILT: SUPPLY_CAP / 2n}},
    nativeMinted: SUPPLY_CAP, nativeBurned: 0n, supply: {SILT: SUPPLY_CAP}};
}

function action(subnet, maxBurn = undefined) {
  const registration = {type: 'registerSubnet', subnet, policy: {kind: 'dot'}};
  if (maxBurn !== undefined) registration.maxBurn = String(maxBurn);
  return registration;
}

test('one SILT floor and a single global six-hour cooldown across accounts and tickers', () => {
  const s = fixture();
  assert.equal(DEFAULTS.registrationCooldownSeconds, 6 * 3600);
  s.launch.openHeight = null;
  assert.throws(() => registrationQuote(s), /not opened/);
  s.launch.openHeight = opening;
  assert.deepEqual(registrationTermsAtHeight(s, opening - 1), {
    floor: GRAINS, eligible: false, price: null, nextEligibleHeight: opening, nextEligiblePrice: GRAINS});
  assert.equal(registrationQuote(s), GRAINS);
  assert.throws(() => applySubnet(s, firstOwner, action('LOW', GRAINS - 1n), opening), /signed maximum/);
  assert.equal(registrationQuote(s), GRAINS);
  applySubnet(s, firstOwner, action('FIRST'), opening);
  s.height = opening;
  assert.equal(s.registration.burned, GRAINS);

  const earliest = opening + cooldown;
  const earliestPrice = 5n * GRAINS / 4n;
  const before = structuredClone(s);
  for (const h of [opening, opening + 1, earliest - 1]) {
    assert.deepEqual(registrationTermsAtHeight(s, h), {
      floor: GRAINS, eligible: false, price: null, nextEligibleHeight: earliest, nextEligiblePrice: earliestPrice});
    assert.throws(() => registrationQuote(s, {height: h}), /cooldown/);
    for (const owner of [firstOwner, secondOwner]) {
      assert.throws(() => applySubnet(s, owner, action('ANOTHER', 2n * GRAINS), h), /cooldown/);
    }
    assert.deepEqual(s, before);
  }
  s.slot += 3 * 86_400 / s.config.slotSeconds;
  assert.throws(() => registrationQuote(s), /cooldown/);
  assert.equal(registrationQuote(s, {height: earliest}), earliestPrice);
  assert.ok(registrationQuote(s, {height: opening + reduction - 1}) > GRAINS);
  assert.equal(registrationQuote(s, {height: opening + reduction}), GRAINS);

  s.height = earliest - 1;
  assert.throws(() => applySubnet(s, secondOwner, action('LOW', earliestPrice - 1n), earliest), /signed maximum/);
  assert.equal(registrationQuote(s), earliestPrice);
  applySubnet(s, secondOwner, action('SECOND', earliestPrice), earliest);
  assert.equal(s.registration.burned, GRAINS + earliestPrice);
  assert.equal(registrationQuote(s, {height: earliest + cooldown}), 1_562_500_000n);
  assert.equal(s.nativeMinted, SUPPLY_CAP);
});

test('one target day permits four immediate registrations or three at the one-SILT floor', () => {
  const blocksPerDay = 86_400 / DEFAULTS.posTargetSeconds;
  assert.equal(blocksPerDay, 28_800);
  for (const [spacing, expected] of [
    [cooldown, [GRAINS, 1_250_000_000n, 1_562_500_000n, 1_953_125_000n]],
    [reduction, [GRAINS, GRAINS, GRAINS]],
  ]) {
    const s = fixture();
    const burns = [];
    for (let h = opening; h < opening + blocksPerDay; h += spacing) {
      s.height = h - 1;
      const quote = registrationQuote(s);
      applySubnet(s, firstOwner, action('NET' + h, quote), h);
      burns.push(s.registration.lastPrice);
    }
    assert.deepEqual(burns, expected);
    assert.equal(s.registration.burned, expected.reduce((sum, burn) => sum + burn, 0n));
  }
});

test('block intervals round up across different targets and eligible prices round upward once in grains', () => {
  for (const [seconds, wait, interval] of [[3, cooldown, reduction], [12, 1800, 2400],
    [30, 720, 960], [210, 103, 138]]) {
    const s = fixture(seconds);
    for (const lastPrice of [GRAINS, GRAINS + 1n, 9007199254740993n]) {
      s.registration = {lastHeight: opening, lastPrice, burned: lastPrice};
      const first = registrationTermsAtHeight(s, opening + wait - 1);
      assert.equal(first.price, null);
      assert.equal(first.nextEligibleHeight, opening + wait);
      assert.equal(first.nextEligiblePrice, registrationQuote(s, {height: opening + wait}));
      for (const d of [wait, wait + 1, interval - 1, interval, 2 * interval - 1, 2 * interval]) {
        const numerator = lastPrice * BigInt(2 * interval - d);
        const q = registrationQuote(s, {height: opening + d});
        assert.ok(q >= GRAINS && q * BigInt(interval) >= numerator);
        if (q > GRAINS) assert.ok((q - 1n) * BigInt(interval) < numerator);
      }
    }
  }
});

function checkSignedBoundary(legacy) {
  const validator = wallet(), other = wallet(), dust = wallet();
  // Each produced block represents one target hour in this fixture.
  const config = {...DEFAULTS, protocol: 8, slotSeconds: 3, powTargetSeconds: 3600, posTargetSeconds: 3600,
    activationHeight: 2, minReadyValidators: 1, minSelfBond: 1, minReadyStake: 1, powDifficulty: 1, powMaturity: 1};
  if (legacy) delete config.registrationCooldownSeconds;
  const wait = legacy ? 48 : 6;
  const genesis = {network: 'registration-v8', startTime: 0, config, allocations: [], bonds: []};
  const chain = new Chain(genesis, () => 100_000_000);
  const blocks = [];
  const persist = envelope => {
    chain.finalize(envelope);
    blocks.push(envelope);
  };
  const ticks = config.posTargetSeconds / config.slotSeconds;
  const tx = (payer, nonce, call) => transaction(payer.privateKey, chain.id, nonce, call);
  function certify(txs = [], intervals = 1) {
    const block = chain.propose(txs, undefined, chain.state.slot + intervals * ticks);
    const id = chain.check(block);
    persist({block, signatures: [signData(validator.privateKey, 'block-vote', id)]});
  }
  persist(chain.mine(validator.address, [], ticks));
  persist(chain.mine(validator.address, [
    tx(validator, 1, {type: 'bond', amount: '1'}),
    tx(validator, 2, {type: 'transfer', to: other.address, asset: 'SILT', amount: String(10n * GRAINS)}),
    tx(validator, 3, {type: 'transfer', to: dust.address, asset: 'SILT', amount: String(GRAINS)}),
  ], 2 * ticks));
  assert.throws(() => certify([tx(validator, 4, action('EARLY'))]), /not opened/);
  certify();
  const initial = chain.state;
  assert.throws(() => certify([tx(dust, 1, action('NOFEE'))]), /insufficient SILT/);
  assert.throws(() => certify([tx(validator, 4, action('FIRST')), tx(other, 1, action('RACE', 2n * GRAINS))]), /cooldown/);
  assert.deepEqual(chain.state, initial);

  certify([tx(validator, 4, action('FIRST'))]);
  const after = chain.state;
  const h = after.height;
  const next = tx(other, 1, action('NEXT', 1_250_000_000n));
  assert.throws(() => certify([next], 72), /cooldown/); // even a three-day slot gap yields just one new height
  assert.deepEqual(chain.state, after);
  while (chain.height < h + wait - 2) certify();
  assert.throws(() => certify([next]), /cooldown/);
  certify();
  const eligible = chain.state;
  assert.throws(() => certify([tx(other, 1, action('NEXT'))]), /signed maximum/);
  assert.deepEqual(chain.state, eligible);
  certify([next]);
  assert.equal(chain.height, h + wait);
  assert.equal(chain.state.registration.lastHeight, h + wait);
  assert.equal(chain.state.registration.burned, 2_250_000_000n);
  assert.equal(chain.state.supply.SILT, chain.state.nativeMinted - chain.state.registration.burned);
  auditSupply(chain.state);

  const replay = new Chain(structuredClone(genesis), () => 100_000_000);
  for (const envelope of blocks) replay.finalize(envelope);
  assert.deepEqual(replay.state, chain.state);
}

test('signed failed blocks preserve availability, fees and burns, even when the same block has two registrations', () => {
  checkSignedBoundary(false);
});

test('signed v8 genesis omitting the cooldown retains the two-day boundary and replays with its original terms', () => {
  checkSignedBoundary(true);
});
