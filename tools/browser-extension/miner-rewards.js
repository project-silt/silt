// Both single-task and round receipts describe a specific settlement block. Epoch receipts
// describe a scoring window, which can be settled later. Read the finalized states where
// issuance changed to distinguish these and reconcile receipts with the full issuance delta.
import {supportsRuntime, fromHex, query, subnetBurn, tickerBytes, toHex} from "./network.js";

export const REPORT_BLOCKS = 32;
const zero = {issued:0n, task:null, round:null, epoch:false};

function expect(ok, message = "The node returned invalid subnet reward data.") {
  if (!ok) throw new Error(message);
}
function tag(r, last) { const t = r.byte(); expect(t <= last); return t; }
function vector(r, width, limit) { r.take(width * r.count(limit)); }
function each(r, limit, read) { for (let n = r.count(limit); n > 0; --n) read(); }
function readAccount(r) { return toHex(r.take(32)).slice(2); }

function epochConfig(r) {
  const mode = tag(r, 2);
  if (mode === 2) { r.take(6); tag(r, 2); }
  r.take(18); // tempo, permits, cutoff, bond smoothing, kappa, bond penalty
}
function rules(r) {
  const policy = tag(r, 3);
  if (policy === 1) {
    r.byte();
    each(r, 127, () => {
      const op = tag(r, 8);
      if (op < 2) r.take(op === 0 ? 1 : 8);
    });
  } else if (policy === 2) {
    vector(r, 1, 8192); vector(r, 32, 31); r.byte();
  } else if (policy === 3) epochConfig(r);
  r.take(6); // split
  const admission = tag(r, 2);
  if (admission === 1) { tag(r, 1); r.u64(); }
  if (admission === 2) r.byte();
  if (admission) r.opt(() => r.u32());
  return policy === 3;
}
function assignment(r) {
  const kind = tag(r, 2);
  if (kind === 0) { vector(r, 4, 64); vector(r, 4, 64); }
  if (kind === 1) vector(r, 8, 32);
  if (kind === 2) vector(r, 1, 48);
}
function output(r) {
  if (tag(r, 1)) vector(r, 1, 48);
  else r.take(16);
}
function taskState(r) {
  r.take(8+4+32+4); assignment(r); const bounty = r.u64(); r.u64(); const reviewEscrow = r.u64();
  r.opt(() => output(r)); vector(r, 33, 31);
  return bounty + reviewEscrow;
}
function roundState(r) {
  r.take(8+4); vector(r, 1, 48); r.take(8);
  each(r, 32, () => { r.take(32); assignment(r); });
  each(r, 32, () => r.opt(() => output(r)));
  vector(r, 8, 32); vector(r, 33, 31);
}
function minerRows(r, account, dividends, maxRows = 32, owners = null) {
  let amount = 0n, all = 0n, unattributed = 0n;
  const seen = new Set();
  each(r, maxRows, () => {
    const miner = readAccount(r), credit = r.u64();
    expect(!seen.has(miner)); seen.add(miner);
    const owner = owners?.get(miner);
    if ((owner ?? miner) === account) amount += credit;
    else if (owners && !owner) unattributed += credit;
    all += credit + (dividends ? r.u64() : 0n);
  });
  return {amount, all, unattributed};
}

export function decodeSubnetRewards(r, account) {
  const isOwner = readAccount(r) === account, born = r.u32();
  r.take(16); r.flag(); r.u32(); const epoch = rules(r);
  r.u32(); const issued = r.u64(); r.u64();
  const taskEscrow = r.opt(() => taskState(r)) ?? 0n;
  const task = r.opt(() => {
    const id = r.u64(); r.u32(); const mine = readAccount(r) === account;
    r.opt(() => output(r));
    const accepted = tag(r, 2) === 0, height = r.u32(), minted = r.u64(), bounty = r.u64(), amount = r.u64();
    expect(minted === amount + r.u64() + r.u64()); r.u64();
    return {kind:"Task", id, height, minted, bounty:accepted && mine ? bounty : 0n, amount:mine ? amount : 0n};
  });
  r.opt(() => roundState(r));
  const round = r.opt(() => {
    const id = r.u64(); r.u32(); vector(r, 1, 48);
    const height = r.u32(); tag(r, 2);
    const {amount,all} = minerRows(r, account, false);
    let reviewed = 0n; each(r, 31, () => { r.take(32); reviewed += r.u64(); });
    const owner = r.u64(), minted = r.u64(); expect(minted === all + reviewed + owner);
    return {kind:"Round", id, height, minted, amount, bounty:0n};
  });
  const asks = r.u64(), services = r.u64(); r.done();
  return {born, isOwner, epoch, issued, task, round, taskEscrow, asks, services};
}

export function decodeEpochReward(r, account, lastBurn = 0n, version = 16, owners = null) {
  // Each count is also checked against the remaining bounded RPC payload.
  // v17 UIDs, permits and row lengths use u16 and the limits depend on the subnet mode.
  const bound = version >= 17 ? 65535 : 32;
  const result = r.opt(() => {
    r.opt(() => { r.u32(); epochConfig(r); r.u32(); }); epochConfig(r);
    const through = r.u32(); vector(r, 2, bound);
    each(r, bound, () => r.opt(() => {
      r.take(40); r.flag(); vector(r, 4, bound); vector(r, 2, bound);
    }));
    return r.opt(() => {
      const end = r.u32(), scheduled = r.u64(), minted = r.u64(), owner = r.u64();
      const {amount, all, unattributed} = minerRows(r, account, true, bound, owners);
      expect(end === through && minted === all + owner + lastBurn && minted <= scheduled);
      return {kind:"Epoch", id:end, minted, amount, unattributed, bounty:0n};
    });
  });
  r.done(); return result || null;
}

