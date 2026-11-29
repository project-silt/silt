import assert from 'node:assert/strict';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { Chain, LEGACY_DEFAULTS, MAX_TXS, auditSupply } from '../src/chain.mjs';
import { balance, digest, subsidy } from '../src/common.mjs';
import { transaction, legacyWallet as wallet } from '../src/keys.mjs';
import { LocalVoter } from '../src/voter.mjs';
import { registrationQuote } from '../src/registration.mjs';
import { contentHash } from '../src/work.mjs';
import { enrollValidator, enrollmentContext } from '../src/genesis.mjs';
import { getServiceOffer, serviceOrderId } from '../src/services.mjs';

function setup(t, options = {}) {
  const directory = mkdtempSync(join(tmpdir(), 'silt-chain-test-'));
  t.after(() => rmSync(directory, {recursive: true, force: true}));
  const validators = Array.from({length: 4}, wallet);
  const [alice, bob] = [wallet(), wallet()];
  const genesis = {
    network: 'test', startTime: 1_000_000,
    config: {...LEGACY_DEFAULTS, nativeReward: 4, nativeHalving: 100, minSelfBond: 10,
      unbondDelay: 2, activation: 7, registrationFloor: 9, registrationBump: 9, registrationDecayBlocks: 4,
      txFee: 4, ...options.config},
    allocations: [...validators.map(v => ({owner: v.address, amount: '200'})),
      {owner: alice.address, amount: options.alice ?? '1000'}],
    bonds: validators.map(v => ({validator: v.address, amount: '100'})),
  };
  if (options.legacy) {
    delete genesis.config.protocol;
    for (const key of ['registrationFloor', 'registrationBump', 'registrationDecayBlocks']) delete genesis.config[key];
    genesis.config.registrationBond = 9;
  } else {
    const context = enrollmentContext(genesis);
    genesis.bonds = validators.map(v => enrollValidator(v.privateKey, context, '100'));
  }
  const chain = new Chain(genesis);
  let slot = 0;
  function clock() { return genesis.startTime + slot * genesis.config.slotSeconds; }
  const voters = new Map([...validators, alice].map(v => [v.address, new LocalVoter(v.privateKey, directory, clock)]));
  function commit(txs = [], selected = validators, advance = 1) {
    slot += advance;
    const block = chain.propose(txs, selected.map(v => v.address), slot);
    const signatures = block.signers.map(who => voters.get(who).vote(chain, block));
    const envelope = {block, signatures};
    chain.finalize(envelope);
    return envelope;
  }
  function tx(key, action, nonce = chain.nonce(key.address)) {
    return transaction(key.privateKey, chain.id, nonce, action);
  }
  return {genesis, chain, validators, alice, bob, directory, commit, tx};
}

const send = (to, amount) => ({type: 'transfer', asset: 'SILT', to, amount});
const register = {type: 'registerSubnet', subnet: 'VEC', policy: {kind: 'dot'}};

test('activation counts only earned subsidies in the finalized parent; missing fee shares burn', t => {
  const {chain, validators, alice, bob, commit, tx} = setup(t);
  const three = validators.slice(1);
  const tooEarly = () => chain.check(chain.propose([tx(alice, register)], undefined, chain.height + 1));
  assert.throws(tooEarly, /registration has not opened/);
  commit([tx(alice, send(bob.address, '8'))], three);
  assert.equal(chain.state.nativeMinted, 3n);
  assert.equal(chain.state.nativeBurned, 1n);
  assert.equal(chain.state.supply.SILT, 1802n);
  commit([], three);
  assert.equal(chain.state.nativeMinted, 6n);
  assert.throws(tooEarly, /registration has not opened/);
  commit();
  commit([tx(alice, register)]);
  assert.equal(chain.state.subnets.VEC.registrationBurn, 9n);
  assert.equal(chain.state.registration.burned, 9n);
  assert.equal(chain.state.nativeBurned, 10n);
  assert.equal(chain.state.supply.VEC, 0n);
  auditSupply(chain.state);
});

