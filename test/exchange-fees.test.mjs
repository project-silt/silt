import assert from 'node:assert/strict';
import test from 'node:test';
import { NATIVE, balance, credit } from '../src/common.mjs';
import {
  applyExchange, exchangeHoldings, initExchange, openOrders, quoteBookFee, settleBookFee,
} from '../src/exchange.mjs';

const [payer, a, b, c] = ['11', '22', '33', '44'].map(byte => byte.repeat(32));

function fixture(fee) {
  const state = {protocol: 3, config: {txFee: fee}, balances: {}, subnets: {INK: {}, VEC: {}}};
  initExchange(state);
  return state;
}

function bid(state, owner, quantity, price, asset = 'INK') {
  credit(state, owner, NATIVE, BigInt(quantity) * BigInt(price));
  return applyExchange(state, owner, {type:'order', side:'buy', asset,
    quantity:String(quantity), price:String(price)}, 1).restingId;
}

function custody(state, asset) {
  const free = Object.values(state.balances).reduce((sum, row) => sum + (row[asset] ?? 0n), 0n);
  return free + (exchangeHoldings(state).get(asset) ?? 0n);
}

test('fee sale walks executable bids in FIFO order, retains own bids and returns whole-lot change', () => {
  const state = fixture(24);
  bid(state, c, 8, 7);
  bid(state, a, 1, 8);
  bid(state, payer, 2, 12);
  bid(state, b, 1, 8);
  bid(state, a, 2, 1000, 'VEC');
  const ownBids = openOrders(state, 'INK', payer);
  const otherBook = structuredClone(state.exchange.VEC);
  const expected = {asset:'INK', nativeFee:'24', tokensSold:'4', nativeProceeds:'30', nativeChange:'6',
    fills:[{makerId:'2', quantity:'1', price:'8'}, {makerId:'4', quantity:'1', price:'8'},
      {makerId:'1', quantity:'2', price:'7'}]};
  const before = structuredClone(state);
  assert.deepEqual(quoteBookFee(state, payer, 'INK', '7'), expected);
  assert.throws(() => settleBookFee(state, payer, {asset:'INK', minPrice:'7', maxTokens:'4'}), /insufficient INK/);
  assert.deepEqual(state, before);
  credit(state, payer, 'INK', 4n);
  const nativeTotal = custody(state, NATIVE);
  assert.deepEqual(settleBookFee(state, payer, {asset:'INK', minPrice:'7', maxTokens:'4'}), expected);
  assert.equal(custody(state, NATIVE), nativeTotal - 24n);
  assert.equal(custody(state, 'INK'), 4n);
  assert.equal(balance(state, payer, NATIVE), 6n);
  assert.equal(balance(state, payer, 'INK'), 0n);
  assert.deepEqual([a,b,c].map(owner => balance(state, owner, 'INK')), [1n,1n,2n]);
  assert.deepEqual(openOrders(state, 'INK', payer), ownBids);
  assert.deepEqual(openOrders(state, 'INK', c), [{id:'1', side:'buy', price:'7', quantity:'6'}]);
  assert.deepEqual(state.exchange.VEC, otherBook);
  assert.equal(state.exchange.INK.nextId, before.exchange.INK.nextId);
});

test('quotes reserve nothing and signed fee limits reject unaffordable changes without any fill', () => {
  const state = fixture(11);
  credit(state, payer, 'INK', 20n);
  credit(state, payer, NATIVE, 500n);
  bid(state, payer, 2, 200);
  const best = bid(state, a, 1, 11);
  bid(state, b, 10, 4);
  const quote = quoteBookFee(state, payer, 'INK');
  assert.equal(quote.tokensSold, '1');
  applyExchange(state, a, {type:'cancel', asset:'INK', id:best}, 1);
  const before = structuredClone(state);
  for (const payment of [
    {asset:'INK', minPrice:'11', maxTokens:'11'},
    {asset:'INK', minPrice:'4', maxTokens:quote.tokensSold},
    {asset:'INK', minPrice:'0', maxTokens:'11'},
    {asset:'INK', minPrice:'4', maxTokens:'01'},
    {asset:'INK', minPrice:'4', maxTokens:'11', extra:true},
    {asset:'VEC', minPrice:'1', maxTokens:'11'},
    {asset:NATIVE, minPrice:'1', maxTokens:'11'},
    {asset:'other', minPrice:'1', maxTokens:'11'},
  ]) {
    assert.throws(() => settleBookFee(state, payer, payment));
    assert.deepEqual(state, before);
  }
  const trade = settleBookFee(state, payer, {asset:'INK', minPrice:'4', maxTokens:'3'});
  assert.equal(trade.tokensSold, '3');
  assert.equal(balance(state, payer, NATIVE), 501n);
});

