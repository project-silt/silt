import {formatUnits, fromHex, query, tickerBytes} from "./network.js";
import {quoteBookFee} from "./fee-rpc.js";

// A reviewed book quote pins its original source and limits through preflight.
export async function reviewFee(s, {account, free, fee, choice, previous, nativeSpend = 0n, withdrawal}) {
  const mode = previous ? previous.source : choice?.mode || "native";
  const native = mode === "native" || (mode === "auto" && BigInt(free) >= fee + nativeSpend);
  if (native) {
    if (BigInt(free) < fee) throw new Error("Your free SILT balance is too low for the network fee. Choose a subnet token or add SILT.");
    return null;
  }
  if (!["auto","token","withdrawal"].includes(mode)) throw new Error("Unknown fee source.");
  const ticker = previous?.ticker || choice?.ticker;
  if (typeof ticker !== "string" || !/^[A-Z][A-Z0-9]{1,11}$/.test(ticker) || ticker === "SILT")
    throw new Error("Choose a subnet token to sell for the network fee.");
  const quote = await quoteBookFee(s,account,ticker,fee,previous?.limits);
  if (previous && quote.lotSize !== previous.lotSize) throw new Error("The fee token's market lot changed. Review again.");
  let source = mode === "withdrawal" ? "withdrawal" : "token";
  if (source === "token") {
    const h = await query(s,2,[...tickerBytes(ticker),...fromHex("0x"+account)]);
    const balance = h.u64(); h.flag(); h.done();
    if (balance < BigInt(quote.tokensSold)) {
      if (mode === "auto" && withdrawal?.ticker === ticker) source = "withdrawal";
      else throw new Error("The fee sale requires " + formatUnits(quote.tokensSold) + " " + ticker + " from your free balance.");
    }
  }
  if (source === "withdrawal" && (withdrawal?.ticker !== ticker || !withdrawal.validator ||
      (previous && previous.validator !== withdrawal.validator)))
    throw new Error("The fee must come from the selected validator’s withdrawal.");
  return {...quote,source,...(source === "withdrawal" ? {validator:withdrawal.validator} : {})};
}

export function feeInstruction(quote) {
  return quote ? {fee:{...quote.limits,...(quote.source === "withdrawal" ? {validator:quote.validator} : {})}} : {};
}

export function feeRows(review) {
  const rows = [["Network fee",formatUnits(review.fee) + " SILT"]];
  const q = review.feeQuote;
  if (!q) return rows;
  const minimumPrice = BigInt(q.limits.minPrice) * (1_000_000_000n / BigInt(q.lotSize));
  rows.push([q.source === "withdrawal" ? "Sell from withdrawal" : "Sell for fee", formatUnits(q.limits.maxTokens) + " " + q.ticker + " maximum"],
    ["Minimum price per " + q.ticker,formatUnits(minimumPrice) + " SILT"],
    ["SILT change at quote",formatUnits(q.nativeChange) + " SILT"],
    ["Fee quote valid through","Block " + q.limits.validUntil.toLocaleString("en-US")]);
  return rows;
}

export function receiptFeeText(receipt) {
  if (receipt.fee == null) return "";
  const text = " · Fee " + formatUnits(receipt.fee) + " SILT";
  return receipt.feeTicker ? text + " · Sold " + formatUnits(receipt.assetSold) + " " + receipt.feeTicker +
    (BigInt(receipt.nativeChange) ? " · Change " + formatUnits(receipt.nativeChange) + " SILT" : "") : text;
}