test('invalid transaction, nonce, foreign chain or certificate leaves the complete parent intact', t => {
  const {chain, genesis, validators, alice, bob, tx, commit} = setup(t);
  const good = tx(alice, send(bob.address, '8'));
  const parent = chain.state;
  const wrong = {...good, body: {...good.body, actor: bob.address}};
  const block = txs => chain.propose(txs, undefined, 1);
  assert.throws(() => chain.check(block([wrong])), /signature/);
  assert.throws(() => chain.check(block([good, good])), /nonce/);
  assert.throws(() => chain.check(block([good, tx(alice, send(bob.address, '9999'), 2)])), /insufficient/);
  const foreign = {...genesis, network: 'other'};
  foreign.bonds = validators.map(v => enrollValidator(v.privateKey, enrollmentContext(foreign), '100'));
  const other = new Chain(foreign);
  assert.throws(() => other.check(other.propose([good], undefined, 1)), /another chain/);
  assert.throws(() => chain.check(chain.propose([], validators.slice(0, 2).map(v => v.address), 1)), /two-thirds/);
  assert.throws(() => chain.check(chain.propose([], Array(4).fill(validators[0].address), 1)), /unique/);
  assert.throws(() => chain.finalize({block: block([good]), signatures: []}), /certificate/);
  assert.deepEqual(chain.state, parent);
  const envelope = commit([good]);
  const replay = new Chain(genesis);
  const invalid = {...envelope, signatures: envelope.signatures.toReversed()};
  assert.throws(() => replay.finalize(invalid), /signature/);
  assert.deepEqual(replay.state, parent);
  replay.finalize(envelope);
  assert.deepEqual(replay.state, chain.state);
  assert.throws(() => replay.finalize(envelope), /parent/);
});

test('parent stake determines voting power even during validator entry or exit', t => {
  const {chain, alice, validators, tx, commit} = setup(t);
  const newBond = tx(alice, {type: 'bond', amount: '800'});
  assert.throws(() => chain.check(chain.propose([newBond], [alice.address], 1)), /active/);
  commit([newBond]);
  // 800 / 1200 is exactly two thirds.
  assert.throws(() => chain.check(chain.propose([], [alice.address], 2)), /two-thirds/);
  commit([tx(alice, {type: 'unbond', amount: '800', validator: alice.address})], [alice, validators[0]]);
  assert.throws(() => chain.check(chain.propose([], [alice.address, validators[0].address], 3)), /active/);
  commit();
});

test('a delegator with no liquid funds can pay the withdrawal fee from matured stake', t => {
  const {chain, validators, alice, tx, commit} = setup(t, {alice: '28'});
  const validator = validators[0].address;
  commit([tx(alice, {type: 'delegate', validator, amount: '20'})]);
  commit([tx(alice, {type: 'unbond', validator, amount: '20'})], validators.slice(1));
  assert.equal(balance(chain.state, alice.address, 'SILT'), 0n);
  const withdraw = tx(alice, {type: 'withdraw'});
  assert.throws(() => chain.check(chain.propose([withdraw], undefined, 3)), /matured/);
  commit();
  commit([withdraw]);
  assert.equal(balance(chain.state, alice.address, 'SILT'), 16n);
});

test('a fully committed bidder can pay to cancel from returned collateral', t => {
  const {chain, validators, alice, tx, commit} = setup(t, {alice: '28'});
  commit();
  commit();
  commit([tx(validators[0], register)]);
  commit([tx(alice, {type: 'order', asset: 'VEC', side: 'buy', quantity: '3', price: '8'})]);
  assert.equal(balance(chain.state, alice.address, 'SILT'), 0n);
  commit([tx(alice, {type: 'cancel', asset: 'VEC', id: '1'})]);
  assert.equal(balance(chain.state, alice.address, 'SILT'), 20n);
  assert.equal(chain.state.exchange.VEC.buy.length, 0);
});

