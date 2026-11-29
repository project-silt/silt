import assert from 'node:assert/strict';
import test from 'node:test';
import { Chain, DEFAULTS, auditSupply } from '../src/chain.mjs';
import { GRAINS, SUPPLY_CAP } from '../src/emission.mjs';
import { signData, transaction, wallet } from '../src/keys.mjs';
import { registrationQuote, registrationTermsAtHeight } from '../src/registration.mjs';

test('the v9 quote doubles immediately, then decays by produced height with a one-SILT floor', () => {
  assert.equal(DEFAULTS.protocol, 9);
  assert.equal(DEFAULTS.registrationDecaySeconds, 28_800);
  const s = {protocol: 9, height: 99, slot: 1234, config: DEFAULTS, launch: {openHeight: null},
    registration: {burned: 0n}};
  assert.throws(() => registrationQuote(s), /not opened/);
  s.launch.openHeight = 100;
  assert.deepEqual(registrationTermsAtHeight(s, 99), {
    floor: GRAINS, price: null, eligible: false, nextEligibleHeight: 100, nextEligiblePrice: GRAINS});
  assert.equal(registrationQuote(s), GRAINS);
  s.registration = {burned: GRAINS, lastHeight: 100, lastPrice: GRAINS};
  assert.equal(registrationQuote(s, {height: 100}), 2n * GRAINS);
  assert.equal(registrationQuote(s, {height: 101}), 1_999_895_834n);
  assert.equal(registrationQuote(s, {height: 100 + 4800}), 1_500_000_000n);
  assert.equal(registrationQuote(s, {height: 100 + 9600}), GRAINS);
  s.slot += 86_400;
  assert.equal(registrationQuote(s, {height: 100}), 2n * GRAINS);

  for (const [seconds, blocks] of [[3, 9600], [30, 960], [210, 138]]) {
    s.config = {...DEFAULTS, powTargetSeconds: seconds};
    for (const paid of [GRAINS, GRAINS + 1n, SUPPLY_CAP / 2n]) {
      s.registration = {burned: paid, lastHeight: 100, lastPrice: paid};
      for (const d of [0, 1, blocks - 1, blocks, 2 * blocks - 1, 2 * blocks, 10 * blocks]) {
        const numerator = paid * BigInt(2 * blocks - d);
        const terms = registrationTermsAtHeight(s, 100 + d);
        assert.equal(terms.eligible, true);
        assert.equal(terms.nextEligibleHeight, 100 + d);
        assert.equal(terms.nextEligiblePrice, terms.price);
        assert.ok(terms.price >= GRAINS && terms.price * BigInt(blocks) >= numerator);
        if (terms.price > GRAINS) assert.ok((terms.price - 1n) * BigInt(blocks) < numerator);
      }
    }
  }
});

test('v9 same-block registrations burn successive prices across owners and replay atomically', () => {
  const validator = wallet(9), other = wallet(9), dust = wallet(9);
  // An accelerated issuance fixture gives both registrants enough mature coins at height two.
  const config = {...DEFAULTS, powTargetSeconds: 3600, posTargetSeconds: 3600,
    activationHeight: 2, minReadyValidators: 1, minSelfBond: 1, minReadyStake: 1, powDifficulty: 1, powMaturity: 1};
  const genesis = {network: 'registration-v9', startTime: 0, config, allocations: [], bonds: []};
  const clock = () => 100_000_000;
  const journal = [];
  const chain = new Chain(genesis, clock);
  const ticks = config.posTargetSeconds / config.slotSeconds;
  const tx = (payer, nonce, call) => transaction(payer.privateKey, chain, nonce, call);
  function create(payer, nonce, subnet, maxBurn) {
    const call = {type: 'registerSubnet', subnet, policy: {kind: 'dot'}};
    if (maxBurn !== undefined) call.maxBurn = String(maxBurn);
    return tx(payer, nonce, call);
  }
  function commit(envelope) {
    chain.finalize(envelope);
    journal.push(envelope);
  }
  function certify(transactions) {
    const block = chain.propose(transactions, undefined, chain.state.slot + ticks);
    commit({block, signatures: [signData(validator.privateKey, 'block-vote', chain.check(block))]});
  }

  commit(chain.mine(validator.address, [], ticks));
  commit(chain.mine(validator.address, [
    tx(validator, 1, {type: 'bond', amount: '1'}),
    tx(validator, 2, {type: 'transfer', to: other.address, asset: 'SILT', amount: String(30n * GRAINS)}),
    tx(validator, 3, {type: 'transfer', to: dust.address, asset: 'SILT', amount: String(2n * GRAINS)}),
  ], 2 * ticks));
  assert.throws(() => certify([create(validator, 4, 'EARLY')]), /not opened/);
  certify([]);
  const initial = chain.state;
  // A stale maximum or an unfunded fee in the second transaction cannot leave the first burn committed.
  const first = create(validator, 4, 'FIRST');
  assert.throws(() => certify([first, create(other, 1, 'NEXT')]), /signed maximum/);
  assert.throws(() => certify([first, create(dust, 1, 'DUST', 2n * GRAINS)]), /insufficient SILT/);
  assert.deepEqual(chain.state, initial);

  const names = ['FIRST', 'NEXT', 'THIRD', 'FOURTH', 'FIFTH'];
  certify([first, create(other, 1, names[1], 2n * GRAINS), create(validator, 5, names[2], 4n * GRAINS),
    create(other, 2, names[3], 8n * GRAINS), create(validator, 6, names[4], 16n * GRAINS)]);
  const registered = chain.state;
  for (const [i, id] of names.entries()) {
    assert.equal(registered.subnets[id].born, registered.height);
    assert.equal(registered.subnets[id].registrationBurn, GRAINS << BigInt(i));
    assert.equal(registered.supply[id], 0n);
  }
  assert.equal(registered.registration.burned, 31n * GRAINS);
  assert.equal(registered.supply.SILT, registered.nativeMinted - 31n * GRAINS);
  assert.equal(registrationQuote(registered, {height: registered.height}), 32n * GRAINS);
  // With this fixture's eight-block reduction interval, one block cuts 2 SILT from the quote.
  assert.equal(registrationQuote(registered), 30n * GRAINS);
  certify([create(validator, 7, 'SIXTH', 30n * GRAINS)]);
  assert.equal(chain.state.registration.burned, 61n * GRAINS);
  auditSupply(chain.state);

  const replay = new Chain(structuredClone(genesis), clock);
  for (const envelope of journal) replay.finalize(envelope);
  assert.deepEqual(replay.state, chain.state);
});
