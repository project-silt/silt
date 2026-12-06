// State calls and storage reads for one screen share a block hash.
export const LOCAL_ENDPOINT = "http://127.0.0.1:9944";
const PARAMS_KEY = "0x0934b225d29c10c315cd2a2b1fea992b9a6912ecfeb5c6102fecac8201de0a8f";
const RPC_LIMIT = 8 * 1024 * 1024;
const UNIT = 1_000_000_000n;
const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", {fatal: true});

function check(ok, message) {
  if (!ok) throw new Error(message);
}

export function supportsRuntime(version, minimum = 11) {
  return Number.isInteger(version) && version >= minimum && version <= 34;
}

export function supportsSpec(version, minimum = 11) {
  return supportsRuntime(version?.specVersion, minimum) &&
    (version.specVersion >= 32 ? version.specName === "silt-pq" : version.specName === "silt-sdk");
}

export function endpointConfig(input, genesis = "") {
  const url = new URL(input.trim());
  const loopback = ["127.0.0.1", "localhost"].includes(url.hostname);
  check(url.protocol === "https:" || (loopback && url.protocol === "http:"), "Use HTTPS or an HTTP loopback node.");
  check(!url.username && !url.password && !url.hash && !url.search, "Use an RPC endpoint without credentials, a query, or a fragment.");
  const pin = genesis.trim().toLowerCase();
  check(!pin || /^0x[0-9a-f]{64}$/.test(pin), "Enter a 32-byte genesis hash beginning with 0x.");
  check(loopback || pin, "Enter the genesis hash published by your testnet operator.");
  return {endpoint: url.href, genesis: pin, loopback};
}

export function formatUnits(amount) {
  const n = BigInt(amount);
  const part = (n % UNIT).toString().padStart(9, "0").replace(/0+$/, "");
  return (n / UNIT).toLocaleString("en-US") + (part ? "." + part : "");
}

export function toHex(bytes) {
  return "0x" + Array.from(bytes, n => n.toString(16).padStart(2, "0")).join("");
}

export function fromHex(hex) {
  check(typeof hex === "string" && hex.startsWith("0x") && hex.length % 2 === 0 &&
    hex.length <= RPC_LIMIT && !/[^0-9a-fA-F]/.test(hex.slice(2)), "Node returned invalid SCALE bytes.");
  // Avoid building a second array of millions of strings for a full metagraph reply.
  const bytes = new Uint8Array((hex.length - 2) / 2);
  for (let i = 0; i < bytes.length; i++) bytes[i] = parseInt(hex.slice(2 + 2*i, 4 + 2*i), 16);
  return bytes;
}

export class Reader {
  constructor(wire) { this.bytes = fromHex(wire); this.i = 0; }
  take(n) {
    check(n >= 0 && this.i + n <= this.bytes.length, "Node returned truncated SCALE data.");
    const value = this.bytes.subarray(this.i, this.i + n);
    this.i += n;
    return value;
  }
  int(width) {
    const b = this.take(width);
    let n = 0n;
    for (let i = width - 1; i >= 0; i--) n = (n << 8n) | BigInt(b[i]);
    return n;
  }
  byte() { return Number(this.int(1)); }
  u32() { return Number(this.int(4)); }
  u64() { return this.int(8); }
  flag() {
    const b = this.byte(); check(b < 2, "Invalid SCALE flag."); return b === 1;
  }
  opt(read) { return this.flag() ? read() : null; }
  count(limit) {
    const first = this.byte(), mode = first & 3;
    check(mode < 3, "Oversized SCALE length.");
    const rest = this.int((1 << mode) - 1);
    const n = Number(rest * 64n) + (first >> 2);
    check(n <= limit && (mode === 0 || n >= (mode === 1 ? 64 : 16384)), "Invalid SCALE length.");
    return n;
  }
  ticker() {
    const s = decoder.decode(this.take(this.count(12)));
    check(/^[A-Z][A-Z0-9]{1,11}$/.test(s) && s !== "SILT", "Invalid alpha ticker.");
    return s;
  }
  done() { check(this.i === this.bytes.length, "Unexpected trailing SCALE data."); }
}

