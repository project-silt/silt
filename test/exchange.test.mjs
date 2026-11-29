import assert from 'node:assert/strict';
import test from 'node:test';
import { NATIVE, credit } from '../src/common.mjs';
import { MAX_ORDERS_PER_SIDE, applyExchange, book, exchangeHoldings, initExchange, openOrders } from '../src/exchange.mjs';

const [ada, bob, cal, dex] = ['11', '22', '33', '44'].map(byte => byte.repeat(32));
const traders = [ada, bob, cal, dex];
const currencies = [NATIVE, 'VEC', 'INK'];
const initial = 10000n;

function fixture() {
  const state = { balances: {}, subnets: { VEC: {}, INK: {} } };
  initExchange(state);
  for (const actor of traders) {
    for (const asset of currencies) credit(state, actor, asset, initial);
  }
  return state;
}

function order(state, actor, asset, side, quantity, price) {
  return applyExchange(state, actor, { type: 'order', asset, side,
    quantity: String(quantity), price: String(price) }, 1);
}

function cancel(state, actor, asset, id) {
  return applyExchange(state, actor, { type: 'cancel', asset, id }, 1);
}

const balance = (state, actor, asset) => state.balances[actor]?.[asset] ?? 0n;
const level = (price, quantity) => ({ price: String(price), quantity: String(quantity) });

test('limits sweep at maker price and in time order, with an exact improvement refund', () => {
  const state = fixture();
  order(state, ada, 'VEC', 'sell', 3, 8);
  order(state, bob, 'VEC', 'sell', 4, 6);
  order(state, cal, 'VEC', 'sell', 3, 6);
  assert.deepEqual(book(state, 'VEC').asks, [level(6, 7), level(8, 3)]);
  const receipt = order(state, dex, 'VEC', 'buy', 6, 9);
  assert.deepEqual(receipt.trades.map(t => [t.makerId, t.quantity, t.price]),
    [['2', '4', '6'], ['3', '2', '6']]);
  assert.equal(receipt.restingId, null);
  assert.deepEqual(book(state, 'VEC'), { bids: [], asks: [level(6, 1), level(8, 3)] });
  assert.equal(balance(state, dex, NATIVE), initial - 36n);
  assert.equal(balance(state, cal, NATIVE), initial + 12n);
  assert.equal(balance(state, dex, 'VEC'), initial + 6n);
  assert.deepEqual(openOrders(state, 'VEC', cal), [{ id: '3', side: 'sell', price: '6', quantity: '1' }]);
  assert.deepEqual(openOrders(state, 'VEC', dex), []);
  assert.deepEqual(exchangeHoldings(state), new Map([['VEC', 4n]]));
});

test('buy collateral is exact across partial fills, resting remainders, and cancellation', () => {
  const state = fixture();
  order(state, ada, 'VEC', 'sell', 2, 5);
  const bid = order(state, bob, 'VEC', 'buy', 5, 7);
  assert.equal(balance(state, bob, NATIVE), initial - 10n - 21n);
  assert.deepEqual(exchangeHoldings(state), new Map([[NATIVE, 21n]]));
  order(state, cal, 'VEC', 'sell', 1, 2);
  assert.equal(balance(state, cal, NATIVE), initial + 7n);
  const before = structuredClone(state);
  assert.throws(() => cancel(state, dex, 'VEC', bid.restingId));
  assert.deepEqual(state, before);
  cancel(state, bob, 'VEC', bid.restingId);
  assert.throws(() => cancel(state, bob, 'VEC', bid.restingId));
  assert.equal(balance(state, bob, NATIVE), initial - 17n);
  assert.deepEqual(book(state, 'VEC'), { bids: [], asks: [] });
});

test('self-crossed maker is cancelled, other makers fill, and an unrelated book stays empty', () => {
  const state = fixture();
  order(state, ada, 'VEC', 'buy', 3, 7);
  order(state, bob, 'VEC', 'buy', 1, 6);
  const receipt = order(state, ada, 'VEC', 'sell', 2, 5);
  assert.deepEqual(receipt.cancelledSelf, ['1']);
  assert.deepEqual(receipt.trades, [{ makerId: '2', quantity: '1', price: '6' }]);
  assert.equal(balance(state, ada, NATIVE), initial + 6n);
  assert.equal(balance(state, ada, 'VEC'), initial - 2n);
  assert.deepEqual(book(state, 'VEC'), { bids: [], asks: [level(5, 1)] });
  assert.deepEqual(book(state, 'INK'), { bids: [], asks: [] });
  order(state, cal, 'INK', 'buy', 2, 9);
  assert.deepEqual(book(state, 'VEC').asks, [level(5, 1)]);
  assert.deepEqual(book(state, 'INK'), { bids: [level(9, 2)], asks: [] });
});

