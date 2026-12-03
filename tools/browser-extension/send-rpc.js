import {Reader, fromHex, query, supportsRuntime, tickerBytes} from "./network.js";
import {finalizedState} from "./plan-rpc.js";
import {feeInstruction, reviewFee} from "./fee-payment.js";

export function transferGrains(input) {
  if (typeof input !== "string" || !/^(0|[1-9]\d{0,10})(\.\d{1,9})?$/.test(input)) {
    throw new Error("Enter an amount with up to nine decimal places.");
  }
  const [whole, part = ""] = input.split(".");
  const grains = BigInt(whole) * 1_000_000_000n + BigInt(part.padEnd(9, "0"));
  if (grains === 0n || grains >= 1n << 64n) throw new Error("Transfer amount is outside the supported range.");
  return grains;
}

export async function reviewTransfer(call, {genesis, account, to, ticker, amountInput, feeChoice, feeQuote}) {
  if (![account, to].every(value => typeof value === "string" && /^[a-f0-9]{64}$/.test(value)) ||
      typeof ticker !== "string" || !/^[A-Z][A-Z0-9]{1,11}$/.test(ticker)) {
    throw new Error("Choose a Silt receiving account and an asset.");
  }
  const amount = transferGrains(amountInput);
  const s = await finalizedState(call, genesis);
  const native = ticker === "SILT", sender = fromHex("0x" + account);
  const [version, consensus, supply, wallet, alpha] = await Promise.all([
    call("state_getRuntimeVersion", s.at), call("state_call", "SiltApi_consensus_state", "0x", s.at),
    query(s, 0), query(s, 1, sender), native ? null : query(s, 2, [...tickerBytes(ticker), ...sender])
  ]);
  if (version.specName !== "silt-sdk" || !supportsRuntime(version.specVersion) || version.transactionVersion !== 1) {
    throw new Error("Unsupported Silt runtime for transfers.");
  }
  const phase = new Reader(consensus);
  phase.opt(() => phase.u32()); phase.opt(() => phase.u32());
  if (!phase.flag()) throw new Error("Wallet transfers open after the first finalized NPoS block.");
  supply.take(7 * 8); supply.opt(() => supply.u64());
  const fee = supply.u64(); supply.done();
  const free = wallet.u64(), nonce = String(wallet.u64());
  const payment = await reviewFee(s, {account, free, fee, choice:feeChoice, previous:feeQuote, nativeSpend:native ? amount : 0n});
  const balance = native ? free : alpha.u64();
  const reserve = native ? (payment ? 0n : fee) : (payment?.ticker === ticker ? BigInt(payment.limits.maxTokens) : 0n);
  if (balance < amount + reserve) throw new Error("Insufficient spendable " + ticker + " for the transfer and its fee.");
  const request = {operation:"transfer", genesis, nonce, ticker, to, amount:String(amount), ...feeInstruction(payment)};
  return {genesis, account, to, ticker, amountInput, request, feeChoice, fee:String(fee), nonce,
    height:s.height, block:s.at, ...(payment ? {feeQuote:payment} : {})};
}

export async function submitTransfer(call, review, signed) {
  try {
    const fresh = await reviewTransfer(call, {...review, feeChoice:review.feeQuote ? review.feeChoice : {mode:"native"}});
    if (signed.account !== review.account || fresh.fee !== review.fee || fresh.nonce !== review.nonce ||
        fresh.height < review.height || (await call("chain_getBlockHash", review.height))?.toLowerCase() !== review.block) {
      throw new Error("The account, fee or finalized checkpoint changed. Review the transfer again.");
    }
  } catch (error) {
    error.mayHaveBeenSubmitted = false;
    throw error;
  }
  const result = await call("author_submitExtrinsic", signed.extrinsic);
  if (typeof result !== "string" || result.toLowerCase() !== signed.extrinsic_hash) {
    throw new Error("The node returned an unexpected transfer hash.");
  }
}