test('protocol two replays the native reviewer fee used before token-only reviewer pay', t => {
  const {chain, validators, alice, bob, tx, commit} = setup(t, {config: {protocol: 2}});
  commit();
  commit();
  const asset = 'EDIT', artifact = digest('document');
  commit([tx(alice, {type: 'registerSubnet', subnet: asset, policy: {kind: 'review',
    rules: 'rules', rulesHash: contentHash('rules'), reviewers: [bob.address], threshold: 1}})]);
  commit([tx(alice, {type: 'openTask', subnet: asset, worker: validators[0].address, deadline: 7,
    bounty: '0', spec: {briefHash: digest('brief'), reviewFeeNative: '10'}})]);
  commit([tx(validators[0], {type: 'submitWork', subnet: asset, task: 1, result: artifact})]);
  assert.equal(balance(chain.state, bob.address, 'SILT'), 0n);
  commit([tx(bob, {type: 'voteWork', subnet: asset, task: 1, result: artifact, approve: true})]);
  assert.equal(balance(chain.state, bob.address, 'SILT'), 6n);
});

test('vote locks survive voter restart and refuse a conflicting or partial record', t => {
  const {chain, genesis, validators, directory, alice, bob, tx} = setup(t);
  const block = chain.propose([], undefined, 1);
  const key = validators[0].privateKey;
  let seconds = genesis.startTime;
  const restart = () => new LocalVoter(key, directory, () => seconds);
  assert.throws(() => restart().vote(chain, block), /clock slot/);
  seconds += genesis.config.slotSeconds;
  const sig = restart().vote(chain, block);
  assert.equal(restart().vote(chain, block), sig);
  const different = chain.propose([tx(alice, send(bob.address, '1'))], undefined, 1);
  assert.throws(() => restart().vote(chain, different), /vote record/);
  seconds += genesis.config.slotSeconds;
  assert.throws(() => restart().vote(chain, block), /clock slot/);
  const atLaterSlot = chain.propose([], undefined, 2);
  assert.throws(() => restart().vote(chain, atLaterSlot), /vote record/);
  const record = join(directory, [chain.id, validators[1].address, 1, 'vote'].join('.'));
  writeFileSync(record, '');
  assert.throws(() => new LocalVoter(validators[1].privateKey, directory, () => seconds)
    .vote(chain, atLaterSlot), /incomplete vote record/);
});

test('JSON replay matches full state across missed slots, rotating quorums and terminal halvings', t => {
  const {chain, genesis, validators, alice, bob, commit, tx} = setup(t,
    {config: {nativeReward: 16, nativeHalving: 2}});
  const other = new Chain(JSON.parse(JSON.stringify(genesis)));
  const reverseKeys = value => {
    if (Array.isArray(value)) return value.map(reverseKeys);
    if (value && typeof value === 'object') return Object.fromEntries(
      Object.entries(value).reverse().map(([k, v]) => [k, reverseKeys(v)]));
    return value;
  };
  for (let i = 0; i < 32; i++) {
    const subset = validators.filter((_, j) => i % 5 !== j);
    const envelope = commit([tx(alice, send(bob.address, '1'))], subset, (i % 3) + 1);
    other.finalize(reverseKeys(JSON.parse(JSON.stringify(envelope))));
    assert.deepEqual(other.state, chain.state);
    auditSupply(chain.state);
    if (chain.height > 10) assert.equal(subsidy(16, 2, chain.height - 1), 0n);
  }
  assert.equal(balance(chain.state, bob.address, 'SILT'), 32n);
});

test('legacy unlock and halving boundaries use consecutive finalized heights', () => {
  const {activation, nativeHalving, nativeReward} = LEGACY_DEFAULTS;
  assert.equal(activation, 1_000_000 * 1_000_000);
  assert.equal(activation / nativeReward, 1_000_000);
  assert.ok(activation / nativeReward < nativeHalving);
  assert.equal(subsidy(nativeReward, nativeHalving, nativeHalving - 1), 1_000_000n);
  assert.equal(subsidy(nativeReward, nativeHalving, nativeHalving), 500_000n);
  assert.equal(subsidy(nativeReward, nativeHalving, nativeHalving * 20), 0n);
});

