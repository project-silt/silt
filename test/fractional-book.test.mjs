import assert from 'node:assert/strict';
import test from 'node:test';
import { NATIVE, balance, credit } from '../src/common.mjs';
import {
  applyExchange, book, exchangeHoldings, initExchange, openOrders, quoteBookFee, settleBookFee,
} from '../src/exchange.mjs';

const [payer, alice, bob] = ['11', '22', '33'].map(byte => byte.repeat(32));
const asset = 'INK';

function market(fee, lotSize) {
  const subnet = lotSize === undefined ? {} : {lotSize: String(lotSize)};
  const state = {protocol: 4, config: {txFee: fee}, balances: {}, subnets: {[asset]: subnet}};
  initExchange(state);
  return state;
}

function place(state, owner, side, quantity, price) {
  return applyExchange(state, owner, {type: 'order', asset, side,
    quantity: String(quantity), price: String(price)}, 1);
}

function custodied(state, currency) {
  const locked = exchangeHoldings(state).get(currency) ?? 0n;
  return Object.values(state.balances).reduce((total, row) => total + (row[currency] ?? 0n), locked);
}

function pay(state, maxTokens, maxChange, minPrice = '1') {
  return settleBookFee(state, payer, {asset, minPrice, maxTokens, maxChange});
}

test('a 0.001 SILT fee at 2 SILT per token sells exactly 0.0005 INK with no change', () => {
  const state = market(1_000_000); // Default lot is 0.000001 INK, bid is 2,000 SILT grains per lot.
  credit(state, alice, NATIVE, 2_000_000n);
  credit(state, payer, asset, 500_001n);
  place(state, alice, 'buy', 1_000_000, 2_000);
  assert.equal(balance(state, payer, NATIVE), 0n);
  const quote = quoteBookFee(state, payer, asset);
  assert.equal(quote.lotSize, '1000');
  assert.equal(quote.tokensSold, '500000');
  assert.deepEqual(pay(state, '500000', '0'), quote);
  assert.equal(quote.nativeChange, '0');
  assert.equal(balance(state, payer, asset), 1n);
  assert.equal(balance(state, alice, asset), 500_000n);
  assert.equal(custodied(state, asset), 500_001n);
  assert.equal(custodied(state, NATIVE), 1_000_000n);
});

test('multiple price levels round only the final fill to a lot and retain price/time priority', () => {
  const state = market(30, 100);
  credit(state, payer, NATIVE, 80n);
  credit(state, alice, NATIVE, 36n);
  credit(state, bob, NATIVE, 22n);
  credit(state, payer, asset, 501n);
  place(state, payer, 'buy', 100, 80); // Own bid cannot fund fees.
  place(state, alice, 'buy', 300, 8);
  place(state, bob, 'buy', 100, 11);
  place(state, alice, 'buy', 100, 11);
  const before = structuredClone(state);
  const quote = quoteBookFee(state, payer, asset);
  assert.deepEqual(quote.fills, [
    {makerId: '3', quantity: '100', price: '11'}, {makerId: '4', quantity: '100', price: '11'},
    {makerId: '2', quantity: '100', price: '8'},
  ]);
  assert.equal(quote.nativeChange, '0');
  assert.throws(() => pay(state, '299', '0'), /maximum tokens/);
  assert.throws(() => pay(state, '501', '0', '9'), /insufficient funded/);
  assert.deepEqual(state, before);
  assert.deepEqual(pay(state, '301', '0'), quote); // A cap itself need not be a lot multiple.
  state.config.txFee = 9;
  const beforeRounded = structuredClone(state);
  assert.throws(() => pay(state, '200', '6'), /maximum SILT change/);
  assert.deepEqual(state, beforeRounded);
  const rounded = pay(state, '200', '7');
  assert.deepEqual(rounded.fills, [{makerId: '2', quantity: '200', price: '8'}]);
  assert.equal(balance(state, payer, NATIVE), 7n);
  assert.equal(balance(state, payer, asset), 1n);
  assert.equal(custodied(state, asset), 501n);
  assert.equal(custodied(state, NATIVE), custodied(before, NATIVE) - 39n);
});