export function tickerBytes(ticker) {
  check(/^[A-Z][A-Z0-9]{1,11}$/.test(ticker) && ticker !== "SILT", "Invalid alpha ticker.");
  return [ticker.length * 4, ...encoder.encode(ticker)];
}

function hash(value) {
  check(typeof value === "string" && /^0x[0-9a-f]{64}$/i.test(value), "Node returned an invalid block hash.");
  return value.toLowerCase();
}

export async function rpc(endpoint, method, ...params) {
  const response = await fetch(endpoint, {
    method: "POST", headers: {"Content-Type": "application/json"}, credentials: "omit", redirect: "error",
    referrerPolicy: "no-referrer", cache: "no-store", signal: AbortSignal.timeout(8000),
    body: JSON.stringify({jsonrpc: "2.0", id: 1, method, params})
  });
  check(response.ok, "RPC request failed (HTTP " + response.status + ").");
  const stream = response.body.getReader(), chunks = [];
  let length = 0;
  while (true) {
    const {done, value} = await stream.read(); if (done) break;
    length += value.length;
    if (length > RPC_LIMIT) { await stream.cancel(); throw new Error("RPC response exceeds the wallet limit."); }
    chunks.push(value);
  }
  const raw = new Uint8Array(length);
  let offset = 0;
  for (const chunk of chunks) { raw.set(chunk, offset); offset += chunk.length; }
  const reply = JSON.parse(decoder.decode(raw));
  check(reply.jsonrpc === "2.0" && reply.id === 1, "Node returned a mismatched RPC response.");
  // The pinned SDK reports a failed fee/prepayment simulation before pool admission.
  // A timeout, "already imported", or stale nonce can still correspond to a real
  // submission. Leave those to the finalized receipt and signed expiry checks.
  if (method === "author_submitExtrinsic" && !("result" in reply) && reply.error?.code === 1010 &&
      reply.error.message === "Invalid Transaction" &&
      reply.error.data === "Inability to pay some fees (e.g. account balance too low)") {
    const error = new Error("The node rejected this transaction before admission. Refresh the balances and fee quote.");
    error.mayHaveBeenSubmitted = false;
    throw error;
  }
  check(!reply.error && "result" in reply, method + " failed on the connected node.");
  return reply.result;
}

export async function identify(network, request = rpc) {
  const call = (method, ...params) => request(network.endpoint, method, ...params);
  const genesis = hash(await call("chain_getBlockHash", 0));
  check(!network.genesis || network.genesis === genesis, "Genesis mismatch. Check the node and its published hash in Settings.");
  const [name, version] = await Promise.all([call("system_chain"), call("state_getRuntimeVersion", genesis)]);
  check(supportsSpec(version, 10), "This Silt runtime is unsupported by this wallet.");
  return {genesis, name: String(name).slice(0, 100)};
}

function headerNumber(header) {
  check(header && /^0x[\da-f]{1,8}$/i.test(header.number), "Invalid block header.");
  return parseInt(header.number.slice(2), 16);
}

async function consensus(call, at) {
  const r = new Reader(await call("state_call", "SiltApi_consensus_state", "0x", at));
  // The three fields used here are the stable leading fields of ConsensusState.
  r.opt(() => r.u32());
  return {terminal: r.opt(() => r.u32()), pos: r.flag()};
}

export async function snapshot(network, request = rpc) {
  const info = await identify(network, request);
  check(network.genesis === info.genesis, "Connect and pin the network in Settings first.");
  const call = (m, ...p) => request(network.endpoint, m, ...p);
  const [fh, bh] = await Promise.all([call("chain_getFinalizedHead"), call("chain_getBlockHash")]);
  const final = hash(fh), best = hash(bh);
  const [fHeader, state] = await Promise.all([call("chain_getHeader", final), consensus(call, final)]);
  let at = final, height = headerNumber(fHeader), chosen = state;
  if (!state.pos && best !== final) {
    const [bHeader, candidate] = await Promise.all([call("chain_getHeader", best), consensus(call, best)]);
    const bHeight = headerNumber(bHeader);
    if (!candidate.pos && bHeight > height) { at = best; height = bHeight; chosen = candidate; }
  }
  const version = await call("state_getRuntimeVersion", at);
  check(supportsSpec(version, 10), "Unsupported Silt runtime at the selected block.");
  return {...info, call, at, height, version: version.specVersion, finalHeight: headerNumber(fHeader), provisional: at !== final, ...chosen};
}