test('genesis parameters and wire limits fail closed', t => {
  const {chain, genesis, alice, tx} = setup(t);
  assert.throws(() => new Chain({...genesis, config: {...genesis.config, protocol: 10}}), /unsupported protocol/);
  assert.throws(() => new Chain({...genesis, config: {...genesis.config, activation: 10_000}}), /unreachable/);
  assert.throws(() => new Chain({...genesis, bonds: []}), /genesis/);
  assert.throws(() => chain.check(chain.propose(Array(MAX_TXS + 1).fill(null), undefined, 1)), /count limit/);
  assert.throws(() => chain.check(chain.propose([tx(alice, {type: 'x'.repeat(17_000)})], undefined, 1)), /size limit/);
  assert.throws(() => digest({nonce: Number.MAX_SAFE_INTEGER + 1}), /exact integer/);
  const snapshot = chain.state;
  snapshot.balances[alice.address].SILT++;
  assert.throws(() => auditSupply(snapshot), /supply mismatch/);
  assert.equal(balance(chain.state, alice.address, 'SILT'), 1000n);
});

test('legacy ledgers reject v3 fee authorizations on otherwise valid transfers', t => {
  for (const options of [{legacy:true}, {config:{protocol:2}}]) {
    const {chain, alice, bob} = setup(t, options);
    const action = send(bob.address, '5');
    const nativeTx = transaction(alice.privateKey, chain.id, 1, action);
    chain.check(chain.propose([nativeTx], undefined, 1));
    const fee = {asset:'VEC', minPrice:'4', maxTokens:'1', validUntil:1};
    const bookTx = transaction(alice.privateKey, chain.id, 1, action, fee);
    assert.throws(() => chain.check(chain.propose([bookTx], undefined, 1)), /fields/);
  }
});

test('successive registrations burn immediately, decay by height and obey the signed ceiling', t => {
  const {chain, alice, commit, tx} = setup(t);
  commit();
  commit();
  const two = {...register, subnet: 'TWO'};
  const next = chain.nonce(alice.address);
  const parent = chain.state;
  const candidate = actions => chain.propose(actions, undefined, 3);
  assert.throws(() => chain.check(candidate([tx(alice, register), tx(alice, two, next + 1)])), /signed maximum/);
  assert.deepEqual(chain.state, parent);
  commit([tx(alice, register), tx(alice, {...two, maxBurn: '18'}, next + 1)]);
  const state = chain.state;
  assert.equal(state.supply.SILT, parent.supply.SILT + 4n - 27n);
  assert.equal(state.registration.burned, 27n);
  assert.equal(state.nativeMinted, 12n);
  assert.deepEqual([3, 4, 7, 10, 11, 23].map(h => registrationQuote(state, h)),
    [27n, 25n, 18n, 12n, 9n, 9n]);
  assert.equal(registrationQuote(state), 25n);
  const bad = tx(alice, { ...register, subnet: 'BAD', maxBurn: '24' });
  assert.throws(() => chain.check(chain.propose([bad], undefined, 35)), /signed maximum/);
  commit([tx(alice, {...register, subnet: 'NEW', maxBurn: '25'})], undefined, 32);
  assert.equal(chain.state.registration.burned, 52n); // skipped slots did not decay the price
  auditSupply(chain.state);
});

test('a fee shortfall rolls back a registration burn and pending price increase', t => {
  const {chain, alice, tx, commit} = setup(t, {alice: '10'});
  commit();
  commit();
  const parent = chain.state;
  assert.throws(() => chain.check(chain.propose([tx(alice, register)], undefined, 3)), /insufficient/);
  assert.deepEqual(chain.state, parent);
  assert.equal(registrationQuote(chain.state), 9n);
});

