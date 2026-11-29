import assert from 'node:assert/strict';
import test from 'node:test';
import { Chain, POS_DEFAULTS as DEFAULTS, auditSupply } from '../src/chain.mjs';
import { NATIVE, balance, digest } from '../src/common.mjs';
import { GRAINS, SUPPLY_CAP, ERA_SECONDS, scheduled } from '../src/emission.mjs';
import { quoteBookFee } from '../src/exchange.mjs';
import { enrollValidator, enrollmentContext } from '../src/genesis.mjs';
import { signData, transaction, legacyWallet as wallet } from '../src/keys.mjs';
import { getServiceOffer, serviceOrderId } from '../src/services.mjs';

// A signed one-operator fixture isolates the money rules. Multi-operator quorum,
// attendance and durable vote handling are exercised by the chain and CLI tests.
function setup(initial = 1000n * GRAINS, settings = {}) {
  const operator = wallet();
  const genesis = {network: 'grain-test', startTime: 0,
    config: {...DEFAULTS, protocol: 4, activation: 1, ...settings},
    allocations: [{owner: operator.address, amount: String(initial)}]};
  genesis.bonds = [enrollValidator(operator.privateKey, enrollmentContext(genesis), String(10n * GRAINS))];
  const chain = new Chain(genesis);
  function tx(action, who = operator, offset = 0, fee) {
    return transaction(who.privateKey, chain.id, chain.nonce(who.address) + offset, action, fee);
  }
  function commit(slot, txs = []) {
    const block = chain.propose(txs, [operator.address], slot);
    const signature = signData(operator.privateKey, 'block-vote', chain.check(block));
    chain.finalize({block, signatures: [signature]});
  }
  return {chain, operator, tx, commit};
}

const register = subnet => ({type: 'registerSubnet', subnet, policy: {kind: 'dot'}});
const openTask = (subnet, worker, deadline) => ({type: 'openTask', subnet, worker, deadline,
  bounty: '0', spec: {left: [2], right: [3]}});
const submit = (subnet, task) => ({type: 'submitWork', subnet, task, result: '6'});

test('v4 genesis counts toward the lifetime cap, burns cannot reopen it, and gate counts earned issuance', () => {
  assert.throws(() => setup(SUPPLY_CAP + 1n), /supply cap/);
  assert.throws(() => setup(SUPPLY_CAP - 3n, {activation: 4}), /unreachable/);
  assert.throws(() => setup(undefined, {nativeReward: 1000}), /fields/);
  assert.equal(scheduled(4_000_000 * DEFAULTS.slotSeconds), BigInt(DEFAULTS.activation));
  const {chain, tx, commit} = setup(SUPPLY_CAP - 5n, {activation: 5});
  const before = chain.state;
  assert.throws(() => commit(1, [tx(register('VEC'))]), /registration has not opened/);
  assert.deepEqual(chain.state, before);
  commit(1);
  assert.equal(chain.state.nativeMinted, 5n);
  assert.equal(chain.state.supply.SILT, SUPPLY_CAP);
  commit(2, [tx(register('VEC'))]);
  commit(3);
  assert.equal(chain.state.nativeMinted, 5n);
  assert.equal(chain.state.supply.SILT, SUPPLY_CAP - 100n * GRAINS);
  auditSupply(chain.state);
});

test('each subnet has a separate clock, with no catch-up for missing slots or idle work', () => {
  const {chain, operator, tx, commit} = setup(undefined, {slotSeconds: 12});
  const halving = Number(ERA_SECONDS / 12n);
  // First produced block is the last slot of era one. Only one slot pays.
  commit(halving);
  assert.equal(chain.state.nativeMinted, GRAINS);
  const start = halving + 1;
  commit(start, [tx(register('INK')), tx(openTask('INK', operator.address, 4), operator, 1),
    tx(submit('INK', 1), operator, 2)]);
  assert.equal(chain.state.nativeMinted, 3n * GRAINS / 2n);
  assert.equal(chain.state.supply.INK, GRAINS);
  const later = start + halving;
  const second = {...register('VEC'), lotSize: '1'};
  const orders = [openTask('INK', operator.address, 5), submit('INK', 2), second,
    openTask('VEC', operator.address, 5), submit('VEC', 1)];
  // Allow the registration surcharge still present after one finalized height.
  second.maxBurn = String(200n * GRAINS);
  commit(later, orders.map((action, index) => tx(action, operator, index)));
  assert.equal(chain.state.subnets.INK.bornSlot, start);
  assert.equal(chain.state.subnets.VEC.bornSlot, later);
  assert.equal(chain.state.supply.INK, GRAINS + GRAINS / 2n);
  assert.equal(chain.state.supply.VEC, GRAINS);
  assert.equal(chain.state.nativeMinted, 7n * GRAINS / 4n);
  const finish = later + 55 * halving;
  commit(finish, [tx(openTask('VEC', operator.address, 6)), tx(submit('VEC', 2), operator, 1)]);
  assert.equal(chain.state.subnets.VEC.lastSettlement.reward, 0n);
  assert.equal(chain.state.supply.VEC, GRAINS);
  auditSupply(chain.state);
});

