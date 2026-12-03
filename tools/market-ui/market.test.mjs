import assert from 'node:assert/strict';
import test from 'node:test';
import { DemoMarket } from './market.mjs';

function vec(exchange, actor) {
  return exchange.view(actor).markets.find(m => m.symbol === 'VEC');
}

test('each seeded market has funded multi-level depth and completed trades', () => {
  const exchange = new DemoMarket();
  const account = exchange.openAccount();
  const state = exchange.view(account);
  assert.equal(state.tradeHistoryAvailable, true);
  assert.deepEqual(state.markets.map(m => m.symbol), ['VEC', 'SCI', 'EDIT']);
  for (const market of state.markets) {
    assert.equal(market.bids.length, 8);
    assert.equal(market.asks.length, 8);
    assert.equal(market.trades.length, 4);
    assert.equal(market.orders.length, 0);
    assert.ok(Number(market.bids[0].price) < Number(market.asks[0].price));
    assert.equal(market.priceTick, '0.0001');
    assert.equal(market.lotSize, '0.00001');
  }
  assert.deepEqual(state.account.balances, { SILT: '250', VEC: '80', SCI: '120', EDIT: '200' });
});

test('FIFO fills debit only the executed maker price; open remainder is cancelable by its owner', () => {
  const exchange = new DemoMarket();
  const first = exchange.openAccount();
  const next = exchange.openAccount();
  const buyer = exchange.openAccount();
  const ask = { symbol: 'VEC', side: 'sell', price: '1.284', quantity: '2' };
  exchange.place(first, ask);
  exchange.place(next, ask);
  assert.equal(vec(exchange, first).asks[0].quantity, '4');
  assert.equal(exchange.view(first).account.balances.VEC, '78');
  exchange.place(buyer, { symbol: 'VEC', side: 'buy', price: '1.2845', quantity: '3' });
  assert.equal(exchange.view(buyer).account.balances.SILT, '246.147');
  assert.equal(exchange.view(buyer).account.balances.VEC, '83');
  assert.equal(vec(exchange, first).orders.length, 0);
  assert.equal(exchange.view(first).account.balances.SILT, '252.567');
  const [remaining] = vec(exchange, next).orders;
  assert.equal(remaining.quantity, '1');
  const before = exchange.view(buyer);
  assert.throws(() => exchange.cancel(buyer, { symbol: 'VEC', id: remaining.id }), /owner/);
  assert.deepEqual(exchange.view(buyer), before);
  exchange.cancel(next, { symbol: 'VEC', id: remaining.id });
  assert.equal(exchange.view(next).account.balances.VEC, '79');
  assert.equal(exchange.view(next).account.balances.SILT, '251.282');
});

test('fractional prices and quantities escrow a single SILT grain at the minimum tick and lot', () => {
  const exchange = new DemoMarket();
  const actor = exchange.openAccount();
  exchange.place(actor, { symbol: 'SCI', side: 'buy', price: '0.0001', quantity: '0.00001' });
  const state = exchange.view(actor);
  const sci = state.markets.find(m => m.symbol === 'SCI');
  assert.deepEqual(sci.bids.at(-1), { price: '0.0001', quantity: '0.00001', total: '0.000000001' });
  assert.equal(state.account.balances.SILT, '249.998999999');
  exchange.cancel(actor, { symbol: 'SCI', id: sci.orders[0].id });
  assert.equal(exchange.view(actor).account.balances.SILT, '249.998');
});

test('off-grid, unfunded and fee-short orders leave the book, balances and tape unchanged', () => {
  const exchange = new DemoMarket();
  const actor = exchange.openAccount();
  const before = exchange.view(actor);
  for (const order of [
    { side: 'sell', price: '2', quantity: '80.00001' },
    { side: 'buy', price: '3', quantity: '100' },
    { side: 'buy', price: '0.00001', quantity: '1' },
    { side: 'buy', price: '1', quantity: '0.000001' },
    { side: 'buy', price: '1', quantity: '250' },
  ]) {
    assert.throws(() => exchange.place(actor, { symbol: 'VEC', ...order }));
    assert.deepEqual(exchange.view(actor), before);
  }
});

test('the native fee is funded before releasing sale proceeds or resting collateral', () => {
  const exchange = new DemoMarket();
  const actor = exchange.openAccount();
  exchange.place(actor, { symbol: 'VEC', side: 'buy', price: '1', quantity: '249.999' });
  const before = exchange.view(actor);
  assert.equal(before.account.balances.SILT, '0');
  assert.throws(() => exchange.cancel(actor, { symbol: 'VEC', id: vec(exchange, actor).orders[0].id }));
  assert.throws(() => exchange.place(actor, { symbol: 'VEC', side: 'sell', price: '1', quantity: '1' }));
  assert.deepEqual(exchange.view(actor), before);
});