test('old unversioned genesis keeps registration collateral, hash-only rules and its original instruction set', t => {
  const {chain, alice, bob, tx, commit} = setup(t, {legacy: true});
  commit();
  commit();
  const oldReview = {kind: 'review', rulesHash: contentHash('archived rules'), reviewers: [bob.address], threshold: 1};
  commit([tx(alice, {...register, policy: oldReview})]);
  assert.equal(chain.state.subnets.VEC.bond, 9n);
  assert.equal(chain.state.nativeBurned, 0n);
  assert.equal(chain.state.supply.SILT, chain.state.genesisSupply + chain.state.nativeMinted);
  for (const action of [{type:'freezeSubnet', subnet:'VEC', version:1}, {type:'publishService'},
    {...register, subnet:'NEW', split:{miners:5000, validators:5000, owner:0}}]) {
    assert.throws(() => chain.check(chain.propose([tx(alice, action)], undefined, 4)));
  }
});

test('a subnet-only customer recovers a sponsored purchase on the certified chain after provider closure', t => {
  const {chain, validators, alice, bob, tx, commit} = setup(t);
  const provider = validators[0], listing = {subnet: 'VEC', service: 'delivery'};
  commit();
  commit();
  commit([tx(alice, register), tx(alice, {type: 'openTask', subnet: 'VEC', worker: alice.address,
    deadline: 6, bounty: '0', spec: {left:[2], right:[1]}}, 2)]);
  commit([
    tx(alice, {type: 'submitWork', subnet: 'VEC', task: 1, result: '2'}),
    tx(alice, {type: 'transfer', asset: 'VEC', to: bob.address, amount: '2'}, 4),
    tx(provider, {type: 'publishService', ...listing, terms: 'One item', endpoint: 'local:delivery',
      unitPrice: '2', settlement: 'buyerReceipt', deliveryBlocks: 1, sponsorFees: 2}),
  ]);
  const offer = getServiceOffer(chain.state, 'VEC', provider.address, 'delivery');
  const order = serviceOrderId(chain.id, bob.address, 1, offer.hash);
  const buy = {type:'buyService', ...listing, provider: provider.address, offerHash: offer.hash,
    requests:[contentHash('item')], sponsored:true};
  const fee = {asset:'VEC', minPrice:'1', maxTokens:'1', validUntil:8};
  const sponsoredAndBook = action => transaction(bob.privateKey, chain.id, chain.nonce(bob.address), action, fee);
  assert.throws(() => chain.check(chain.propose([sponsoredAndBook(buy)], undefined, 5)), /already sponsored/);
  commit([tx(bob, buy)]);
  assert.equal(balance(chain.state, bob.address, 'VEC'), 0n);
  commit([tx(provider, {type:'closeService', ...listing})]);
  const parent = chain.state;
  assert.throws(() => chain.check(chain.propose([sponsoredAndBook({type:'refundService', order})], undefined, 7)),
    /already sponsored/);
  assert.deepEqual(chain.state, parent);
  commit([tx(bob, {type:'refundService', order})], validators.slice(1));
  const final = chain.state;
  assert.equal(balance(final, bob.address, 'SILT'), 0n);
  assert.equal(balance(final, bob.address, 'VEC'), 2n);
  assert.equal(final.services.orders[order].status, 'refunded');
  assert.equal(final.nativeBurned - parent.nativeBurned, 1n);
  auditSupply(final);
});