export async function query(s, kind, payload = [], answerTag = kind) {
  const r = new Reader(await s.call("state_call", "SiltApi_holder_query", toHex([kind, ...payload]), s.at));
  const answer = r.byte();
  if (answer === 13) throw new Error(decoder.decode(r.take(r.count(1024))).slice(0, 200));
  check(answer === answerTag, "Node returned the wrong holder result."); return r;
}

export async function subnetBurn(s, asset) {
  const r = await query(s, 21, asset, 22);
  const issued = r.u64(), burned = r.u64(), circulating = r.u64(), lastBurn = r.u64();
  r.done();
  check(circulating + burned === issued && lastBurn <= burned,
    "Inconsistent subnet issuance and burns at this block.");
  return {issued, burned, circulating, lastBurn};
}

export async function readBondParameters(s) {
  const params = new Reader(await s.call("state_getStorage", PARAMS_KEY, s.at));
  params.take(26); // Genesis parameters up to min_self_bond.
  const minimum = params.u64(), maturity = params.u32();
  params.done();
  check(minimum > 0n && maturity > 0, "Invalid network bonding parameters.");
  return {minimum, maturity};
}

// Twox128("Silt") ++ Twox128("Immature"); Twox64Concat appends a hash and the SCALE u32 unlock height.
const IMMATURE_PREFIX = "0x0934b225d29c10c315cd2a2b1fea992be89521675525f9f1dc8027175510bed4";
const MINING_PAGE = 128;

async function pendingMining(s, account, maturity) {
  const lastMined = Math.min(s.height, s.terminal ?? s.height);
  const through = Math.min(0xffffffff, lastMined + maturity);
  const maxEntries = Math.min(lastMined, Math.max(0, through - s.height));
  const heights = new Set();
  let cursor = null, immature = 0n, nextMiningReward = null;
  while (heights.size < maxEntries) {
    const keys = await s.call("state_getKeysPaged", IMMATURE_PREFIX, MINING_PAGE, cursor, s.at);
    check(Array.isArray(keys) && keys.length <= MINING_PAGE && heights.size + keys.length <= maxEntries,
      "Invalid mining reward queue page.");
    if (!keys.length) break;
    const page = new Map();
    for (const key of keys) {
      check(typeof key === "string" && key.startsWith(IMMATURE_PREFIX) &&
        /^[0-9a-f]{24}$/.test(key.slice(IMMATURE_PREFIX.length)) && (cursor === null || key > cursor),
        "Invalid mining reward storage key.");
      const height = new Reader("0x" + key.slice(-8)).u32();
      check(height > s.height && height <= through && !heights.has(height), "Invalid mining reward unlock height.");
      heights.add(height);
      page.set(key, height);
      cursor = key;
    }
    const sets = await s.call("state_queryStorageAt", keys, s.at);
    check(Array.isArray(sets) && sets.length === 1 && sets[0]?.block === s.at &&
      Array.isArray(sets[0].changes) && sets[0].changes.length === keys.length, "Incomplete mining reward snapshot.");
    for (const entry of sets[0].changes) {
      check(Array.isArray(entry) && entry.length === 2 && page.has(entry[0]), "Unexpected mining reward storage row.");
      const height = page.get(entry[0]);
      page.delete(entry[0]);
      const row = new Reader(entry[1]);
      const owner = toHex(row.take(32)).slice(2), amount = row.u64();
      row.done();
      if (owner === account) {
        immature += amount;
        if (nextMiningReward === null || height < nextMiningReward.height) nextMiningReward = {height, amount};
      }
    }
  }
  return {immature, nextMiningReward, through, complete: true};
}

