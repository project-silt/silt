import {supportsSpec, supportsRuntime, formatUnits, fromHex, query, readBondParameters, Reader, tickerBytes, toHex} from "./network.js";
import {finalizedState} from "./plan-rpc.js";
import {feeInstruction, reviewFee} from "./fee-payment.js";

// FRAME Silt::Elected, keyed by the validator's staking account rather than its signing key.
const ELECTED = "0x0934b225d29c10c315cd2a2b1fea992b695a95f137c9dd8cea012412fe7d816d";
const U64 = (1n << 64n) - 1n;
const U128 = (1n << 128n) - 1n;
const PAGE = 16;
function check(ok, reason) { if (!ok) throw new Error(reason); }
function idBytes(id) {
  check(typeof id === "string" && /^[a-f0-9]{64}$/.test(id), "Invalid staking account.");
  return fromHex("0x" + id);
}
const readId = r => toHex(r.take(32)).slice(2);

function decimal(text) {
  check(typeof text === "string" && /^\d{1,20}(?:\.\d{1,9})?$/.test(text.trim()),
    "Enter a positive amount with up to nine decimal places.");
  const [whole, fraction = ""] = text.trim().split(".");
  const n = BigInt(whole) * 1_000_000_000n + BigInt(fraction.padEnd(9, "0"));
  check(n > 0n && n <= U64, "The amount must be positive and fit the chain limit.");
  return n;
}

async function instantExitActive(s) {
  if (s.version < 29) return false;
  const value = await s.call("state_call","SiltStakeExitApi_active","0x",s.at);
  check(value === "0x00" || value === "0x01", "Invalid native unstaking rules at the selected block.");
  return value === "0x01";
}

async function accountState(s, account, instantExit) {
  const r = await query(s, 1, idBytes(account));
  const free = r.u64(), nonce = r.u64(), bonded = r.u64();
  const [nominated, targets] = r.opt(() => [r.u64(), Array.from({length:r.count(16)}, () => readId(r))]) ?? [0n, []];
  const unlocking = Array.from({length:r.count(64)}, () => ({height:r.u32(), amount:String(r.u64())}));
  const signing = readId(r);
  r.opt(() => readId(r));
  const active = r.u64(), suspended = r.opt(() => r.u64());
  r.done();
  const total = unlocking.reduce((sum,x) => sum + BigInt(x.amount), 0n);
  const mature = unlocking.reduce((sum,x) => x.height <= s.height ? sum + BigInt(x.amount) : sum, 0n);
  const protectedStake = !instantExit && active > nominated + bonded ? active - nominated - bonded : 0n;
  check(protectedStake <= total, "Elected backing exceeds this account's locked stake.");
  const available = total - protectedStake;
  return {free:String(free), nonce:String(nonce), bonded:String(bonded), nominated:String(nominated),
    active:String(active), targets, unlocking, signing, suspended, withdrawable:String(instantExit ? total : mature < available ? mature : available)};
}

async function rewardDestination(s, account) {
  if (s.version < 34) return "Free";
  const reader = await query(s,101,idBytes(account));
  const staked = reader.flag();
  reader.done();
  return staked ? "Staked" : "Free";
}

async function nativeStake(s, account, after) {
  const instantExit = await instantExitActive(s);
  const [state, wire, params, payee] = await Promise.all([accountState(s, account, instantExit),
    s.call("state_getStorage", ELECTED, s.at),readBondParameters(s),rewardDestination(s,account)]);
  const r = new Reader(wire ?? "0x00"), rows = [];
  let ownBacking = 0n;
  for (let i = r.count(64); i > 0; i--) {
    const stash = readId(r);
    let backing = 0n, allocation = 0n, previous = "";
    for (let n = r.count(Math.floor((r.bytes.length - r.i) / 40)); n > 0; n--) {
      const owner = readId(r), amount = r.u64();
      check(amount > 0n && owner > previous, "Invalid elected stake allocation.");
      previous = owner; backing += amount;
      if (owner === account) allocation = amount;
    }
    check(backing > 0n && (!rows.length || stash > rows[rows.length-1].account), "Invalid elected validator.");
    rows.push({account:stash, backing:String(backing), allocation:String(allocation),
      commission:null,currentCommission:null,earnings:null});
    ownBacking += allocation;
  }
  r.done();
  check(ownBacking === BigInt(state.active), "Account backing disagrees with the elected allocation.");
  const start = after == null ? 0 : rows.findIndex(v => v.account === after) + 1;
  check(after == null || start > 0, "Elected validator page changed. Return to the first page.");
  const validators = rows.slice(start,start + PAGE);
  await Promise.all(validators.map(async v => {
    const candidate = v.account === account ? state : await accountState(s,v.account,instantExit);
    v.eligible = BigInt(candidate.bonded) > 0n && candidate.suspended === null;
  }));
  return {...state, rewardDestination:payee, canChoosePayee:s.version >= 34, height:s.height, instantExit, unbondDelay:instantExit ? 0 : 32, minimumBond:String(params.minimum),
    elected:rows.some(v => v.account === account), committeeSize:rows.length,
    validators, next: start + PAGE < rows.length ? validators.at(-1).account : null};
}

