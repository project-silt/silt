import assert from 'node:assert/strict';
import test from 'node:test';
import { Chain, V7_DEFAULTS as DEFAULTS } from '../src/chain.mjs';
import { SUPPLY_CAP } from '../src/emission.mjs';
import { signData, transaction, wallet } from '../src/keys.mjs';
import { registrationQuote, registrationTermsAtHeight } from '../src/registration.mjs';
import { applySubnet } from '../src/subnets.mjs';

const owner = 'pq5_' + 'b'.repeat(96);
const open = 100;
const interval = 5760;

function fixture(powTargetSeconds = 30) {
  return {protocol: 7, slot: 1000, height: open - 1,
    launch: {openHeight: open}, config: {slotSeconds: 3, powTargetSeconds},
    registration: {burned: 0n}, subnets: {}, balances: {[owner]: {SILT: SUPPLY_CAP}},
    nativeMinted: SUPPLY_CAP, nativeBurned: 0n, supply: {SILT: SUPPLY_CAP}};
}

function register(state, subnet, maxBurn) {
  const action = {type: 'registerSubnet', subnet, policy: {kind: 'dot'}};
  if (maxBurn !== undefined) action.maxBurn = String(maxBurn);
  applySubnet(state, owner, action, state.height + 1);
  return state.subnets[subnet].registrationBurn;
}

test('v7 opens at one grain, applies every same-block burn and starts each subnet at zero', () => {
  const state = fixture();
  state.launch.openHeight = null;
  assert.throws(() => registrationQuote(state), /not opened/);
  assert.throws(() => register(state, 'VEC'), /not opened/);
  state.launch.openHeight = open;
  assert.equal(registrationQuote(state), 1n);
  assert.equal(registrationQuote(state, {height: open + interval * 1000}), 1n);
  assert.throws(() => registrationQuote(state, {slot: 1000}), /fields/);
  assert.throws(() => registrationQuote(state, {height: open - 1}), /height/);
  const names = ['VEC', 'EDIT', 'LAB', 'MATH', 'BIO', 'ART'];
  for (const [i, id] of names.entries()) {
    const expected = 1n << BigInt(i);
    assert.equal(registrationQuote(state), expected);
    assert.equal(register(state, id, i === 0 ? undefined : expected), expected);
    assert.equal(state.supply[id], 0n);
  }
  assert.equal(state.registration.burned, 63n);
  assert.equal(state.nativeBurned, 63n);
  assert.equal(state.supply.SILT, SUPPLY_CAP - 63n);
  assert.equal(state.balances[owner].SILT, state.supply.SILT);
  assert.equal(state.nativeMinted, SUPPLY_CAP);
  const before = structuredClone(state);
  assert.throws(() => register(state, 'NEW'), /signed maximum/);
  assert.throws(() => register(state, 'NEW', 63n), /signed maximum/);
  assert.throws(() => register(state, 'ART', 64n), /already registered/);
  assert.deepEqual(state, before);
});

test('small paid prices decay even when less than a single grain of the decline accrues per block', () => {
  const state = fixture();
  register(state, 'FIRST');
  const quoteAfter = elapsed => registrationQuote(state, {height: open + elapsed});
  assert.equal(quoteAfter(interval - 1), 2n);
  assert.equal(quoteAfter(interval), 1n);
  register(state, 'SECOND', 2n);
  assert.equal(quoteAfter(interval / 2 - 1), 4n);
  assert.equal(quoteAfter(interval / 2), 3n);
  assert.equal(quoteAfter(interval), 2n);
  assert.equal(quoteAfter(3 * interval / 2), 1n);
  state.slot += 2 * 365 * 24 * 60 * 60 / 3;
  assert.equal(registrationQuote(state), 4n);
  state.height = open + interval / 2 - 1;
  assert.equal(register(state, 'THIRD', 3n), 3n);
  const paidAt = state.height + 1;
  assert.equal(registrationQuote(state), 6n);
  assert.equal(registrationQuote(state, {height: paidAt + interval}), 3n);
  assert.equal(registrationQuote(state, {height: paidAt + 2 * interval}), 1n);
});

test('height reduction rounds a final rational price up once even above the safe-number range', () => {
  for (const [seconds, blocks] of [[3, 57600], [12, 14400], [30, interval], [75, 2304], [210, 823]]) {
    const state = fixture(seconds);
    for (const price of [1n, 2n, 32n, 9007199254740993n, SUPPLY_CAP / 2n]) {
      state.registration = {lastHeight: open, lastPrice: price, burned: price};
      const denominator = BigInt(blocks);
      for (const elapsed of [0, 1, Math.floor(blocks / 2), blocks - 1, blocks, 2 * blocks - 1, 2 * blocks]) {
        const numerator = price * BigInt(2 * blocks - elapsed);
        const {price: quoted, floor} = registrationTermsAtHeight(state, open + elapsed);
        assert.equal(floor, 1n);
        assert.ok(quoted * denominator >= numerator);
        if (quoted > floor) assert.ok((quoted - 1n) * denominator < numerator);
        else assert.ok(numerator <= denominator);
      }
    }
  }
});

test('a registration with one grain for the burn and no fee funds leaves a certified ledger intact', () => {
  const validator = wallet();
  const applicant = wallet();
  const config = {...DEFAULTS, activationHeight: 2, minReadyValidators: 1, minReadyStake: 1,
    minSelfBond: 1, powDifficulty: 1, powMaturity: 1};
  const genesis = {network: 'dust-registration', startTime: 0, config, allocations: [], bonds: []};
  const chain = new Chain(genesis, () => 1000);
  const tx = (payer, nonce, action) => transaction(payer.privateKey, chain.id, nonce, action);
  const register = subnet => ({type: 'registerSubnet', subnet, policy: {kind: 'dot'}});
  const certify = (txs, slot) => {
    const block = chain.propose(txs, undefined, slot);
    const signature = signData(validator.privateKey, 'block-vote', chain.check(block));
    chain.finalize({block, signatures: [signature]});
  };
  chain.finalize(chain.mine(validator.address, [], 10));
  chain.finalize(chain.mine(validator.address, [
    tx(validator, 1, {type: 'bond', amount: '1'}),
    tx(validator, 2, {type: 'transfer', to: applicant.address, asset: 'SILT', amount: '1'}),
  ], 20));
  assert.throws(() => certify([tx(validator, 3, register('EARLY'))], 30), /not opened/);
  certify([], 30);
  const handoff = chain.state;
  assert.equal(registrationQuote(handoff), 1n);
  assert.throws(() => certify([tx(applicant, 1, register('DUST'))], 40), /insufficient SILT/);
  assert.deepEqual(chain.state, handoff);
  certify([tx(validator, 3, register('DUST'))], 40);
  assert.equal(chain.state.registration.burned, 1n);
  assert.equal(chain.state.supply.SILT, chain.state.nativeMinted - 1n);
  assert.equal(chain.state.balances[applicant.address].SILT, 1n);
});