test('partial fills, maker prices, price improvement and cancellation preserve exact escrow', () => {
  const state = market(1, 10);
  credit(state, alice, asset, 51n);
  credit(state, bob, asset, 30n);
  credit(state, payer, NATIVE, 110n);
  const ask = place(state, alice, 'sell', 40, 7).restingId;
  place(state, bob, 'sell', 20, 7);
  let result = place(state, payer, 'buy', 30, 11);
  assert.deepEqual(result.trades, [{makerId: ask, quantity: '30', price: '7'}]);
  assert.equal(balance(state, payer, NATIVE), 89n);
  assert.deepEqual(book(state, asset).asks, [{price: '7', quantity: '30'}]);
  result = place(state, payer, 'buy', 50, 9);
  assert.deepEqual(result.trades.map(t => t.quantity), ['10', '20']);
  assert.equal(balance(state, payer, NATIVE), 50n);
  assert.deepEqual(openOrders(state, asset, payer), [{id: result.restingId, side: 'buy', price: '9', quantity: '20'}]);
  place(state, alice, 'sell', 10, 5);
  assert.equal(balance(state, alice, NATIVE), 37n);
  assert.equal(exchangeHoldings(state).get(NATIVE), 9n);
  applyExchange(state, payer, {type: 'cancel', asset, id: result.restingId}, 1);
  assert.equal(balance(state, payer, NATIVE), 59n);
  assert.equal(balance(state, payer, asset), 70n);
  assert.equal(custodied(state, NATIVE), 110n);
  assert.equal(custodied(state, asset), 81n);
});

test('empty or sub-lot balances and non-integral orders produce no partial debit or fill', () => {
  const state = market(1, 100);
  credit(state, alice, NATIVE, 2n);
  credit(state, payer, asset, 99n);
  const empty = structuredClone(state);
  assert.throws(() => quoteBookFee(state, payer, asset), /insufficient funded/);
  assert.throws(() => pay(state, '100', '10'), /insufficient funded/);
  for (const side of ['buy', 'sell']) {
    for (const size of [1, 99, 101]) {
      assert.throws(() => place(state, payer, side, size, 1), /exact multiple/);
    }
  }
  assert.deepEqual(state, empty);
  place(state, alice, 'buy', 200, 1);
  const placed = structuredClone(state);
  assert.throws(() => pay(state, '100', '0'), /insufficient INK/);
  assert.deepEqual(state, placed);
  state.exchange[asset].buy[0].remaining -= 1n;
  assert.throws(() => exchangeHoldings(state), /invalid resting lot quantity/);
});

test('one-grain lots, atomically large trades and signed caps stay exact above the Number range', () => {
  const state = market(2, 1);
  const size = 2n ** 53n + 1n;
  credit(state, alice, NATIVE, size);
  credit(state, payer, asset, size);
  place(state, alice, 'buy', size, 1);
  assert.equal(pay(state, '2', '0').tokensSold, '2');
  const result = place(state, payer, 'sell', size - 2n, 1);
  assert.equal(result.trades[0].quantity, String(size - 2n));
  assert.equal(balance(state, alice, asset), size);
  assert.equal(balance(state, payer, NATIVE), size - 2n);
  assert.deepEqual(book(state, asset), {lotSize: '1', bids: [], asks: []});
});

test('fee conversion matches a per-lot reference and charges the minimum executable lots', () => {
  for (const lotSize of [1, 10, 1000]) {
    for (let firstLots = 0; firstLots <= 3; firstLots++) {
      for (let fee = 1; fee <= 29; fee++) {
        const state = market(fee, lotSize);
        const prices = [...Array(firstLots).fill(7), 3, 3, 3, 3];
        credit(state, alice, NATIVE, BigInt(firstLots * 7 + 12));
        credit(state, payer, asset, BigInt(prices.length * lotSize));
        place(state, alice, 'buy', 4 * lotSize, 3);
        if (firstLots) place(state, alice, 'buy', firstLots * lotSize, 7);
        const before = structuredClone(state);
        let used = 0, total = 0;
        while (total < fee && used < prices.length) total += prices[used++];
        if (total < fee) {
          assert.throws(() => pay(state, '999999', '999999'), /insufficient funded/);
          assert.deepEqual(state, before);
          continue;
        }
        const trade = pay(state, String(used * lotSize), String(total - fee));
        assert.equal(trade.tokensSold, String(used * lotSize));
        assert.equal(trade.nativeProceeds, String(total));
        assert.equal(trade.nativeChange, String(total - fee));
        assert.ok(total - prices[used - 1] < fee && total - fee < prices[used - 1]);
        assert.equal(custodied(state, NATIVE), custodied(before, NATIVE) - BigInt(fee));
        assert.equal(custodied(state, asset), custodied(before, asset));
      }
    }
  }
});
