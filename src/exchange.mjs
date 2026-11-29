import { NATIVE, address, amount, credit, debit, fields, need } from './common.mjs';

// Bounds matching, cancellation, and depth queries within an individual market.
export const MAX_ORDERS_PER_SIDE = 256;
export const DEFAULT_LOT_SIZE = '1000';

export function initExchange(state) {
  state.exchange = {};
}

function marketFor(state, asset) {
  need(typeof asset === 'string' && asset !== NATIVE && Object.hasOwn(state.subnets, asset),
    'unknown subnet market');
  return Object.hasOwn(state.exchange, asset) ? state.exchange[asset] : undefined;
}

function lotSizeFor(state, asset) {
  return state.protocol >= 4 ? BigInt(state.subnets[asset].lotSize ?? DEFAULT_LOT_SIZE) : 1n;
}

// Prices are SILT atoms per lot. Incoming quantities must be whole lots, so
// every remaining order and every fill is a whole lot as well.
function collateral(asset, side, quantity, price, lotSize) {
  return side === 'buy' ? [NATIVE, (quantity / lotSize) * price] : [asset, quantity];
}

function crosses(side, limit, makerPrice) {
  return side === 'buy' ? makerPrice <= limit : makerPrice >= limit;
}

function refund(state, asset, side, order) {
  credit(state, order.owner, ...collateral(asset, side, order.remaining, order.price, lotSizeFor(state, asset)));
}

function cancel(state, actor, action) {
  fields(action, ['type', 'asset', 'id']);
  const market = marketFor(state, action.asset);
  need(typeof action.id === 'string' && /^[1-9][0-9]*$/.test(action.id), 'invalid order ID');
  for (const side of ['buy', 'sell']) {
    const orders = market?.[side] ?? [];
    const index = orders.findIndex(order => order.id === action.id);
    if (index < 0) continue;
    const order = orders[index];
    need(order.owner === actor, 'only the owner can cancel an order');
    refund(state, action.asset, side, order);
    orders.splice(index, 1);
    return { cancelledId: action.id };
  }
  throw new Error('unknown order');
}

function acceptsAtCapacity(opposite, actor, side, price, quantity) {
  // A fully executable taker needs no new slot. Self-crossed makers are cancelled.
  let available = 0n;
  for (const maker of opposite) {
    if (!crosses(side, price, maker.price)) break;
    if (maker.owner !== actor) available += maker.remaining;
    if (available >= quantity) return true;
  }
  return false;
}

function place(state, actor, action) {
  fields(action, ['type', 'asset', 'side', 'quantity', 'price']);
  const { asset, side } = action;
  const market = marketFor(state, asset) ?? { nextId: 1n, buy: [], sell: [] };
  need(side === 'buy' || side === 'sell', 'invalid order side');
  const price = amount(action.price);
  const quantity = amount(action.quantity);
  const lotSize = lotSizeFor(state, asset);
  need(quantity % lotSize === 0n, 'order quantity must be an exact multiple of the market lot size');
  const ownSide = market[side];
  const makerSide = side === 'buy' ? 'sell' : 'buy';
  const opposite = market[makerSide];
  if (ownSide.length >= MAX_ORDERS_PER_SIDE) {
    need(acceptsAtCapacity(opposite, actor, side, price, quantity), 'order book side is full');
  }

  debit(state, actor, ...collateral(asset, side, quantity, price, lotSize));
  state.exchange[asset] = market;
  const trades = [];
  const cancelledSelf = [];
  let consumed = 0;
  let remaining = quantity;
  for (const maker of opposite) {
    if (remaining === 0n || !crosses(side, price, maker.price)) break;
    if (maker.owner === actor) {
      refund(state, asset, makerSide, maker);
      cancelledSelf.push(maker.id);
      consumed++;
      continue;
    }
    const filled = remaining < maker.remaining ? remaining : maker.remaining;
    const buyer = side === 'buy' ? actor : maker.owner;
    const seller = side === 'sell' ? actor : maker.owner;
    credit(state, buyer, asset, filled);
    const lots = filled / lotSize;
    credit(state, seller, NATIVE, lots * maker.price);
    if (side === 'buy' && price > maker.price) {
      credit(state, actor, NATIVE, lots * (price - maker.price));
    }
    trades.push({ makerId: maker.id, quantity: filled.toString(), price: maker.price.toString() });
    maker.remaining -= filled;
    remaining -= filled;
    if (maker.remaining === 0n) consumed++;
  }
  opposite.splice(0, consumed);

  let restingId = null;
  if (remaining > 0n) {
    restingId = market.nextId.toString();
    market.nextId++;
    // Insert after every equally priced predecessor to preserve time priority.
    const index = ownSide.findIndex(order =>
      side === 'buy' ? order.price < price : order.price > price);
    ownSide.splice(index < 0 ? ownSide.length : index, 0, { id: restingId, owner: actor, price, remaining });
  }
  return { restingId, trades, cancelledSelf };
}

