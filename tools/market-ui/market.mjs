import { balance, credit, debit, fields, need } from '../../src/common.mjs';
import { applyExchange, book, exchangeHoldings, initExchange, openOrders } from '../../src/exchange.mjs';
import { wallet } from '../../src/keys.mjs';
import { formatUnits, parseUnits } from '../../src/units.mjs';

const SILT = 'SILT';
const UNIT = parseUnits('1');
const LOT = 10_000n;
const FEE = parseUnits('0.001');
const MARKETS = [
  { symbol: 'VEC', name: 'Vector Compute', midpoint: 12840, step: 12 },
  { symbol: 'SCI', name: 'Research', midpoint: 7460, step: 8 },
  { symbol: 'EDIT', name: 'Editorial Review', midpoint: 2315, step: 4 },
];
const ASSETS = [SILT, ...MARKETS.map(market => market.symbol)];
const FUND = parseUnits('100000');
const INITIAL_BALANCES = { SILT: '250', VEC: '80', SCI: '120', EDIT: '200' };

function wholeTokenPrice(perLot) {
  return formatUnits(BigInt(perLot) * UNIT / LOT);
}

function displayLevel(level) {
  const quantity = BigInt(level.quantity);
  return {
    price: wholeTokenPrice(level.price),
    quantity: formatUnits(quantity),
    total: formatUnits(quantity / LOT * BigInt(level.price)),
  };
}

// This is the protocol's reference matching engine with disposable starting balances.
// Network block production, signatures and finality are outside this local market fixture.
export class DemoMarket {
  constructor() {
    this.ledger = { protocol: 9, subnets: {}, balances: {} };
    this.trades = new Map();
    this.fillNumber = 0;
    this.revision = 0;
    for (const { symbol } of MARKETS) {
      this.ledger.subnets[symbol] = { lotSize: String(LOT) };
      this.trades.set(symbol, []);
    }
    initExchange(this.ledger);
    this.reserve = wallet(9).address;
    for (const asset of ASSETS) credit(this.ledger, this.reserve, asset, FUND);
    const makers = Array.from({ length: 6 }, () => this.fund({
      SILT: '4000', VEC: '1600', SCI: '1600', EDIT: '1600',
    }));
    const taker = this.fund(INITIAL_BALANCES);
    const buys = [18, 34, 52, 29, 265, 64, 90, 44];
    const sells = [21, 45, 30, 63, 41, 235, 76, 55];
    for (const [index, { symbol, midpoint, step }] of MARKETS.entries()) {
      for (const [level, buySize] of buys.entries()) {
        const distance = step * (level + 1);
        this.place(makers[level % makers.length], {
          symbol, side: 'buy', price: wholeTokenPrice(midpoint - distance),
          quantity: String(buySize + index * 6),
        });
        this.place(makers[(level + 1) % makers.length], {
          symbol, side: 'sell', price: wholeTokenPrice(midpoint + distance),
          quantity: String(sells[level] + index * 4),
        });
      }
      // These example prints are actual fills against the funded opening book.
      for (const [side, size] of [['sell', '2'], ['buy', '1.5'], ['sell', '0.75'], ['buy', '3.25']]) {
        const price = side === 'buy' ? midpoint + step : midpoint - step;
        this.place(taker, { symbol, side, price: wholeTokenPrice(price), quantity: size });
      }
    }
  }

  fund(balances) {
    const address = wallet(9).address;
    for (const asset of ASSETS) {
      const amount = parseUnits(balances[asset]);
      debit(this.ledger, this.reserve, asset, amount);
      credit(this.ledger, address, asset, amount);
    }
    this.revision++;
    return address;
  }

  openAccount() {
    return this.fund(INITIAL_BALANCES);
  }

  execute(actor, action) {
    const next = structuredClone(this.ledger);
    debit(next, actor, SILT, FEE);
    const receipt = applyExchange(next, actor, action);
    credit(next, this.reserve, SILT, FEE);
    const locked = exchangeHoldings(next);
    for (const asset of ASSETS) {
      let total = locked.get(asset) ?? 0n;
      for (const funds of Object.values(next.balances)) total += funds[asset] ?? 0n;
      need(total === FUND, 'demo asset conservation failed');
    }
    this.ledger = next;
    this.revision++;
    return receipt;
  }

  place(actor, input) {
    fields(input, ['symbol', 'side', 'quantity', 'price']);
    const { symbol, side } = input;
    need(this.trades.has(symbol), 'Unknown market.');
    need(side === 'buy' || side === 'sell', 'Choose buy or sell.');
    const quantity = parseUnits(input.quantity);
    const price = parseUnits(input.price);
    need(quantity > 0n && quantity % LOT === 0n, 'Quantity must be a positive multiple of 0.00001.');
    need(price > 0n && price * LOT % UNIT === 0n, 'Price must be a positive multiple of 0.0001 SILT.');
    const receipt = this.execute(actor, {
      type: 'order', asset: symbol, side, quantity: String(quantity), price: String(price * LOT / UNIT),
    });
    let filled = 0n;
    const history = this.trades.get(symbol);
    const time = Date.now();
    for (const fill of receipt.trades) {
      filled += BigInt(fill.quantity);
      history.unshift({
        id: String(++this.fillNumber), side, time,
        price: wholeTokenPrice(fill.price), quantity: formatUnits(BigInt(fill.quantity)),
      });
    }
    if (history.length > 50) history.length = 50;
    const clauses = [];
    if (filled) clauses.push('Filled ' + formatUnits(filled) + ' ' + symbol + '.');
    if (receipt.restingId) clauses.push('Order #' + receipt.restingId + ' open for ' +
      formatUnits(quantity - filled) + ' ' + symbol + '.');
    if (receipt.cancelledSelf.length) clauses.push('Removed crossing orders from your own account.');
    return clauses.join(' ');
  }

  cancel(actor, input) {
    fields(input, ['symbol', 'id']);
    need(this.trades.has(input.symbol), 'Unknown market.');
    this.execute(actor, { type: 'cancel', asset: input.symbol, id: input.id });
    return 'Order #' + input.id + ' canceled. Remaining collateral released.';
  }

  view(actor) {
    const markets = MARKETS.map(({ symbol, name }) => {
      const { bids, asks } = book(this.ledger, symbol);
      return {
        symbol, name, lotSize: formatUnits(LOT), priceTick: wholeTokenPrice(1),
        bids: bids.map(displayLevel), asks: asks.map(displayLevel), trades: [...this.trades.get(symbol)],
        orders: openOrders(this.ledger, symbol, actor).map(order => ({
          id: order.id, side: order.side, price: wholeTokenPrice(order.price),
          quantity: formatUnits(BigInt(order.quantity)),
        })),
      };
    });
    return {
      markets, account: {
        name: 'Demo trader', address: actor,
        balances: Object.fromEntries(ASSETS.map(asset => [asset, formatUnits(balance(this.ledger, actor, asset))])),
      },
      readOnly: false, tradeHistoryAvailable: true, fee: formatUnits(FEE), revision: this.revision,
    };
  }
}