test('rejects unavailable collateral, unknown markets, noncanonical amounts, invalid order shapes', () => {
  const state = fixture();
  const intent = { type: 'order', side: 'buy', price: '3', quantity: '2', asset: 'VEC' };
  order(state, ada, 'VEC', 'sell', 1, 1);
  const before = structuredClone(state);
  for (const override of [
    { price: '0' }, { price: '012' }, { price: '-1' }, { quantity: '2.5' },
    { quantity: 1 }, { asset: NATIVE }, { asset: 'NEW' }, { asset: 'toString' },
    { asset: '__proto__' }, { side: '__proto__' }, { side: 'hold' },
    { quantity: '100000' }, { side: 'sell', quantity: '20000' }, { memo: 'ignored?' },
  ]) {
    assert.throws(() => applyExchange(state, bob, { ...intent, ...override }, 1));
    assert.deepEqual(state, before);
  }
});

test('resting capacity allows fully executable orders and rejects overflow before settlement', () => {
  const state = fixture();
  for (let i = 0; i < MAX_ORDERS_PER_SIDE; i++) order(state, ada, 'VEC', 'buy', 1, 1);
  order(state, bob, 'VEC', 'sell', 2, 3);
  const before = structuredClone(state);
  assert.throws(() => order(state, cal, 'VEC', 'buy', 3, 4));
  assert.throws(() => order(state, bob, 'VEC', 'buy', 1, 4));
  assert.deepEqual(state, before);
  order(state, cal, 'VEC', 'buy', 2, 4);
  assert.deepEqual(book(state, 'VEC'), { bids: [level(1, MAX_ORDERS_PER_SIDE)], asks: [] });
});

test('high quote ticks and seller proceeds retain integer precision', () => {
  const state = fixture();
  const price = 2n ** 53n + 1n;
  credit(state, ada, NATIVE, 4n * price);
  order(state, bob, 'VEC', 'sell', 3, price);
  order(state, ada, 'VEC', 'buy', 4, price + 1n);
  const [resting] = openOrders(state, 'VEC', ada);
  assert.equal(resting.price, String(price + 1n));
  assert.equal(balance(state, bob, NATIVE), initial + 3n * price);
  cancel(state, ada, 'VEC', resting.id);
  assert.equal(balance(state, ada, NATIVE), initial + price);
  assert.deepEqual(openOrders(state, 'VEC', ada), []);
});

// Reference balances include open offers. Derive available balances by subtracting
// remaining obligations, independently of the engine's reserve/refund procedure.
test('seeded two-market order flow agrees with a separate liability model after every action', () => {
  const state = fixture();
  const totals = structuredClone(state.balances);
  const open = [];
  const nextId = { VEC: 1, INK: 1 };
  let seed = 731215;
  function pick(n) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    return Math.floor((seed / 2 ** 32) * n);
  }
  for (let step = 0; step < 550; step++) {
    if (open.length > 0 && pick(6) === 0) {
      const [resting] = open.splice(pick(open.length), 1);
      cancel(state, resting.actor, resting.asset, String(resting.id));
    } else {
      const actor = traders[pick(traders.length)];
      const asset = pick(2) ? 'VEC' : 'INK';
      const side = pick(2) ? 'buy' : 'sell';
      const price = 1 + pick(9);
      let quantity = 1 + pick(5);
      const receipt = order(state, actor, asset, side, quantity, price);
      const matching = open.filter(o => o.asset === asset && o.side !== side &&
        (side === 'buy' ? o.price <= price : o.price >= price));
      matching.sort((a, b) => (side === 'buy' ? a.price - b.price : b.price - a.price) || a.id - b.id);
      for (const resting of matching) {
        if (quantity === 0) break;
        if (resting.actor === actor) {
          open.splice(open.indexOf(resting), 1);
          continue;
        }
        const size = Math.min(quantity, resting.quantity);
        const buyer = side === 'buy' ? actor : resting.actor;
        const seller = side === 'sell' ? actor : resting.actor;
        totals[buyer][asset] += BigInt(size);
        totals[seller][asset] -= BigInt(size);
        totals[buyer][NATIVE] -= BigInt(size * resting.price);
        totals[seller][NATIVE] += BigInt(size * resting.price);
        quantity -= size;
        resting.quantity -= size;
        if (resting.quantity === 0) open.splice(open.indexOf(resting), 1);
      }
      if (quantity > 0) {
        const id = nextId[asset]++;
        open.push({ actor, asset, side, price, quantity, id });
        assert.equal(receipt.restingId, String(id));
      } else assert.equal(receipt.restingId, null);
    }

    const expected = structuredClone(totals);
    const locked = new Map();
    for (const o of open) {
      const currency = o.side === 'buy' ? NATIVE : o.asset;
      const reserve = BigInt(o.quantity * (o.side === 'buy' ? o.price : 1));
      expected[o.actor][currency] -= reserve;
      locked.set(currency, (locked.get(currency) ?? 0n) + reserve);
    }
    assert.deepEqual(state.balances, expected);
    assert.deepEqual(exchangeHoldings(state), locked);
    for (const currency of currencies) {
      const liquid = traders.reduce((n, who) => n + balance(state, who, currency), 0n);
      assert.equal(liquid + (locked.get(currency) ?? 0n), initial * BigInt(traders.length));
    }
  }
});
