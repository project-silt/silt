import {fromHex, query, tickerBytes} from "./network.js";

const U64 = (1n << 64n) - 1n;
const WINDOW = 32; // Same validity window as the CLI's book-fee withdrawal quote.
function check(condition, message) { if (!condition) throw new Error(message); }
function u64(value, min) {
  check((typeof value === "bigint" || typeof value === "string" && /^(0|[1-9][0-9]{0,19})$/.test(value) ||
    Number.isSafeInteger(value)) && BigInt(value) >= min && BigInt(value) <= U64, "Invalid fee sale limit.");
  return BigInt(value);
}

// The runtime quotes executable bids at this finalized hash, skipping the payer's own
// orders. Validate the fills and the last lot independently before presenting the sale.
export async function quoteBookFee(s, account, ticker, fee, original = null) {
  check(typeof account === "string" && /^[a-f0-9]{64}$/.test(account), "Invalid fee payer.");
  check(Number.isSafeInteger(s.height) && s.height >= 0 && s.height < 0xffffffff, "Invalid fee quote height.");
  const expectedFee = u64(fee,1n);
  const floor = original ? u64(original.minPrice,1n) : 1n;
  if (original) {
    check(original.ticker === ticker && Number.isInteger(original.validUntil) && original.validUntil <= 0xffffffff &&
      original.validUntil > s.height, "The fee quote expired or changed. Review this transaction again.");
  }
  const floorBytes = new Uint8Array(8);
  new DataView(floorBytes.buffer).setBigUint64(0,floor,true);
  const payload = [...tickerBytes(ticker), ...fromHex("0x"+account), ...floorBytes];
  let r;
  try { r = await query(s,7,payload); }
  catch (error) {
    if (error.message === "insufficient funded bids") {
      throw new Error("There are not enough funded bids from other accounts to cover the fee in " + ticker + ".");
    }
    throw error;
  }
  check(r.ticker() === ticker, "The node quoted the wrong fee token.");
  const lot = r.u64(), nativeFee = r.u64(), sold = r.u64(), proceeds = r.u64(), change = r.u64();
  check(nativeFee === expectedFee && lot > 0n && 1_000_000_000n % lot === 0n, "Invalid fee or market lot in the quote.");
  const count = r.count(256), ids = new Set();
  let totalSold = 0n, totalProceeds = 0n, lastPrice = null, lastId = 0n, firstFill = null;
  for (let i = 0; i < count; i++) {
    const id = r.u64(), price = r.u64(), quantity = r.u64();
    check(id > 0n && !ids.has(id) && price >= floor && quantity > 0n && quantity % lot === 0n &&
      (lastPrice === null || price < lastPrice || price === lastPrice && id > lastId) &&
      totalProceeds < nativeFee, "Invalid funded bid in the fee quote.");
    if (i === 0) firstFill = {id:String(id), price:String(price), quantity:String(quantity)};
    ids.add(id);
    lastId = id; lastPrice = price;
    totalSold += quantity;
    totalProceeds += (quantity / lot) * price;
  }
  r.done();
  check(count > 0 && sold === totalSold && proceeds === totalProceeds && proceeds === nativeFee + change &&
    change < lastPrice, "The fee sale does not reconcile to the minimum whole market lots.");
  const limits = original || {ticker,minPrice:String(lastPrice),maxTokens:String(sold),maxChange:String(change),
    validUntil:Math.min(0xffffffff,s.height+WINDOW)};
  check(sold <= u64(limits.maxTokens,1n) && change <= u64(limits.maxChange,0n),
    "The funded bids changed beyond the reviewed fee limits. Review this transaction again.");
  return {ticker,lotSize:String(lot),nativeFee:String(nativeFee),tokensSold:String(sold),
    nativeProceeds:String(proceeds),nativeChange:String(change),firstFill,limits};
}
