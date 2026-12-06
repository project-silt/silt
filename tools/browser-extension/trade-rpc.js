import {supportsSpec, supportsRuntime, fromHex, market, pagedBuyQuote, pagedImmediateQuote, query, Reader} from "./network.js";
import {finalizedState} from "./plan-rpc.js";
import {feeInstruction, reviewFee} from "./fee-payment.js";

const UNIT = 1_000_000_000n;
const U64 = (1n << 64n) - 1n;

function check(condition, message) {
  if (!condition) throw new Error(message);
}

function decimal(input, label) {
  const s = typeof input === "string" ? input.trim() : "";
  check(/^\d{1,30}(?:\.\d{1,9})?$/.test(s), "Enter " + label + " with up to nine decimal places.");
  const [whole, part = ""] = s.split(".");
  const result = BigInt(whole) * UNIT + BigInt(part.padEnd(9, "0"));
  check(result > 0n, "Enter a positive " + label + ".");
  return result;
}

function quoteBuy(book, quantity) {
  // Use individual funded makers in execution order, even when many share one displayed price.
  let remaining = quantity, total = 0n;
  for (const maker of book.executableAsks) {
    const take = remaining < maker.quantity ? remaining : maker.quantity;
    total += (take / book.lot) * maker.price;
    remaining -= take;
    if (remaining === 0n) return {price: maker.price, total};
  }
  check(book.eligibleAskCount <= book.executableAsks.length, "One buy can fill up to 256 makers. Choose a smaller quantity.");
  throw new Error("There are not enough funded asks from other accounts to fill that quantity.");
}