function legacyOwners(r) {
  const result = new Map();
  r.opt(() => each(r, 32, () => {
    r.take(2); const operator = readAccount(r); r.take(8);
    r.opt(() => r.take(28)); r.opt(() => r.take(16));
    r.take(32); result.set(operator, readAccount(r));
    r.opt(() => r.take(32)); r.opt(() => r.take(32));
  }));
  r.done();
  return result;
}

function decodeIncome(r) {
  const row = r.opt(() => {
    const id = r.u32(), scheduled = r.u64(), minted = r.u64(), owner = r.u64();
    const burned = r.u64(), participants = r.u64(), amount = r.u64();
    expect(minted === owner + burned + participants && minted <= scheduled && amount <= participants);
    return {kind:"Epoch", id, minted, amount, bounty:0n};
  });
  r.done();
  return row ?? null;
}

function sameEarnings(a, b) {
  return a.issued === b.issued && a.task?.id === b.task?.id && a.round?.id === b.round?.id;
}

export async function minerRewards(snap, ticker, account, end = snap.height) {
  expect(snap.pos && !snap.provisional && snap.finalHeight === snap.height &&
    supportsRuntime(snap.version), "Miner reward history requires finalized Silt SDK v11–v27.");
  expect(typeof account === "string" && /^[0-9a-f]{64}$/.test(account), "Choose a wallet to read its rewards.");
  expect(Number.isSafeInteger(end) && end >= 0 && end <= snap.height, "Invalid reward period.");
  const asset = tickerBytes(ticker), states = new Map(), epochs = new Map(), hashes = new Map([[snap.height,snap.at]]);
  const hashAt = async h => {
    if (!hashes.has(h)) {
      const hash = await snap.call("chain_getBlockHash",h);
      expect(/^0x[0-9a-f]{64}$/i.test(hash || ""), "This node is missing finalized history.");
      hashes.set(h, hash);
    }
    return hashes.get(h);
  };
  const get = async (height, epoch = false) => {
    const cache = epoch ? epochs : states;
    if (!cache.has(height)) {
      const at = await hashAt(height), state = {call:snap.call, at};
      if (epoch) {
        let lastBurn = 0n, epochVersion = snap.version;
        if (snap.version >= 15) {
          // A history window can cross a runtime upgrade. Earlier runtimes have no burn query.
          const version = await snap.call("state_getRuntimeVersion",at);
          expect(version.specName === "silt-sdk" && supportsRuntime(version.specVersion));
          epochVersion = version.specVersion;
          if (epochVersion >= 15 && epochVersion < 17) lastBurn = (await subnetBurn(state,asset)).lastBurn;
        }
        if (epochVersion >= 17) {
          const r = await query(state,29,[...asset,...fromHex("0x"+account)],30);
          cache.set(height,decodeIncome(r));
        } else {
          const owners = epochVersion === 16 ? legacyOwners(await query(state,24,asset,25)) : null;
          const r = await query(state,15,asset,16);
          cache.set(height,decodeEpochReward(r,account,lastBurn,epochVersion,owners));
        }
      } else {
        cache.set(height,decodeSubnetRewards(await query(state,3,asset),account));
      }
    }
    return cache.get(height);
  };
  const {born,isOwner} = await get(snap.height);
  expect(end >= born, "This subnet was registered after the selected period.");
  const start = Math.max(born,end-REPORT_BLOCKS+1), left = start-1;
  const rows = [];
  let uncovered = 0n, unattributed = 0n;
  async function collect(low, before, high, after) {
    expect(after.issued >= before.issued);
    if (sameEarnings(before,after)) return;
    if (high > low+1) {
      const mid = Math.floor((low+high)/2), middle = await get(mid);
      await collect(mid,middle,high,after);
      await collect(low,before,mid,middle);
      return;
    }
    const delta = after.issued - before.issued;
    const receipts = [after.task,after.round].filter(r => r?.height === high);
    if (after.epoch && delta > 0n) {
      const receipt = await get(high,true);
      if (receipt && (receipt.id === high || !before.epoch || (await get(low,true))?.id !== receipt.id)) {
        receipts.push(receipt);
      }
    }
    const visibleIssuance = receipts.reduce((sum,row) => sum + row.minted,0n);
    expect(visibleIssuance <= delta);
    // Several catch-up epochs can settle within one block, which retains only the last.
    uncovered += delta - visibleIssuance;
    unattributed += receipts.reduce((sum,row) => sum + (row.unattributed ?? 0n),0n);
    for (const row of receipts) if (row.amount > 0n || row.bounty > 0n) rows.push({...row,height:high});
  }
  await collect(left,left < born ? zero : await get(left),end,await get(end));
  expect((await snap.call("chain_getBlockHash",snap.height)) === snap.at, "The node's finalized history changed. Refresh and try again.");
  return {start,end,born,isOwner,ticker,rows,complete:uncovered === 0n && unattributed === 0n,unattributed,
    amount:rows.reduce((n,r) => n+r.amount,0n), bounties:rows.reduce((n,r) => n+r.bounty,0n)};
}