test('the market lot is immutable, validated at registration, and independent of transfer precision', () => {
  const {chain, operator, tx, commit} = setup();
  commit(1);
  const reg = {...register('VEC'), governance: 'owner'};
  const parent = chain.state;
  for (const lotSize of ['0', 1, '01', null, '0.1', '3', '1000000001']) {
    assert.throws(() => commit(2, [tx({...reg, lotSize})]), /amount|lot size/);
    assert.deepEqual(chain.state, parent);
  }
  commit(2, [tx({...reg, lotSize: '10000'})]);
  assert.equal(chain.state.subnets.VEC.lotSize, '10000');
  const edit = {type: 'updateSubnet', subnet: 'VEC', version: 1, policy: reg.policy,
    split: {miners: 10_000, validators: 0, owner: 0}};
  assert.throws(() => commit(3, [tx({...edit, lotSize: '10'})]), /fields/);
  commit(3, [tx(edit)]);
  assert.equal(chain.state.subnets.VEC.lotSize, '10000');
  const open = {...openTask('VEC', operator.address, 6), version: 2};
  const holder = wallet();
  commit(4, [tx(open), tx(submit('VEC', 1), operator, 1),
    tx({type: 'transfer', asset: 'VEC', to: holder.address, amount: '1'}, operator, 2)]);
  assert.equal(balance(chain.state, holder.address, 'VEC'), 1n);
});

test('zero-SILT fee sale spends a fraction and stale depth rolls back the whole signed block', () => {
  const {chain, operator, tx, commit} = setup();
  const holder = wallet(), recipient = wallet();
  commit(1);
  commit(2, [tx(register('VEC')), tx(openTask('VEC', operator.address, 4), operator, 1),
    tx(submit('VEC', 1), operator, 2), tx({type: 'transfer', asset: 'VEC',
      to: holder.address, amount: '500001'}, operator, 3)]);
  assert.throws(() => quoteBookFee(chain.state, holder.address, 'VEC'), /insufficient funded bids/);
  commit(3, [tx({type: 'order', asset: 'VEC', side: 'buy', quantity: '500000', price: '2000'})]);
  const parent = chain.state;
  assert.equal(parent.subnets.VEC.lotSize, '1000');
  assert.equal(quoteBookFee(parent, holder.address, 'VEC').tokensSold, '500000');
  const spend = tx({type: 'transfer', asset: 'VEC', amount: '1', to: recipient.address}, holder, 0,
    {asset: 'VEC', maxTokens: '500000', minPrice: '2000', maxChange: '0', validUntil: 4});
  assert.throws(() => commit(4, [tx({type: 'cancel', asset: 'VEC', id: '1'}), spend]), /insufficient funded bids/);
  assert.deepEqual(chain.state, parent);
  commit(4, [spend]);
  assert.equal(balance(chain.state, holder.address, NATIVE), 0n);
  assert.equal(balance(chain.state, holder.address, 'VEC'), 0n);
  assert.equal(balance(chain.state, recipient.address, 'VEC'), 1n);
  assert.equal(chain.state.supply.VEC, GRAINS / 4n);
  auditSupply(chain.state);
});

test('a zero-SILT customer can buy a one-grain service below the market lot with an empty book', () => {
  const {chain, operator, tx, commit} = setup();
  const customer = wallet();
  commit(1);
  const publish = {type: 'publishService', subnet: 'VEC', service: 'dot', terms: 'One result per request',
    endpoint: 'local:dot', unitPrice: '1', deliveryBlocks: 2, sponsorFees: 2};
  const actions = [register('VEC'), openTask('VEC', operator.address, 5), submit('VEC', 1),
    {type: 'transfer', asset: 'VEC', amount: '1', to: customer.address}, publish];
  commit(2, actions.map((action, index) => tx(action, operator, index)));
  const offer = getServiceOffer(chain.state, 'VEC', operator.address, 'dot');
  const id = serviceOrderId(chain.id, customer.address, chain.nonce(customer.address), offer.hash);
  const buy = {type: 'buyService', subnet: 'VEC', service: 'dot', provider: operator.address,
    requests: [digest('input')], offerHash: offer.hash, sponsored: true};
  assert.throws(() => quoteBookFee(chain.state, customer.address, 'VEC'), /insufficient funded bids/);
  commit(3, [tx(buy, customer)]);
  const before = balance(chain.state, operator.address, 'VEC');
  assert.equal(chain.state.services.orders[id].total, 1n);
  commit(4, [tx({type: 'fulfillService', order: id, results: [digest('output')]})]);
  assert.equal(balance(chain.state, operator.address, 'VEC'), before + 1n);
  assert.equal(balance(chain.state, customer.address, NATIVE), 0n);
});