export async function accounts(s, account) {
  const id = fromHex("0x" + account); check(id.length === 32, "Invalid account identifier.");
  const r = await query(s, 1, id);
  const free = r.u64(), nonce = r.u64(), bonded = r.u64();
  const nominated = r.opt(() => { const n = r.u64(); r.take(32 * r.count(16)); return n; }) ?? 0n;
  let unlocking = 0n;
  for (let n = r.count(64); n > 0; n--) { r.u32(); unlocking += r.u64(); }
  r.take(32); r.opt(() => r.take(32)); r.u64(); r.opt(() => r.u64()); r.done();
  const {maturity} = await readBondParameters(s);
  const pending = await pendingMining(s, toHex(id).slice(2), maturity);
  return {free, nonce, bonded, nominated, unlocking, ...pending};
}

export async function subnetPage(s, after = null, limit = 32) {
  check(Number.isInteger(limit) && limit > 0 && limit <= 32, "Invalid subnet page size.");
  const r = await query(s, 4, [...(after ? [1,...tickerBytes(after)] : [0]),limit,0,0,0]);
  const tickers = Array.from({length:r.count(limit)}, () => r.ticker());
  const next = r.opt(() => r.ticker()); r.done();
  check((!next || (next !== after && tickers.includes(next))) && new Set(tickers).size === tickers.length, "Invalid subnet page.");
  return {tickers: tickers.sort(), next};
}

// Open task and round policies can reward a worker without any enrollment record.
// Only a known epoch policy can rule out present participation from an absent registration.
export function epochPolicy(subnetAfterLot) {
  if (subnetAfterLot.bytes.length - subnetAfterLot.i < 6) return null;
  subnetAfterLot.flag(); subnetAfterLot.u32();
  return subnetAfterLot.byte() === 3;
}

function cursorU64(n) {
  check(typeof n === "bigint" && n >= 0n && n <= (1n << 64n) - 1n, "Invalid order cursor.");
  const value = new Uint8Array(8);
  new DataView(value.buffer).setBigUint64(0,n,true);
  return value;
}

function readOrder(r, lot) {
  const id = r.u64(), owner = toHex(r.take(32)).slice(2), price = r.u64(), quantity = r.u64();
  check(id > 0n && price > 0n && quantity > 0n && quantity % lot === 0n, "Invalid funded offer.");
  return {id, owner, price, quantity};
}

function levelsFor(orders, lot) {
  const amounts = new Map();
  for (const row of orders) amounts.set(row.price, (amounts.get(row.price) ?? 0n) + row.quantity);
  return Array.from(amounts, ([price,quantity]) => ({price:price * (UNIT / lot), quantity}));
}

