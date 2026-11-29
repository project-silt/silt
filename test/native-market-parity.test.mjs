import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {balance, credit, debit, NATIVE} from '../src/common.mjs';
import {applyExchange, book, initExchange, quoteBookFee, settleBookFee} from '../src/exchange.mjs';

// The same integer vectors are executed through the native fee converter and
// path-payment dispatcher. Here the existing JS single-book matcher settles
// both legs separately, forming an independent oracle for the successful route.
const rows = readFileSync(new URL('./fixtures/market-payments.csv', import.meta.url), 'utf8').trim().split('\n');
const columns = rows.shift().split(',');
const [payer, bidder, shop, recipient] = ['11', '22', '33', '44'].map(byte => byte.repeat(32));
for (const row of rows) {
  const [name, ...numbers] = row.split(',');
  const v = Object.fromEntries(numbers.map((value, i) => [columns[i + 1], BigInt(value)]));
  test(`native/JS fee and two-book payment vector ${name}`, () => {
    const state = {protocol: 4, config: {txFee: 1_000_000}, balances: {},
      subnets: {VEC: {lotSize: String(v.input_lot)}, EDIT: {lotSize: String(v.output_lot)}}};
    initExchange(state);
    const place = (actor, asset, side, quantity, price) => applyExchange(state, actor,
      {type: 'order', asset, side, quantity: String(quantity), price: String(price)}, 1);
    const inventory = (v.first_lots + v.next_lots) * v.output_lot;
    const budget = v.fee_lots * v.fee_price + 4n * v.bid_price;
    credit(state, payer, 'VEC', v.fee_input + v.path_input);
    credit(state, bidder, NATIVE, budget);
    credit(state, shop, 'EDIT', inventory);
    place(bidder, 'VEC', 'buy', v.fee_lots * v.input_lot, v.fee_price);
    place(bidder, 'VEC', 'buy', 4n * v.input_lot, v.bid_price);
    place(shop, 'EDIT', 'sell', v.first_lots * v.output_lot, v.first_price);
    place(shop, 'EDIT', 'sell', v.next_lots * v.output_lot, v.next_price);

    const fee = quoteBookFee(state, payer, 'VEC');
    assert.equal(BigInt(fee.tokensSold), v.fee_input);
    assert.equal(BigInt(fee.nativeChange), v.fee_change);
    assert.deepEqual(fee, settleBookFee(state, payer, {asset: 'VEC', minPrice: '1',
      maxTokens: String(v.fee_input), maxChange: String(v.fee_change)}));

    const needed = (v.invoice + v.output_lot - 1n) / v.output_lot;
    let lotsLeft = needed;
    let cost = 0n;
    for (const ask of book(state, 'EDIT').asks) {
      const available = BigInt(ask.quantity) / v.output_lot;
      const take = available < lotsLeft ? available : lotsLeft;
      cost += take * BigInt(ask.price);
      lotsLeft -= take;
    }
    assert.equal(lotsLeft, 0n);
    const input = ((cost + v.bid_price - 1n) / v.bid_price) * v.input_lot;
    assert.equal(input, v.path_input);
    place(payer, 'VEC', 'sell', input, v.bid_price);
    // The reference buyer must escrow its limit price up front. Purchase each
    // price level at its maker price so a token-only payer needs no extra SILT.
    lotsLeft = needed;
    for (const ask of book(state, 'EDIT').asks) {
      if (lotsLeft === 0n) break;
      const available = BigInt(ask.quantity) / v.output_lot;
      const take = available < lotsLeft ? available : lotsLeft;
      place(payer, 'EDIT', 'buy', take * v.output_lot, BigInt(ask.price));
      lotsLeft -= take;
    }
    debit(state, payer, 'EDIT', v.invoice);
    credit(state, recipient, 'EDIT', v.invoice);
    assert.equal(balance(state, recipient, 'EDIT'), v.invoice);
    assert.equal(balance(state, payer, 'EDIT'), v.output_change);
    assert.equal(balance(state, payer, NATIVE), v.fee_change + v.path_change);
    assert.equal(balance(state, payer, 'VEC'), 0n);
    assert.equal(balance(state, bidder, 'VEC'), v.fee_input + v.path_input);
    assert.equal(balance(state, shop, NATIVE), cost);
  });
}