async function alphaStake(s, account, ticker, after) {
  const asset = tickerBytes(ticker), actor = idBytes(account);
  const cursor = after == null ? [0] : [1,...idBytes(after)];
  const [holding,r] = await Promise.all([
    query(s,2,[...asset,...actor]), query(s,13,[...asset,...cursor,PAGE,0,0,0],14)]);
  const free = String(holding.u64()); holding.flag(); holding.done();
  const validators = Array.from({length:r.count(PAGE)}, () => {
    const account = readId(r), commission = Number(r.int(2));
    r.u32();
    const backing = String(r.u64()), shares = String(r.int(16));
    r.u64(); // lifetime validator commission, not holder earnings.
    return {account,commission,backing,shares,eligible:true};
  });
  const next = r.opt(() => readId(r)), maxTake = Number(r.int(2));
  const windowAfter = r.opt(() => r.u32());
  check(new Set(validators.map(v => v.account)).size === validators.length &&
    (!next || next !== after && validators.at(-1)?.account === next), "Invalid subnet validator page.");
  check(r.count(PAGE) === validators.length, "Subnet commission entries disagree with the validator page.");
  for (const v of validators) {
    v.currentCommission = r.opt(() => Number(r.int(2)));
    check(v.commission <= maxTake && (v.currentCommission === null || v.currentCommission <= maxTake), "Invalid validator commission.");
  }
  r.done();
  await Promise.all(validators.map(async v => {
    const p = await query(s,14,[...asset,...actor,...idBytes(v.account)],15);
    v.allocation = String(p.u64()); v.ownShares = String(p.int(16));
    const deposited = p.int(16), withdrawn = p.int(16);
    v.earnings = String(p.int(16)); v.maxPartial = String(p.u64()); p.done();
    const total = BigInt(v.backing), shares = BigInt(v.shares), own = BigInt(v.ownShares);
    check((total === 0n) === (shares === 0n) && own <= shares, "Invalid subnet stake share ledger.");
    const claim = shares ? total * own / shares : 0n;
    const partial = own ? total * (own - 1n) / shares : 0n;
    const gross = withdrawn + claim;
    const gain = (gross > U128 ? U128 : gross) - deposited;
    check(BigInt(v.allocation) === claim && BigInt(v.maxPartial) === partial &&
      BigInt(v.earnings) === (gain > 0n ? gain : 0n), "Subnet stake position disagrees with the validator share ledger.");
  }));
  return {free, validators, next, windowAfter, targets:[], unlocking:[], active:null, bonded:null, nominated:null, withdrawable:null};
}

export async function readStake(s, account, ticker = "SILT", after = null) {
  check(s.pos && !s.provisional && supportsRuntime(s.version), "Staking requires a supported Silt network with finalized NPoS blocks.");
  return ticker === "SILT" ? nativeStake(s,account,after) : alphaStake(s,account,ticker,after);
}