// Both ends of every cursor are bound to the same finalized block, pair and side.
async function pagedMarket(s, ticker, account, asset, lot, holding, usesEpochs) {
  const pageSize = 16;
  const readPage = async (section, after = null, limit = pageSize) => {
    check(Number.isInteger(limit) && limit >= 1 && limit <= 64, "Invalid order page size.");
    if (section === "Own") {
      check(account && /^[a-f0-9]{64}$/.test(account), "Choose an account to read its orders.");
      const cursor = after === null ? [0] : [1,...cursorU64(after)];
      const r = await query(s,98,[...asset,...fromHex("0x"+account),...cursor,limit,0]);
      const rows = [];
      let previous = after ?? 0n;
      for (let n = r.count(limit); n; n--) {
        const side = r.byte(), row = readOrder(r,lot);
        check(side <= 1 && row.owner === account && row.id > previous, "Invalid account order page.");
        previous = row.id;
        rows.push({...row, side:side === 0 ? "Buy" : "Sell", price:row.price * (UNIT / lot)});
      }
      const next = r.opt(() => r.u64()); r.done();
      check(next === null || rows.length === limit && next === previous, "Invalid account order cursor.");
      return {rows, next};
    }
    check(section === "Buy" || section === "Sell", "Choose bids or asks.");
    const bid = section === "Buy";
    const cursor = after === null ? [0] : [1,...cursorU64(after[0]),...cursorU64(after[1])];
    const r = await query(s,97,[...asset,bid ? 0 : 1,...cursor,limit,0]);
    const lastId = r.u64(), total = r.u64(), rows = [], ids = new Set();
    let previous = after;
    for (let n = r.count(limit); n; n--) {
      const row = readOrder(r,lot);
      check(row.id <= lastId && !ids.has(row.id) && (!previous ||
        (row.price === previous[0] ? row.id > previous[1] : bid ? row.price < previous[0] : row.price > previous[0])),
        "Invalid order identity or price/time priority.");
      ids.add(row.id);
      previous = [row.price,row.id];
      rows.push(row);
    }
    const next = r.opt(() => [r.u64(),r.u64()]); r.done();
    check(BigInt(rows.length) <= total && (after !== null || (BigInt(rows.length) < total) === (next !== null)) &&
      (next === null || rows.length === limit && next[0] === previous[0] && next[1] === previous[1]), "Invalid order page totals or cursor.");
    return {rows, levels:levelsFor(rows,lot), next, total, lastId};
  };
  const [bid, ask, own] = await Promise.all([readPage("Buy"), readPage("Sell"), account ? readPage("Own") : null]);
  check(bid.lastId === ask.lastId, "Market pages disagree at the same block.");
  return {ticker,lot,bids:bid.levels,asks:ask.levels,ownOrders:own?.rows || [],readPage,
    pages:{Buy:bid,Sell:ask,Own:own}, counts:{Buy:bid.total,Sell:ask.total}, sideCapacity:null,
    balance:holding?.balance ?? null, registeredMiner:holding?.registeredMiner ?? null, usesEpochs,
    height:s.height, checkpoint:s.at, account, genesis:s.genesis};
}

// Price a single signed immediate buy against exactly the portion the runtime can inspect.
// Page further only while the requested amount still needs liquidity.
export async function pagedBuyQuote(book, quantity) {
  return pagedImmediateQuote(book, quantity, "Sell");
}

// A fee sale in the same pair consumes the earliest eligible bid lots before the trade.
export async function pagedImmediateQuote(book, quantity, makers, feeQuantity = 0n) {
  check(makers === "Buy" || makers === "Sell", "Invalid maker side.");
  const buy = makers === "Sell";
  let feeRemaining = feeQuantity;
  let page = book.pages[makers], scanned = 0, fills = 0, remaining = quantity, total = 0n;
  while (true) {
    for (const row of page.rows) {
      scanned++;
      if (row.owner === book.account) continue;
      const paid = feeRemaining < row.quantity ? feeRemaining : row.quantity;
      feeRemaining -= paid;
      const available = row.quantity - paid;
      if (!available) continue;
      check(fills < 256, "One trade can fill up to 256 makers. Choose a smaller quantity.");
      fills++;
      const take = remaining < available ? remaining : available;
      total += take / book.lot * row.price;
      remaining -= take;
      if (!remaining) return {price:row.price, total};
    }
    if (!page.next) throw new Error("There are not enough funded " + (buy ? "asks" : "bids") + " from other accounts to fill that quantity.");
    check(scanned < 1024, "This trade exceeds the 1,024-order inspection limit. Choose a smaller quantity.");
    page = await book.readPage(makers,page.next,Math.min(64,1024-scanned));
    check(page.total === book.counts[makers] && page.lastId === book.pages[makers].lastId && page.rows.length > 0,
      "Market page changed within the selected block.");
  }
}

// Browsing beyond the first page freezes this list to its original state root.
// Returning to the top resumes the live view. Cursors retain no historical rows.
export function orderPageView(book, section, navigation) {
  const pinned = navigation && book?.pages && navigation.book.ticker === book.ticker &&
    navigation.book.genesis === book.genesis && navigation.book.account === book.account ? navigation : null;
  const page = pinned?.page || book?.pages?.[section];
  if (!page) return null;
  const start = pinned?.history.at(-1).offset ?? 0n;
  const end = start + BigInt(page.rows.length);
  const position = page.total === undefined ? (page.rows.length ? (start + 1n) + "–" + end : "0") :
    (page.rows.length ? (start + 1n) + "–" + end + " of " : "") + String(page.total);
  return {pinned, page, previous:!!pinned, next:page.next !== null,
    label:position + " · Block " + (pinned?.book || book).height.toLocaleString("en-US")};
}