export async function reviewTrade(call, {genesis, account, ticker, operation, quantityInput, priceInput, orderId, feeChoice, feeQuote}) {
  check(["buy", "bid", "ask", "cancelOrder", "sell"].includes(operation), "Unknown market order type.");
  check(typeof account === "string" && /^[a-f0-9]{64}$/.test(account), "Invalid trading account.");
  const s = await finalizedState(call, genesis);
  const version = await call("state_getRuntimeVersion", s.at);
  check(supportsSpec(version) && version.transactionVersion === 1,
    "Market signing requires a supported Silt runtime and transaction format.");
  const [consensusWire, supply, wallet, book] = await Promise.all([
    call("state_call", "SiltApi_consensus_state", "0x", s.at),
    query(s, 0), query(s, 1, fromHex("0x" + account)), market({...s, version: version.specVersion}, ticker, account)
  ]);
  const consensus = new Reader(consensusWire);
  consensus.opt(() => consensus.u32()); consensus.opt(() => consensus.u32());
  check(consensus.flag(), "Trading opens after the first finalized NPoS block.");
  supply.take(7 * 8); supply.opt(() => supply.u64());
  const fee = supply.u64(); supply.done();
  const free = wallet.u64(), nonce = wallet.u64();
  const request = {genesis, nonce: String(nonce), ticker, operation};
  const result = {genesis, account, ticker, operation, quantityInput, priceInput,
    height: s.height, block: s.at, lotSize: String(book.lot), fee: String(fee), free: String(free), nonce: String(nonce), request};
  const factor = UNIT / book.lot;
  let side, quantity, price, total, sellPayment;
  if (operation === "cancelOrder") {
    check(typeof orderId === "string" && /^[1-9][0-9]{0,19}$/.test(orderId), "Invalid order ID.");
    let order = book.ownOrders.find(o => String(o.id) === orderId);
    if (!order && book.readPage) {
      const id = BigInt(orderId);
      check(id <= U64, "Invalid order ID.");
      const page = await book.readPage("Own", id - 1n, 1);
      if (page.rows[0]?.id === id) order = page.rows[0];
    }
    check(order, "That order is no longer open for this wallet.");
    ({side, quantity} = order);
    price = order.price / factor;
    total = quantity / book.lot * price;
    result.orderId = request.orderId = orderId;
  } else {
    quantity = decimal(quantityInput, "quantity");
    check(quantity <= U64 && quantity % book.lot === 0n, "The quantity must fit the chain limit and use whole market lots.");
    side = operation === "ask" || operation === "sell" ? "Sell" : "Buy";
    if (operation === "buy") {
      ({price, total} = book.readPage ? await pagedBuyQuote(book, quantity) : quoteBuy(book, quantity));
      if (priceInput) check(price * factor <= decimal(priceInput, "maximum price"), "The asks exceed your maximum unit price.");
    } else if (operation === "sell") {
      check(book.readPage, "Immediate sales require paged order books.");
      sellPayment = await reviewFee(s, {account,free,fee,choice:feeChoice,previous:feeQuote});
      const soldForFee = sellPayment?.ticker === ticker ? BigInt(sellPayment.tokensSold) : 0n;
      ({price,total} = await pagedImmediateQuote(book,quantity,"Buy",soldForFee));
      if (priceInput) check(price * factor >= decimal(priceInput, "minimum price"), "The bids are below your minimum unit price.");
    } else {
      const perWhole = decimal(priceInput, "limit price");
      check(perWhole % factor === 0n && perWhole / factor <= U64, "Choose a price on this market’s price tick.");
      price = perWhole / factor;
      const opposite = side === "Buy" ? book.asks[0] : book.bids[0];
      check(!opposite || (side === "Buy" ? perWhole <= opposite.price : perWhole >= opposite.price),
        side === "Buy" ? "That bid would trade immediately. Choose a price at or below the best ask, or use Buy now."
          : "That ask would trade immediately. Choose a price at or above the best bid.");
      total = quantity / book.lot * price;
    }
    request.price = String(price);
    request.quantity = String(quantity);
  }
  const maxTotal = quantity / book.lot * price;
  check(maxTotal <= U64 && total <= U64, "The total value exceeds the chain amount limit.");
  const nativeSpend = operation !== "cancelOrder" && side === "Buy" ? maxTotal : 0n;
  const payment = operation === "sell" ? sellPayment : await reviewFee(s,{account,free,fee,nativeSpend,choice:feeChoice,previous:feeQuote});
  if ((operation === "bid" || operation === "ask") && book.counts[side] === book.sideCapacity) {
    // The fee sale runs first. Price/time priority means a sale removes at least
    // one order exactly when it consumes the first eligible bid in full.
    const maker = book.firstEligibleBid;
    const fill = payment?.firstFill;
    const freesBid = side === "Buy" && payment?.ticker === ticker && maker && fill &&
      payment.lotSize === String(book.lot) && fill.id === String(maker.id) &&
      fill.price === String(maker.price) && fill.quantity === String(maker.quantity);
    check(freesBid, "This side of the order book is full.");
  }
  if (payment) {
    result.feeQuote = payment;
    Object.assign(request,feeInstruction(payment));
  }
  if (operation !== "cancelOrder") {
    check(side !== "Buy" || free >= maxTotal + (payment ? 0n : fee), "Your free SILT balance is too low for the maximum order value and fee.");
    const feeAlpha = payment?.ticker === ticker ? BigInt(payment.tokensSold) : 0n;
    check(side !== "Sell" || book.balance >= quantity + feeAlpha, "Your free alpha balance is too low for this ask and its fee.");
  }
  return {...result, side, quantity: String(quantity), pricePerWhole: String(price * factor), total: String(total), maxTotal: String(maxTotal)};
}

export async function submitTrade(call, review, signed) {
  try {
    const fresh = await reviewTrade(call, review);
    check(signed.account === review.account && fresh.nonce === review.nonce && fresh.fee === review.fee &&
      fresh.lotSize === review.lotSize && fresh.height >= review.height &&
      (await call("chain_getBlockHash", review.height))?.toLowerCase() === review.block,
      "The account, checkpoint or fee changed. Review the order again.");
    check(fresh.quantity === review.quantity && fresh.side === review.side &&
      (review.operation === "buy" ? BigInt(fresh.maxTotal) <= BigInt(review.maxTotal) && BigInt(fresh.total) <= BigInt(review.total) &&
        BigInt(fresh.free) >= BigInt(review.maxTotal) + (review.feeQuote ? 0n : BigInt(review.fee)) : review.operation === "sell" ? BigInt(fresh.pricePerWhole) >= BigInt(review.pricePerWhole) && BigInt(fresh.total) >= BigInt(review.total) : fresh.pricePerWhole === review.pricePerWhole),
      "The available order or price changed. Review the order again.");
  } catch (error) {
    error.mayHaveBeenSubmitted = false;
    throw error;
  }
  const returned = await call("author_submitExtrinsic", signed.extrinsic);
  check(typeof returned === "string" && /^0x[0-9a-f]{64}$/i.test(returned) &&
    returned.toLowerCase() === signed.extrinsic_hash, "Submission returned an unexpected extrinsic hash.");
  return returned.toLowerCase();
}