export async function reviewStake(call, {genesis, account, ticker, operation, destination = null, validator = null, amountInput = "", after = null, feeChoice, feeQuote}) {
  const native = ticker === "SILT";
  check((native ? ["nominate","unbond","unbondSelf","withdraw","setPayee"] : ["delegate","undelegate"]).includes(operation), "Invalid staking operation for this asset.");
  const s = await finalizedState(call,genesis);
  const [version, consensusWire, supply] = await Promise.all([
    call("state_getRuntimeVersion",s.at), call("state_call","SiltApi_consensus_state","0x",s.at),query(s,0)]);
  check(supportsSpec(version) && version.transactionVersion === 1,"Unsupported staking transaction version.");
  const consensus = new Reader(consensusWire);
  consensus.opt(() => consensus.u32()); consensus.opt(() => consensus.u32());
  const snapshot = {...s, pos:consensus.flag(), version:version.specVersion};
  const withPayee = operation === "setPayee" || destination !== null;
  if (withPayee) {
    check(native && ["nominate","setPayee"].includes(operation) && snapshot.version >= 34,
      "This network or action does not support choosing a staking reward destination.");
    check(["Free","Staked"].includes(destination), "Choose a staking reward destination.");
  }
  const position = await readStake(snapshot,account,ticker,after);
  supply.take(56); supply.opt(() => supply.u64()); const fee = supply.u64(); supply.done();
  const payer = native ? position : await accountState(snapshot,account,await instantExitActive(snapshot));
  if (operation === "nominate") {
    check(!feeQuote && (!feeChoice || ["auto","native"].includes(feeChoice.mode)), "The native nomination call requires a SILT fee.");
  }
  const payment = await reviewFee(s,{account,free:payer.free,fee,choice:operation === "nominate" ? null : feeChoice,
    previous:feeQuote,withdrawal:operation === "undelegate" ? {ticker,validator} : null});
  const request = {operation,genesis,nonce:payer.nonce,...feeInstruction(payment)};
  let amount, all = false, row = null, selfExit = null;
  if (withPayee) request.destination = destination;
  if (operation === "setPayee") {
    check(destination !== position.rewardDestination, "This reward destination is already selected.");
    check(destination === "Free" || BigInt(position.bonded) + BigInt(position.nominated) > 0n,
      "Bond or nominate SILT before choosing automatic restaking.");
    amount = 0n;
  } else if (operation === "withdraw") {
    amount = BigInt(position.withdrawable);
    check(amount > 0n, "No mature, released SILT is available to withdraw.");
    all = true;
  } else {
    if (operation === "nominate" || !native) {
      row = position.validators.find(v => v.account === validator);
      check(row && (operation === "undelegate" || row.eligible), "Select an available validator on this page.");
      request.validator = row.account;
    }
    all = operation === "undelegate" && amountInput === "all";
    amount = all ? BigInt(row.allocation) : decimal(amountInput);
    request.amount = all ? null : String(amount);
    if (!native) request.ticker = ticker;
    if (operation === "nominate") {
      check(!BigInt(position.nominated) || position.targets.length === 1 && position.targets[0] === validator,
        "This wallet already has different nomination targets. Use siltcli to change them explicitly.");
      check(BigInt(payer.free) >= amount + fee, "Insufficient SILT for both the nomination and network fee.");
    } else if (operation === "unbond" || operation === "unbondSelf") {
      check(position.instantExit || position.unlocking.length < 64, "Withdraw mature SILT before adding to the unlocking queue.");
      if (operation === "unbondSelf") {
        const remaining = BigInt(position.bonded) - amount;
        check(remaining >= 0n, "Amount exceeds your validator self-bond.");
        check(remaining === 0n || remaining >= BigInt(position.minimumBond),
          "Leave at least " + formatUnits(position.minimumBond) + " SILT bonded, or request the entire validator bond.");
        selfExit = {remaining:String(remaining),minimum:position.minimumBond,elected:position.elected,sole:position.elected && position.committeeSize === 1};
      } else check(amount <= BigInt(position.nominated), "Amount exceeds your nominated SILT.");
    } else if (operation === "delegate") {
      const sale = payment?.ticker === ticker ? BigInt(payment.tokensSold) : 0n;
      check(amount + sale <= BigInt(position.free), "The total for this stake and fee exceeds your free alpha balance.");
      const total = BigInt(row.backing), shares = BigInt(row.shares);
      if (total) {
        const issued = amount * shares / total;
        check(issued > 0n && (BigInt(row.ownShares)+issued) * (total+amount) / (shares+issued) > BigInt(row.allocation),
          "Deposit is too small at the current stake share price.");
      }
    } else {
      check(BigInt(row.ownShares) > 0n, "No stake with this validator.");
      const sale = payment?.source === "withdrawal" ? BigInt(payment.tokensSold) : 0n;
      const gross = all ? amount : amount + sale;
      check(sale <= BigInt(row.allocation), "This stake cannot cover the fee sale.");
      check(gross <= BigInt(row.allocation) && (all || gross === BigInt(row.allocation) || gross <= BigInt(row.maxPartial)),
        "Choose a smaller partial withdrawal or withdraw the whole position.");
    }
  }
  return {genesis,account,ticker,operation,destination,validator,amountInput,after,request,amount:String(amount),all,fee:String(fee),
    previousDestination:position.rewardDestination,instantExit:position.instantExit,free:position.free,nonce:payer.nonce,height:s.height,block:s.at,commission:row?.commission ?? null,currentCommission:row?.currentCommission ?? null,
    ...(selfExit ? {selfExit} : {}), ...(payment ? {feeQuote:payment} : {})};
}

export async function submitStake(call,review,signed) {
  try {
    const fresh = await reviewStake(call,review);
    check(fresh.height >= review.height && (await call("chain_getBlockHash",review.height))?.toLowerCase() === review.block,
      "Your node no longer confirms the reviewed checkpoint.");
    check(signed.account === review.account && fresh.nonce === review.nonce && fresh.fee === review.fee &&
      fresh.instantExit === review.instantExit && fresh.previousDestination === review.previousDestination && fresh.commission === review.commission && fresh.currentCommission === review.currentCommission &&
      (!review.selfExit || (fresh.selfExit.remaining === review.selfExit.remaining && fresh.selfExit.minimum === review.selfExit.minimum &&
        fresh.selfExit.elected === review.selfExit.elected && fresh.selfExit.sole === review.selfExit.sole)) &&
      (fresh.amount === review.amount || review.all && BigInt(fresh.amount) >= BigInt(review.amount)),
      "The account, available stake, fee or commission changed. Review the transaction again.");
  } catch (error) { error.mayHaveBeenSubmitted = false; throw error; }
  const result = await call("author_submitExtrinsic",signed.extrinsic);
  check(typeof result === "string" && result.toLowerCase() === signed.extrinsic_hash, "Unexpected staking transaction hash.");
  return result.toLowerCase();
}
