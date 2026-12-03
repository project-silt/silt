import {supportsRuntime, Reader, fromHex, query, tickerBytes, toHex} from "./network.js";
import {reviewFee} from "./fee-payment.js";

function requireValue(ok, message) {
  if (!ok) throw new Error(message);
}

function hash(value) {
  requireValue(typeof value === "string" && /^(?:0x)?[a-f0-9]{64}$/i.test(value), "Invalid Silt hash or account.");
  return "0x" + value.toLowerCase().replace(/^0x/, "");
}

function heightOf(header) {
  requireValue(header && /^0x[0-9a-f]{1,8}$/i.test(header.number), "Missing block header.");
  return Number.parseInt(header.number, 16);
}

export async function readBuyPlan(call, account, at) {
  const r = await query({call, at}, 16, fromHex(hash(account)), 17);
  const plan = r.opt(() => ({
    ticker: r.ticker(), bps: Number(r.int(2)), maxPrice: String(r.u64()),
    maxSpend: String(r.u64()), pending: String(r.u64()), carry: Number(r.int(2)),
    nextExecution: r.opt(() => r.u32()), last: r.opt(() => ({
      height: r.u32(), spent: String(r.u64()), bought: String(r.u64()), refunded: String(r.u64())
    }))
  }));
  r.done();
  return plan;
}

export async function finalizedState(call, genesis) {
  const [actual, at] = await Promise.all([call("chain_getBlockHash", 0), call("chain_getFinalizedHead")]);
  requireValue(hash(actual) === hash(genesis), "The connected node has a different genesis.");
  const block = hash(at);
  const header = await call("chain_getHeader", block);
  return {call, at: block, height: heightOf(header)};
}

export async function reviewPlan(call, {genesis, account, operation, ticker, feeChoice, feeQuote}) {
  requireValue(operation === "cancel" || operation === "configure", "Unknown purchase plan operation.");
  const s = await finalizedState(call, genesis);
  const [version, state] = await Promise.all([
    call("state_getRuntimeVersion", s.at), call("state_call", "SiltApi_consensus_state", "0x", s.at)
  ]);
  requireValue(version.specName === "silt-sdk" && supportsRuntime(version.specVersion) && version.transactionVersion === 1,
    "Plan signing requires Silt SDK v11 through v27 with transaction version 1.");
  const consensus = new Reader(state);
  consensus.opt(() => consensus.u32()); consensus.opt(() => consensus.u32());
  requireValue(consensus.flag(), "Purchase plans open after the first finalized NPoS block.");
  const id = hash(account);
  const [supply, wallet, plan, subnet] = await Promise.all([
    query(s, 0), query(s, 1, fromHex(id)), readBuyPlan(call, id, s.at),
    operation === "configure" ? query(s, 3, tickerBytes(ticker)) : null
  ]);
  supply.take(7 * 8);
  supply.opt(() => supply.u64());
  const fee = supply.u64();
  supply.done();
  const free = wallet.u64(), nonce = wallet.u64();
  const payment = await reviewFee(s,{account:id.slice(2),free,fee,choice:feeChoice,previous:feeQuote});
  requireValue(operation !== "cancel" || plan !== null, "There is no active purchase plan to cancel.");
  let lotSize = null;
  if (subnet) {
    subnet.take(32 + 4 + 8); // owner, registration height and burn; the lot comes before the variable policy.
    const lot = subnet.u64();
    requireValue(lot > 0n && 1000000000n % lot === 0n, "Invalid alpha market lot.");
    lotSize = String(lot);
  }
  return {operation, ticker: operation === "configure" ? ticker : null, genesis: hash(genesis), account: id.slice(2),
    height: s.height, block: s.at, nonce: String(nonce), free: String(free), fee: String(fee), lotSize, plan,
    ...(payment ? {feeQuote:payment} : {})};
}