export function applyExchange(state, actor, action, height) {
  address(actor, state.protocol ?? 1);
  if (action.type === 'order') return place(state, actor, action);
  if (action.type === 'cancel') return cancel(state, actor, action);
  throw new Error('unknown exchange action');
}

// Walk funded bids in book order. Only the last fill can exceed the fee,
// by strictly less than its price per lot. The payer receives that change.
function bookFee(state, payer, asset, minPrice, maximum, maxChange) {
  need(state.protocol >= 3, 'order-book fees require protocol 3 or later');
  address(payer, state.protocol ?? 1);
  const floor = amount(minPrice);
  const market = marketFor(state, asset);
  const lotSize = lotSizeFor(state, asset);
  const fee = BigInt(state.config.txFee);
  let sold = 0n;
  let proceeds = 0n;
  const matches = [];
  for (const maker of market?.buy ?? []) {
    if (maker.price < floor) break;
    if (maker.owner === payer) continue;
    const neededLots = (fee - proceeds + maker.price - 1n) / maker.price;
    const availableLots = maker.remaining / lotSize;
    const lots = neededLots < availableLots ? neededLots : availableLots;
    const quantity = lots * lotSize;
    sold += quantity;
    proceeds += lots * maker.price;
    matches.push({maker, quantity});
    if (proceeds >= fee) break;
  }
  need(proceeds >= fee, 'insufficient funded bids at the signed minimum price for the transaction fee');

  if (maximum !== undefined) {
    need(sold <= maximum, 'fee sale exceeds maximum tokens');
    need(maxChange === undefined || proceeds - fee <= maxChange, 'fee sale exceeds maximum SILT change');
    debit(state, payer, asset, sold);
    for (const {maker, quantity} of matches) {
      maker.remaining -= quantity;
      credit(state, maker.owner, asset, quantity);
    }
    market.buy = market.buy.filter(order => order.remaining > 0n);
    credit(state, payer, NATIVE, proceeds - fee);
    // The fixed fee left the bids' escrow. Chain execution allocates it once
    // through the same SILT fee pot as a native or provider-sponsored payment.
  }
  return {
    asset, ...(state.protocol >= 4 ? {lotSize: String(lotSize)} : {}),
    nativeFee: String(fee), tokensSold: String(sold),
    nativeProceeds: String(proceeds), nativeChange: String(proceeds - fee),
    fills: matches.map(({maker, quantity}) => ({
      makerId: maker.id, quantity: String(quantity), price: String(maker.price),
    })),
  };
}

// A quote is a snapshot of executable depth. It doesn't reserve bids or require
// spendable tokens yet: the action itself may pay the worker or release escrow.
export function quoteBookFee(state, payer, asset, minPrice = '1') {
  return bookFee(state, payer, asset, minPrice);
}

export function settleBookFee(state, payer, payment) {
  const capped = payment != null && Object.hasOwn(payment, 'maxChange');
  const keys = ['asset', 'minPrice', 'maxTokens'];
  fields(payment, capped ? [...keys, 'maxChange'] : keys);
  let maxChange;
  if (capped) maxChange = payment.maxChange === '0' ? 0n : amount(payment.maxChange);
  return bookFee(state, payer, payment.asset, payment.minPrice, amount(payment.maxTokens), maxChange);
}

function depth(orders) {
  const levels = [];
  for (const order of orders) {
    const last = levels.at(-1);
    if (last?.price === order.price) last.quantity += order.remaining;
    else levels.push({ price: order.price, quantity: order.remaining });
  }
  return levels.map(level => ({ price: level.price.toString(), quantity: level.quantity.toString() }));
}

export function book(state, asset) {
  const market = marketFor(state, asset);
  return {
    ...(state.protocol >= 4 ? {lotSize: String(lotSizeFor(state, asset))} : {}),
    bids: depth(market?.buy ?? []), asks: depth(market?.sell ?? []),
  };
}

export function openOrders(state, asset, owner) {
  address(owner, state.protocol ?? 1);
  const market = marketFor(state, asset);
  const orders = [];
  for (const side of ['buy', 'sell']) {
    for (const order of market?.[side] ?? []) {
      if (order.owner === owner) {
        orders.push({ id: order.id, side, price: order.price.toString(), quantity: order.remaining.toString() });
      }
    }
  }
  return orders;
}

export function exchangeHoldings(state) {
  const totals = new Map();
  for (const [asset, market] of Object.entries(state.exchange)) {
    const lotSize = lotSizeFor(state, asset);
    for (const side of ['buy', 'sell']) {
      for (const order of market[side]) {
        if (state.protocol >= 4) {
          need(order.remaining > 0n && order.remaining % lotSize === 0n, 'invalid resting lot quantity');
        }
        const [currency, locked] = collateral(asset, side, order.remaining, order.price, lotSize);
        totals.set(currency, (totals.get(currency) ?? 0n) + locked);
      }
    }
  }
  return totals;
}