test('one indivisible token at a high bid returns the exact excess in native atoms', () => {
  const state = fixture(7);
  credit(state, payer, 'INK', 1n);
  const price = 2n ** 60n + 3n;
  bid(state, a, 3, price);
  const trade = settleBookFee(state, payer, {asset:'INK', minPrice:String(price), maxTokens:'1'});
  assert.equal(trade.nativeProceeds, String(price));
  assert.equal(balance(state, payer, NATIVE), price - 7n);
  assert.equal(exchangeHoldings(state).get(NATIVE), 2n * price);
});

test('a signed change cap retains price priority and either pays the fee payer all change or rejects the sale', () => {
  const state = fixture(10);
  const best = bid(state, a, 1, 12);
  bid(state, b, 2, 10);
  credit(state, payer, 'INK', 3n);
  const pay = maxChange => settleBookFee(state, payer, {asset:'INK', minPrice:'1', maxTokens:'1', maxChange});
  const before = structuredClone(state);
  for (const limit of ['0', '1', '00', '02', '-1', '', null, 0, undefined]) {
    assert.throws(() => pay(limit));
    assert.deepEqual(state, before);
  }
  assert.deepEqual(quoteBookFee(state, payer, 'INK').fills, [{makerId:best, quantity:'1', price:'12'}]);
  const capped = pay('2');
  assert.equal(capped.nativeChange, '2');
  assert.equal(balance(state, payer, NATIVE), 2n);
  assert.equal(balance(state, a, 'INK'), 1n);
  assert.equal(pay('0').nativeChange, '0');
  assert.equal(balance(state, payer, NATIVE), 2n);
  assert.equal(balance(state, b, 'INK'), 1n);
});

test('older protocol versions cannot quote or settle order-book fees', () => {
  const state = fixture(10);
  bid(state, a, 1, 10);
  credit(state, payer, 'INK', 1n);
  for (const protocol of [1, 2, undefined]) {
    state.protocol = protocol;
    const before = structuredClone(state);
    assert.throws(() => quoteBookFee(state, payer, 'INK'), /protocol 3/);
    assert.throws(() => settleBookFee(state, payer, {asset:'INK', minPrice:'1', maxTokens:'1'}), /protocol 3/);
    assert.deepEqual(state, before);
  }
});

test('seeded fee sales agree with unit-by-unit best-price fills and conserve both assets', () => {
  let seed = 0x192db86a;
  function choose(limit) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    return Math.floor((seed / 2 ** 32) * limit);
  }
  for (let run = 0; run < 180; run++) {
    const fee = 1 + choose(60);
    const state = fixture(fee);
    const floor = 1 + choose(5);
    const maxTokens = 1 + choose(10);
    const cap = choose(12);
    credit(state, payer, 'INK', BigInt(cap));
    const units = [];
    for (let i = 0, count = choose(12); i < count; i++) {
      const owner = [payer, a, b, c][choose(4)];
      const size = 1 + choose(5), price = 1 + choose(9);
      const id = bid(state, owner, size, price);
      if (owner !== payer && price >= floor) {
        for (let k = 0; k < size; k++) units.push({owner, price, id});
      }
    }
    units.sort((x, y) => y.price - x.price || Number(x.id) - Number(y.id));
    let gross = 0;
    const acquired = new Map();
    const orders = new Map();
    let sold = 0;
    for (const unit of units) {
      if (gross >= fee) break;
      gross += unit.price;
      sold++;
      acquired.set(unit.owner, (acquired.get(unit.owner) ?? 0n) + 1n);
      orders.set(unit.id, (orders.get(unit.id) ?? 0) + 1);
    }
    const before = structuredClone(state);
    const settle = () => settleBookFee(state, payer, {asset:'INK', minPrice:String(floor), maxTokens:String(maxTokens)});
    if (gross < fee || sold > cap || sold > maxTokens) {
      assert.throws(settle);
      assert.deepEqual(state, before);
    } else {
      const trade = settle();
      assert.deepEqual(trade.fills.map(f => [f.makerId, Number(f.quantity)]), [...orders]);
      assert.equal(trade.tokensSold, String(sold));
      assert.equal(trade.nativeProceeds, String(gross));
      for (const who of [a,b,c]) assert.equal(balance(state, who, 'INK'), acquired.get(who) ?? 0n);
      assert.equal(balance(state, payer, NATIVE), BigInt(gross - fee));
      assert.equal(custody(state, 'INK'), BigInt(cap));
      assert.equal(custody(state, NATIVE), custody(before, NATIVE) - BigInt(fee));
    }
  }
});