export async function submitPlan(call, review, signed) {
  try {
    const fresh = await reviewPlan(call, review);
    requireValue(fresh.height >= review.height &&
      hash(await call("chain_getBlockHash", review.height)) === hash(review.block),
      "This node does not confirm the finalized block you reviewed.");
    requireValue(hash(signed.account) === hash(review.account) && fresh.nonce === review.nonce &&
      fresh.fee === review.fee && fresh.lotSize === review.lotSize,
      "Your account or the fee changed. Review the transaction again.");
    requireValue(["ticker", "bps", "maxPrice", "maxSpend"].every(field =>
      fresh.plan?.[field] === review.plan?.[field]), "Your purchase plan changed. Review the transaction again.");
  } catch (error) {
    error.mayHaveBeenSubmitted = false;
    throw error;
  }
  const returned = await call("author_submitExtrinsic", signed.extrinsic);
  requireValue(hash(returned) === hash(signed.extrinsic_hash), "Submission returned an unexpected extrinsic hash.");
  return hash(returned);
}

async function nonceAt(call, account, at) {
  const r = new Reader(await call("state_call", "SiltApi_account_nonce", hash(account), at));
  const nonce = r.u64(); r.done(); return nonce;
}

// The first finalized block that advanced the sender's nonce contains the transaction or a
// competing one. Binary search also handles a popup reopened after many thousands of blocks.
export async function locatePlanReceipt(call, pending) {
  const s = await finalizedState(call, pending.genesis);
  const nonce = BigInt(pending.nonce);
  requireValue(Number.isSafeInteger(pending.height) && pending.height >= 0 && s.height >= pending.height,
    "This node has not reached the reviewed checkpoint.");
  requireValue(hash(await call("chain_getBlockHash", pending.height)) === hash(pending.block) &&
    hash(await call("chain_getBlockHash", s.height)) === s.at,
    "The node's finalized history disagrees with the wallet checkpoint.");
  if (s.height === pending.height || await nonceAt(call, pending.account, s.at) <= nonce) {
    const deadline = pending.feeQuote?.limits?.validUntil;
    if (Number.isInteger(deadline) && s.height >= deadline) {
      return {height:s.height, block:s.at, fee:null, error:"Fee quote expired before inclusion. No fee was charged."};
    }
    return null;
  }
  let low = pending.height + 1, high = s.height;
  while (low < high) {
    const middle = low + Math.floor((high - low) / 2);
    const at = hash(await call("chain_getBlockHash", middle));
    if (await nonceAt(call, pending.account, at) > nonce) high = middle;
    else low = middle + 1;
  }
  const block = hash(await call("chain_getBlockHash", low));
  const body = (await call("chain_getBlock", block))?.block;
  requireValue(heightOf(body?.header) === low &&
    hash(body.header.parentHash) === hash(await call("chain_getBlockHash", low - 1)), "Missing finalized block history.");
  const expected = pending.extrinsic.toLowerCase();
  const included = body.extrinsics.some(item => {
    if (typeof item === "string") return item.toLowerCase() === expected;
    return Array.isArray(item) && item.length * 2 + 2 === expected.length &&
      item.every(byte => Number.isInteger(byte) && byte >= 0 && byte < 256) && toHex(item) === expected;
  });
  if (!included) return {height: low, block, fee: null, error: "Another finalized transaction used this nonce."};
  const r = await query({call, at: block}, 5, fromHex(hash(pending.tx_id)));
  requireValue(r.flag() && toHex(r.take(32)) === hash(pending.tx_id) &&
    toHex(r.take(32)) === hash(pending.account) && r.u64() === nonce,
    "The finalized receipt does not match the signed transaction.");
  const fee = r.u64(), sold = r.u64(), change = r.u64(), q = pending.feeQuote;
  requireValue(fee === BigInt(pending.fee), "Unexpected fee in finalized receipt.");
  if (q) {
    const lot = BigInt(q.lotSize), limits = q.limits;
    requireValue(low <= limits.validUntil && lot > 0n && sold > 0n && sold % lot === 0n &&
      sold <= BigInt(limits.maxTokens) && change <= BigInt(limits.maxChange) &&
      fee + change >= (sold / lot) * BigInt(limits.minPrice), "Finalized fee sale exceeds its signed limits.");
  } else requireValue(sold === 0n && change === 0n, "Unexpected fee sale in native-fee receipt.");
  const error = r.opt(() => new TextDecoder().decode(r.take(r.count(192))));
  r.done();
  return {height: low, block, fee: String(fee), error,
    ...(q ? {feeTicker:q.ticker, assetSold:String(sold), nativeChange:String(change)} : {})};
}