test('subnet-only validator pays the fee from its newly earned EDIT and stays at zero SILT', t => {
  const {chain, genesis, alice, bob, validators, commit, tx} = setup(t);
  const replay = new Chain(genesis);
  const record = (...args) => replay.finalize(commit(...args));
  const [worker, bidder] = validators;
  const artifact = contentHash('proposal');
  record();
  record();
  record([tx(alice, {type: 'registerSubnet', subnet: 'EDIT',
    split: {miners: 5000, validators: 5000, owner: 0},
    policy: {kind: 'review', reviewers: [bob.address], threshold: 1, rules: 'grade quality', rulesHash: contentHash('grade quality')}})]);
  record([tx(alice, {type: 'openTask', subnet: 'EDIT', worker: worker.address, deadline: 8, bounty: '0',
    spec: {briefHash: contentHash('brief')}}),
    tx(bidder, {type: 'order', asset: 'EDIT', side: 'buy', price: '4', quantity: '3'})]);
  record([tx(worker, {type: 'submitWork', subnet: 'EDIT', task: 1, result: artifact})]);
  const prior = chain.state;
  assert.equal(balance(prior, bob.address, 'SILT'), 0n);
  assert.equal(balance(prior, bob.address, 'EDIT'), 0n);
  const vote = {type: 'voteWork', subnet: 'EDIT', task: 1, result: artifact, approve: true};
  const fee = {asset: 'EDIT', minPrice: '4', maxTokens: '1', maxChange: '0', validUntil: 6};
  record([transaction(bob.privateKey, chain.id, chain.nonce(bob.address), vote, fee)], validators.slice(0, 3));
  const state = chain.state;
  assert.deepEqual(state, replay.state);
  assert.equal(balance(state, bob.address, 'SILT'), 0n);
  assert.equal(balance(state, bob.address, 'EDIT'), 31n);
  assert.equal(balance(state, bidder.address, 'EDIT'), 1n);
  assert.equal(balance(state, worker.address, 'EDIT'), 32n);
  assert.equal(state.supply.EDIT, 64n);
  for (const [i, signer] of validators.entries()) {
    const key = signer.address;
    // One atom of subsidy and one of fees for each participating parent validator.
    assert.equal(balance(state, key, 'SILT') - balance(prior, key, 'SILT'), i < 3 ? 2n : 0n);
  }
  assert.equal(state.nativeBurned - prior.nativeBurned, 1n);
});

test('signed fee limits apply at execution and a failed sale rolls back the action with no native fallback', t => {
  const {chain, alice, validators, bob, tx, commit} = setup(t);
  const bidder = validators[1];
  commit();
  commit();
  commit([tx(alice, register), tx(alice, {type:'openTask', subnet:'VEC', worker:alice.address,
    deadline:9, bounty:'0', spec:{left:[3], right:[2]}}, 2)]);
  commit([tx(alice, {type:'submitWork', subnet:'VEC', task:1, result:'6'}),
    tx(bidder, {type:'order', asset:'VEC', side:'buy', quantity:'1', price:'5'})]);
  const parent = chain.state;
  const action = {type:'transfer', asset:'VEC', to:bob.address, amount:'1'};
  const fee = {asset:'VEC', minPrice:'4', maxTokens:'1', validUntil:5};
  const signed = (limits, instruction = action) => transaction(alice.privateKey, chain.id, chain.nonce(alice.address), instruction, limits);
  const check = (...txs) => chain.check(chain.propose(txs, undefined, 5));
  const pay = signed(fee);
  const changed = structuredClone(pay);
  changed.body.fee.minPrice = '1';
  assert.throws(() => check(changed), /signature/);
  assert.throws(() => check(signed({...fee, validUntil:4})), /expired/);
  assert.throws(() => check(signed({...fee, maxChange:'0'})), /change/);
  assert.throws(() => check(signed({...fee, minPrice:'6'})), /bids/);
  assert.throws(() => check(tx(bidder, {type:'cancel', asset:'VEC', id:'1'}), pay), /bids/);
  // An ordinary sell in the same transaction can remove the only eligible bid before fee collection.
  assert.throws(() => check(signed(fee, {type:'order', asset:'VEC', side:'sell', price:'4', quantity:'1'})), /bids/);
  assert.deepEqual(chain.state, parent);
  assert.ok(balance(chain.state, alice.address, 'SILT') > 4n);
  commit([pay]);
  const state = chain.state;
  assert.equal(balance(state, bob.address, 'VEC'), 1n);
  assert.equal(balance(state, alice.address, 'SILT'), balance(parent, alice.address, 'SILT') + 1n);
  assert.equal(balance(state, alice.address, 'VEC'), balance(parent, alice.address, 'VEC') - 2n);
});