export async function turnOrderPage(book, section, navigation, forward) {
  const current = orderPageView(book,section,navigation);
  check(current && (forward ? current.next : current.previous), "Order page unavailable.");
  const pinned = current.pinned?.book || book;
  const history = current.pinned?.history || [{cursor:null,offset:0n}];
  const nextHistory = forward ? [...history, {
    cursor:current.page.next, offset:history.at(-1).offset + BigInt(current.page.rows.length),
  }] : history.slice(0,-1);
  if (nextHistory.length === 1) return null;
  const page = await pinned.readPage(section,nextHistory.at(-1).cursor);
  const end = nextHistory.at(-1).offset + BigInt(page.rows.length);
  check(page.rows.length > 0 && (section === "Own" ||
    page.total === pinned.pages[section].total && page.lastId === pinned.pages[section].lastId &&
    end <= page.total && (end < page.total) === (page.next !== null)), "Inconsistent pinned order page.");
  return {book:pinned, history:nextHistory, page};
}

export async function market(s, ticker, account = null) {
  const asset = tickerBytes(ticker);
  const [net, book, holding] = await Promise.all([
    query(s,3,asset), s.version >= 22 ? null : query(s,6,asset),
    account ? query(s,2,[...asset,...fromHex("0x"+account)]) : null
  ]);
  net.take(32+4+8);
  const lot = net.u64(); // Stable Subnet prefix; the versioned work policy follows.
  const usesEpochs = epochPolicy(net);
  check(lot > 0n && UNIT % lot === 0n, "Invalid market lot size.");
  if (s.version >= 22) {
    const wallet = holding ? {balance:holding.u64(), registeredMiner:holding.flag()} : null;
    holding?.done();
    return pagedMarket(s,ticker,account,asset,lot,wallet,usesEpochs);
  }
  const lastId = book.u64(), ownOrders = [], ids = new Set();
  const sideCapacity = s.version >= 21 ? 1024 : 256;
  const executableAsks = [];
  let eligibleAskCount = 0;
  let firstEligibleBid = null;
  const counts = {};
  const levels = (descending) => {
    const amounts = new Map();
    const count = book.count(sideCapacity);
    counts[descending ? "Buy" : "Sell"] = count;
    for (let n = count; n > 0; n--) {
      const id = book.u64(), owner = toHex(book.take(32)).slice(2);
      check(id > 0n && id <= lastId && !ids.has(id), "Invalid order identity.");
      ids.add(id);
      const price = book.u64(), quantity = book.u64();
      check(price > 0n && quantity > 0n && quantity % lot === 0n, "Invalid funded offer.");
      if (owner === account) ownOrders.push({id, side: descending ? "Buy" : "Sell", price: price * (UNIT/lot), quantity});
      if (descending && account && owner !== account && firstEligibleBid === null) {
        firstEligibleBid = {id, price, quantity};
      }
      if (!descending && account && owner !== account) {
        eligibleAskCount++;
        if (executableAsks.length < 256) executableAsks.push({price, quantity});
      }
      amounts.set(price, (amounts.get(price) ?? 0n) + quantity);
    }
    return [...amounts].sort(([a], [b]) => a === b ? 0 : ((a > b) === descending ? -1 : 1))
      .map(([price, quantity]) => ({price: price * (UNIT/lot), quantity}));
  };
  const bids = levels(true), asks = levels(false); book.done();
  let balance = null, registeredMiner = null;
  if (holding) { balance = holding.u64(); registeredMiner = holding.flag(); holding.done(); }
  return {ticker, lot, bids, asks, balance, registeredMiner, usesEpochs, ownOrders, counts, sideCapacity, executableAsks, eligibleAskCount, firstEligibleBid};
}
