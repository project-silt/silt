import {supportsRuntime, endpointConfig, LOCAL_ENDPOINT, formatUnits as units, identify, snapshot, accounts, subnetPage, market, orderPageView, turnOrderPage} from "./network.js";
import {parseAddress, createWallet, unlockWallet, importWalletKey, exportWalletKey, importBittensorWallet,
  importBittensorKeyFile, exportBittensorKeyFile, signBuyPlan, signTrade} from "./wallet.js";
import {readBuyPlan, reviewPlan, submitPlan, locatePlanReceipt} from "./plan-rpc.js";
import {reviewTrade, submitTrade} from "./trade-rpc.js";
import {buyTerms} from "./plan-input.js";
import {finishTracking} from "./tracking.js";
import {mountFeePicker} from "./fee-picker.js";
import {feeInstruction, feeRows, receiptFeeText} from "./fee-payment.js";

import {mountStaking} from "./staking-ui.js";
import {mountMinerRewards} from "./miner-ui.js";
import {mountMarkets} from "./markets-panel.js";
import {mountSend} from "./send-ui.js";
import {mountPortfolio,readHoldings} from "./portfolio.js";

const params = new URLSearchParams(location.search);
const validTicker = value => typeof value === "string" && /^[A-Z][A-Z0-9]{1,11}$/.test(value);
const expanded = params.get("display") === "full";
document.documentElement.classList.toggle("expanded", expanded);
const routes = new Set(["wallet","markets","staking","miners","plans","settings","accounts"]);
const $ = id => document.getElementById(id);
const tradeFeePicker = mountFeePicker($("trade-fee-picker"),"trade");
const planFeePicker = mountFeePicker($("plan-fee-picker"),"plan");
const show = (id, visible) => { $(id).hidden = !visible; };
const put = (id, content) => { $(id).textContent = content; };
const db = chrome.storage.local;
const get = async key => (await db.get(key))[key];
const save = (key, value) => db.set({[key]: value});
const short = s => s.slice(0, 8) + "…" + s.slice(-7);
const state = {profile: null, saved: [], network: null, snap: null, holdings: null, asset: "", page: [null], next: null,
  review: null, pending: null, plan: null, receipt: null, market: null, tradeMode: null, tradeReview: null,
  tradeReceipt: null, stakeReceipt: null, sendReceipt: null, marketPage: null, alphaHoldings:null, advanced:false, unlocked: false, view: "wallet", epoch: 0, busy: false};
const staking = mountStaking($("staking"), {
  getContext: () => state, openAccounts: () => view("accounts"), openSettings: () => view("settings"), stopTracking,
  onSign: async (...args) => {
    if (state.busy) throw new Error("Finish the current action first.");
    state.busy = true;
    try { return await signAndTrack(...args); }
    finally { state.busy = false; }
  }
});
const send = $("fork-send") && mountSend($("fork-send"), {context:() => state, handled, onSign:signAndTrack, stopTracking});
const miners = mountMinerRewards($("miners"));
const minerHint = document.createElement("p"); minerHint.className="hint";minerHint.id="miner-role-hint";minerHint.hidden=true;
minerHint.textContent="No current miner registration found. You can still view past payouts.";
$("miners").querySelector(".title-row").after(minerHint);
function openMarket(ticker) {
  if (state.busy || !state.marketPage?.tickers.includes(ticker)) return;
  if (state.asset !== ticker) resetTicket();
  state.asset = ticker; view("markets"); void refresh();
}
const updatePortfolio = mountPortfolio($("portfolio-assets"),openMarket);
const marketPanel = mountMarkets(openMarket);
const rewardButton = document.querySelector("nav [data-view=miners]");
function setMode(advanced) {
  state.advanced=advanced;
  document.documentElement.classList.toggle("advanced",advanced);
  $("simple-view").setAttribute("aria-pressed",String(!advanced));
  $("advanced-view").setAttribute("aria-pressed",String(advanced));
  renderSections();
}
function placeViewSwitch() {
  const host = expanded && matchMedia("(min-width:760px)").matches
    ? document.querySelector(".toolbar") : $(state.view)?.querySelector(".title-row");
  if (host && $("view-switch").parentElement !== host) host.append($("view-switch"));
}
window.matchMedia("(min-width:760px)").addEventListener("change",placeViewSwitch);
function renderSections() {
  send?.render();
  staking.render();
  const complete = state.profile && state.snap?.pos && !state.snap.provisional && state.alphaHoldings && !state.marketPage?.next && state.page.length===1;
  const inactive = !!complete && state.alphaHoldings.every(h=>h.usesEpochs===true && !h.registered);
  rewardButton.classList.toggle("inactive-role",inactive);
  rewardButton.title = inactive ? "No current miner registration. Open past rewards." : "Subnet miner rewards";
  $("miner-role-hint").hidden=!inactive;
  miners.update({snap:state.snap, profile:state.profile, visible:state.view === "miners", ticker:state.asset});
  if (state.view === "wallet") updatePortfolio(state.alphaHoldings,state.marketPage,state.page.length>1,state.advanced);
  if (state.view === "markets") marketPanel.update(state.snap,state.marketPage,state.market);
}
function message(id, text = "") { put(id, text); show(id, Boolean(text)); }
function clearReview() {
  staking.clearReview();
  send?.clear();
  state.review = null;
  $("sign-password").value = "";
  show("confirmation", false);
  state.tradeReview = null;
  $("trade-password").value = "";
  show("trade-confirmation", false);
}
function resetTicket() {
  clearReview();
  state.tradeMode = null;
  $("trade-form").reset();
}
function view(tab, fromHistory = false) {
  if (state.view !== tab) {
    document.querySelector("main").scrollTop=0;
    clearReview();
    document.querySelectorAll('input[type=password]').forEach(input => { input.value = ""; });
    $("wallet-file").value = "";
    message("error"); message("notice");
  }
  if (expanded && !fromHistory && routes.has(tab) && location.hash !== "#" + tab) history.pushState(null,"","#" + tab);
  state.view = tab; placeViewSwitch();
  for (const s of document.querySelectorAll(".tab")) s.hidden = s.id !== tab;
  for (const b of document.querySelectorAll("nav button")) {
    if (b.dataset.view === tab || (b.dataset.view === "wallet" && ["accounts","account-entry"].includes(tab))) b.setAttribute("aria-current","page");
    else b.removeAttribute("aria-current");
  }
  renderPlan(); renderTrade(); renderSections();
}
function handled(task) {
  return async event => {
    event?.preventDefault();
    if (state.busy) return;
    state.busy = true;
    const button = event?.submitter;
    if (button) button.disabled = true;
    message("error"); message("notice");
    try { await task(event); }
    catch (error) { message("error", error.message || String(error)); }
    finally { state.busy = false; if (button) button.disabled = false; }
  };
}
const on = (id, action, task) => $(id).addEventListener(action, handled(task));
function entry(mode) {
  view("account-entry");
  for (const op of ["create","watch","import","bittensor"]) show(op + "-form", op === mode);
  put("entry-title", {create:"Create account",watch:"Watch address",import:"Import wallet",bittensor:"Use Bittensor account"}[mode]);
}
function renderProfile() {
  const p = state.profile;
  show("onboarding", !p); show("account-wallet", !!p); show("account-open", !!p);
  show("picker-label", !!p); show("account-tools", !!p);
  $("account-picker").replaceChildren(...state.saved.map(a => new Option(short(a.address) + (a.vault ? a.vault.scheme === "sr25519" ? " · sr25519" : " · ML-DSA" : " · watch"), a.account)));
  show("toolbar-account",!!p);
  if (!p) return;
  $("toolbar-account").querySelector("span").textContent = short(p.address);
  $("toolbar-account").title = p.address;
  $("account-picker").value = p.account;
  put("short-address", short(p.address)); put("full-address", p.address); $("copy-address").title = p.address;
  put("account-kind", p.vault ? p.vault.scheme === "sr25519" ? "Bittensor sr25519 · classical signing" : "ML-DSA-65 wallet" : "Watch-only address");
  show("receiving-caption",!!p.bittensorAddress); show("bittensor-identity",!!p.bittensorAddress);
  put("linked-address",p.bittensorAddress || "");
  put("export-hint",p.vault?.scheme === "sr25519" ? "The siltcli key file uses your current wallet password." :
    "This downloads the unencrypted spending key. Anyone with the file can spend funds. Keep it private.");
  put("wallet-mode", p.vault ? (state.unlocked ? "Unlocked" : "Locked") : "Watch only");
  show("unlock-form", !!p.vault && !state.unlocked); show("unlocked-tools", !!p.vault && state.unlocked);
}
async function select(p, unlocked = false, persist = true) {
  ++state.epoch;
  state.profile = p; state.unlocked = unlocked; state.plan = null; state.pending = null; state.receipt = null;
  state.market = null; state.tradeReceipt = null; state.stakeReceipt = null; state.sendReceipt = null; state.marketPage = null; resetTicket(); clearAccountAmounts(); renderProfile();
  if (persist) await save("activeAccount", p.account);
  await refresh();
}
async function storeProfile(item, unlocked) {
  const key = "account:" + item.account;
  const p = await navigator.locks.request(key, async () => {
    const existing = await get(key);
    // A watch request in a second popup must preserve the saved spending wallet.
    const profile = !item.vault && existing?.vault ? existing
      : {address:item.address,account:item.account,vault:item.vault || null,
        ...(item.bittensorAddress ? {bittensorAddress:item.bittensorAddress} : {})};
    await db.set({[key]:profile,activeAccount:profile.account});
    return profile;
  });
  state.saved = [...state.saved.filter(a => a.account !== p.account),p];
  view("wallet"); await select(p, unlocked, false);
}
function clearAccountAmounts() {
  state.holdings = null; state.alphaHoldings = null;
  for (const id of ["free-balance","bonded","nominated","unlocking","immature","wallet-alpha"]) put(id, "—");
  show("alpha-wallet-row",false); show("maturity-note",false);
}
function clearNetwork() {
  resetTicket(); clearAccountAmounts(); state.snap = null; state.plan = null; state.next = null; state.market = null; state.marketPage = null;
  $("asset").replaceChildren(); $("asset").disabled = true;
  $("prev-page").disabled = true; $("next-page").disabled = true;
  for (const id of ["snapshot","network-details","market-content"]) show(id,false);
  $("net-open").title="Network settings"; $("net-open").setAttribute("aria-label","Network settings");
  $("net-open").classList.remove("connected"); put("net-label",state.network ? "Offline" : "Connect node");
  put("market-empty","Connect a node to read its order books."); show("market-empty",true); renderPlan(); renderSections();
}
function renderSnapshot(s) {
  put("net-label", expanded ? s.name : s.name === "Silt Personal Localnet" ? "Localnet" : s.name); $("net-open").setAttribute("aria-label",s.name+" · network settings"); $("net-open").title=s.name; $("net-open").classList.add("connected"); show("network-details",true);
  put("chain-name",s.name); put("phase",s.pos ? "Nominated proof of stake" : "Proof of work");
  put("final-height",s.finalHeight.toLocaleString("en-US")); put("pinned",s.genesis);
  put("snapshot-text", (s.provisional ? "Mined · provisional" : "Finalized") + " · Block " + s.height.toLocaleString("en-US"));
  $("snapshot").classList.toggle("provisional",s.provisional); show("snapshot",true);
}
function renderAccount(a) {
  state.holdings = a;
  for (const [id,k] of [["free-balance","free"],["bonded","bonded"],["nominated","nominated"],["unlocking","unlocking"],["immature","immature"]]) {
    put(id,units(a[k]));
    $(id).closest(".ledger > div")?.classList.toggle("advanced-only",a[k] === 0n);
  }
  document.querySelector(".balance-detail").classList.toggle("empty-native",![a.bonded,a.nominated,a.unlocking,a.immature].some(n=>n>0n));
  show("maturity-note",!a.complete);
  if (!a.complete) put("maturity-note","Pending amount covers mining rewards unlocking through block " + a.through + ".");
}
function priceRows(id, levels) {
  const peak = levels.reduce((n,l)=>l.quantity>n?l.quantity:n,0n);
  const rows = levels.map(level => {
    const tr = document.createElement("tr");
    tr.insertCell().textContent = units(level.price);
    const cell=tr.insertCell(), amount=document.createElement("span"), depth=document.createElement("meter");
    depth.min=0;depth.max=1000;depth.value=Number(level.quantity*1000n/peak);
    depth.className="row-depth";depth.setAttribute("aria-hidden","true");
    amount.textContent=units(level.quantity);cell.append(depth,amount);
    return tr;
  });
  if (!rows.length) {
    const tr = document.createElement("tr"), td = tr.insertCell(); td.colSpan = 2;
    td.textContent = id === "bids" ? "No funded bids" : "No funded asks"; rows.push(tr);
  }
  $(id).replaceChildren(...rows);
}
const orderNavigation = {Buy:null, Sell:null, Own:null};
const pendingPage = new Set();
function pageFor(book, section) {
  const page = orderPageView(book,section,orderNavigation[section]);
  const visible = !!page && (page.previous || page.next);
  show("order-pager-"+section,visible);
  if (visible) {
    put("order-range-"+section,page.label);
    $("order-back-"+section).disabled = !page.previous || pendingPage.has(section);
    $("order-more-"+section).disabled = !page.next || pendingPage.has(section);
  }
  return page?.page;
}
function showDepth(book) {
  const buys = pageFor(book,"Buy"), sells = pageFor(book,"Sell");
  $("bids").closest(".books").classList.toggle("paged",!!book.pages);
  for (const id of ["bids","asks"])
    $(id).closest("table").tHead.rows[0].cells[1].textContent = book.pages ? "Size on page" : "Size";
  show("book-truncated",!book.pages && (book.bids.length>5 || book.asks.length>5));
  priceRows("bids", buys?.levels || book.bids);
  priceRows("asks", sells?.levels || book.asks);
}
function renderBook(page, m) {
  if (state.market?.ticker !== m?.ticker) resetTicket();
  if (state.market?.ticker !== m?.ticker || state.market?.genesis !== m?.genesis || state.market?.account !== m?.account) {
    for (const section of ["Buy","Sell","Own"]) orderNavigation[section] = null;
  }
  state.market = m;
  if (m && !state.tradeMode) state.tradeMode="buy";
  state.next = page.next; state.asset = m?.ticker || "";
  if (Array.from($("asset").options,o=>o.value).join("/")!==page.tickers.join("/"))
    $("asset").replaceChildren(...page.tickers.map(t => new Option(t+" / SILT", t)));
  $("prev-page").closest(".pager").hidden=state.page.length<=1 && !page.next;
  $("asset").value = state.asset; $("asset").disabled = !m;
  $("prev-page").disabled = state.page.length <= 1; $("next-page").disabled = !page.next;
  show("market-content",!!m); show("market-empty",!m); show("alpha-wallet-row",m?.balance != null);
  if (!m) { put("market-empty","No registered subnets at this block."); renderTrade(); return; }
  if (m.balance !== null) { put("wallet-alpha-title","Spendable " + m.ticker); put("wallet-alpha",units(m.balance)); }
  put("best-bid",m.bids.length ? units(m.bids[0].price) : "—"); put("best-ask",m.asks.length ? units(m.asks[0].price) : "—");
  put("price-unit","SILT per " + m.ticker);
  put("lot","Sizes in " + m.ticker + ". One market lot is " + units(m.lot) + " " + m.ticker + ".");
  showDepth(m);
  renderTrade();
}
const recordKey = (type, s = state.snap, p = state.profile) => type + ":" + s.genesis + ":" + p.account;
function receiptSlot(category) {
  return {stake:"stakeReceipt",trade:"tradeReceipt",send:"sendReceipt"}[category] || "receipt";
}
async function readPlanState(s,p) {
  const pendingKey = recordKey("pending",s,p), types = ["receipt","tradeReceipt","stakeReceipt","sendReceipt"];
  const [plan, saved] = await Promise.all([s.pos && supportsRuntime(s.version) ? readBuyPlan(s.call,p.account,s.at) : null,
    db.get([pendingKey,...types.map(type => recordKey(type,s,p))])]);
  const receipts = Object.fromEntries(types.map(type => [type,saved[recordKey(type,s,p)]]));
  let pending = saved[pendingKey], trackingError = null;
  if (pending) {
    let verified;
    try { verified = await locatePlanReceipt(s.call,pending); }
    catch (error) { trackingError = error.message; }
    if (verified) {
      const slot = receiptSlot(pending.category);
      if (slot !== "receipt") Object.assign(verified,{ticker:pending.ticker,quantity:pending.quantity,
        ...(pending.operation ? {operation:pending.operation} : {}), ...(pending.to ? {to:pending.to} : {})});
      const current = await finishTracking(db,navigator.locks,pendingKey,recordKey(slot,s,p),pending,verified);
      pending = current.pending;
      receipts[slot] = current.receipt;
    }
  }
  return {plan,pending,...receipts,trackingError};
}
async function refresh() {
  const epoch = ++state.epoch, network = state.network, p = state.profile;
  if (!network) { clearNetwork(); return; }
  try {
    const s = await snapshot(network);
    if (epoch !== state.epoch) return;
    const [page, a, plans] = await Promise.all([subnetPage(s,state.page.at(-1),8),p ? accounts(s,p.account) : null,p ? readPlanState(s,p) : {}]);
    if (epoch !== state.epoch) return;
    const ticker = page.tickers.includes(state.asset) ? state.asset : page.tickers[0];
    const m = ticker ? await market(s,ticker,p?.account) : null;
    if (epoch !== state.epoch) return;
    const holdings = await readHoldings(s,p,page,m,state.page.length===1).catch(()=>null);
    if (epoch !== state.epoch) return;
    state.snap = s; Object.assign(state,{plan:null,pending:null,receipt:null,tradeReceipt:null,stakeReceipt:null,sendReceipt:null,trackingError:null},plans); state.marketPage = page; state.alphaHoldings=holdings;
    renderSnapshot(s); if (a) renderAccount(a); renderBook(page,m); renderPlan(); renderSections();
  } catch (error) {
    if (epoch === state.epoch) { clearNetwork(); message("error","Node unavailable: " + error.message); }
  }
}
function textElement(tag,text) {
  const el = document.createElement(tag); el.textContent = text; return el;
}
const tradeNames = {buy:"Buy now",bid:"Place bid",ask:"Place ask",cancelOrder:"Cancel order"};
function renderTrade() {
  const {market:m,profile:p,snap:s,tradeMode:mode,tradeReview:review,pending} = state;
  if (!m || !s) return;
  const supported = s.pos && supportsRuntime(s.version);
  const canPreview = supported && !!p && !pending;
  for (const op of ["buy","bid","ask"]) {
    const b = $("trade-" + op);
    b.disabled = !canPreview || !!review;
    b.setAttribute("aria-pressed",String(mode === op));
  }
  let help = "";
  if (!p) help = "Choose an account to trade.";
  else if (!supported) help = "Trading requires a finalized NPoS market on a supported Silt runtime.";
  else if (!p.vault) help = "Watch only. You can preview orders. Choose a signing account to place one.";
  else if (pending?.category === "send") help = "A transfer is pending. Open Wallet to track it.";
  else if (pending && pending.category !== "trade") help = pending.category === "stake" ? "A staking transaction is pending. Open Staking to track it." : "A purchase plan transaction is pending. Open Plans to track it.";
  show("trade-access",!!help);
  put("trade-access-text",help);
  show("trade-accounts",!p || !p.vault);
  show("trade-form",canPreview && !!mode && !review);
  show("trade-confirmation",!!review);
  show("trade-sign-form",!!p?.vault);
  if (mode) {
    put("trade-title",mode === "buy" ? "Buy " + m.ticker : tradeNames[mode]);
    put("trade-quantity-label","Quantity (" + m.ticker + ")");
    put("trade-price-label","Limit price (SILT per " + m.ticker + ")");
    const available = mode === "ask" ? m.balance : state.holdings?.free;
    put("trade-available",available == null ? "" : "Available " + units(available) + " " + (mode === "ask" ? m.ticker : "SILT"));
    show("trade-price-field",mode !== "buy");
    $("trade-price").required = mode !== "buy";
    put("trade-help",mode === "buy" ? (m.pages
      ? "One buy checks up to 1,024 asks, skips yours, and can fill up to 256 other orders. Review the full cost before signing."
      : "Buy the full quantity from funded asks. Review the maximum cost before signing.") :
        "Choose a price to leave an offer in the book. A better price arriving before inclusion can fill it immediately.");
    put("trade-review",mode === "buy" ? "Get buy quote" : "Review " + mode);
  }
  const orders = pageFor(m,"Own")?.rows || m.ownOrders || [];
  tradeFeePicker.update([s.genesis,p?.account,m.ticker].join("/"),m.ticker);
  show("trade-fee-picker",canPreview && !review && (!!mode || orders.length > 0));
  show("own-orders-section",!!p && orders.length > 0);
  show("cancel-by-id",!!m.pages && !!p?.vault && canPreview && !review && orders.length > 0);
  put("own-orders-count",m.pages && (orderNavigation.Own || m.pages.Own?.next) ? "" : String(orders.length));
  $("own-orders").replaceChildren(...orders.map(order => {
    const row = document.createElement("li");
    const side = order.side === "Buy" ? "Bid" : "Ask";
    row.append(textElement("span","#" + order.id + " · " + side + " " + units(order.quantity) + " " + m.ticker + " at " + units(order.price) + " SILT"));
    if (p?.vault) {
      const button = textElement("button","Cancel");
      button.type = "button"; button.className = "secondary small"; button.dataset.orderId = String(order.id);
      button.setAttribute("aria-label","Cancel " + side.toLowerCase() + " " + order.id);
      button.disabled = !canPreview || !!review;
      row.append(button);
    }
    return row;
  }));
  show("trade-pending",pending?.category === "trade");
  if (pending?.category === "trade") put("trade-pending-info",tradeNames[pending.operation] + " · " + pending.ticker +
    ". Waiting for finality. " + pending.extrinsic_hash + (state.trackingError ? ". " + state.trackingError : ""));
  const r = state.tradeReceipt;
  show("trade-receipt",!!r);
  if (r) {
    const label = r.operation === "buy" ? "Bought " + units(r.quantity) + " " + r.ticker
      : {bid:"Bid finalized",ask:"Ask finalized",cancelOrder:"Cancellation finalized"}[r.operation] + " · " + r.ticker;
    put("trade-receipt",(r.error ? "Order failed · " + r.error : label) + " · Block " + r.height +
      receiptFeeText(r));
  }
}

function reviewRows(id, rows) {
  $(id).replaceChildren(...rows.map(([label,value]) => {
    const el = document.createElement("div"); el.append(textElement("dt",label),textElement("dd",value)); return el;
  }));
}
async function prepareTrade(operation, orderId) {
  const {market:m,profile:p,snap:s} = state;
  if (!s || !m || !p || state.pending) throw new Error("Select a connected account with no pending transaction.");
  ++state.epoch;
  const feeRevision = tradeFeePicker.revision;
  const review = await reviewTrade(s.call,{genesis:s.genesis,account:p.account,ticker:m.ticker,operation,
    quantityInput:$("trade-quantity").value,priceInput:$("trade-price").value,orderId,feeChoice:tradeFeePicker.choice()});
  if (state.snap?.genesis !== s.genesis || state.profile?.account !== p.account || state.asset !== m.ticker ||
      state.view !== "markets" || tradeFeePicker.revision !== feeRevision) {
    throw new Error("The account, market or fee selection changed. Review the order again.");
  }
  state.tradeReview = review;
  const ticker = review.ticker, quote = value => units(value) + " SILT";
  const rows = [["Quantity",units(review.quantity) + " " + ticker]];
  if (operation === "cancelOrder") {
    rows.push(["Order", (review.side === "Buy" ? "Bid #" : "Ask #") + review.orderId],
      ["Currently reserved",review.side === "Buy" ? quote(review.total) : units(review.quantity) + " " + ticker]);
  } else {
    rows.push([operation === "buy" ? "Maximum price per " + ticker : "Limit price per " + ticker,quote(review.pricePerWhole)]);
    if (operation === "buy") rows.push(["Quoted cost",quote(review.total)]);
    else if (operation === "bid") rows.push(["SILT for the bid",quote(review.total)]);
    else rows.push(["Value at limit price",quote(review.total)]);
  }
  rows.push(...feeRows(review));
  if (operation === "buy" || operation === "bid") rows.push([review.feeQuote ? "Maximum spendable SILT" : "Maximum SILT incl. fee",
    quote(BigInt(review.maxTotal) + (review.feeQuote ? 0n : BigInt(review.fee)))]);
  rows.push(["Account",p.address],["Network",s.name],["Quoted at block",String(review.height)]);
  reviewRows("trade-terms",rows);
  const titles = {buy:"Review purchase",bid:"Review bid",ask:"Review ask",cancelOrder:"Review cancellation"};
  put("trade-review-title",titles[operation]);
  put("trade-settlement",operation === "buy" ? "If the full quantity is unavailable within your price limit, the purchase fails. An included transaction can still incur its fee."
    : operation === "cancelOrder" ? "Cancellation releases the quantity still open when the chain processes it."
    : "The unfilled quantity stays open until filled or canceled. A better price can execute immediately.");
  renderTrade(); (p.vault ? $("trade-password") : $("trade-back")).focus();
}
function renderPlan() {
  const s = state.snap, p = state.profile, plan = state.plan, pending = state.pending;
  const available = s && p && s.pos && supportsRuntime(s.version);
  const rows = [], say = content => rows.push(textElement("p",content));
  if (!p) say("Create or watch an account to see its purchase plan.");
  else if (!s) say("Connect a Silt node to read the account’s plan.");
  else if (!s.pos) say("Reward purchases open after the first finalized NPoS block.");
  else if (!supportsRuntime(s.version)) say("Reward purchases require Silt SDK v11 through v31.");
  else {
    rows.push(textElement("h2",plan ? plan.ticker + " purchase plan" : "No active purchase plan"));
    if (plan) {
      say((plan.bps/100) + "% of future staking rewards · " + units(plan.maxSpend) + " SILT cap per purchase.");
      say("Price ceiling " + plan.maxPrice + " SILT grains per lot. Reserved " + units(plan.pending) + " SILT.");
      if (plan.nextExecution != null) say("Eligible for execution from block " + plan.nextExecution + ".");
      if (plan.last) say("Last purchase at block " + plan.last.height + ": bought " + units(plan.last.bought) + " " + plan.ticker + " for " + units(plan.last.spent) + " SILT. Refunded " + units(plan.last.refunded) + " SILT.");
    }
    if (!p.vault) say("Watch only. You can preview a plan here. A signing account can turn it on.");
  }
  if (s && p && state.receipt) {
    const r = state.receipt;
    say((r.error ? "Transaction failed: " + r.error : "Plan transaction finalized") + " · Block " + r.height +
      receiptFeeText(r));
  }
  planFeePicker.update([s?.genesis,p?.account].join("/"),plan?.ticker || state.asset);
  show("plan-form",available && !pending && !state.review);
  show("plan-password-label",!!p?.vault); show("confirm-plan",!!p?.vault);
  show("cancel-plan",!!plan);
  put("review-plan",plan ? "Review replacement" : "Review plan");
  if (pending?.category === "stake") say("A staking transaction is pending. Open Staking to track it.");
  if (pending?.category === "trade") say("An order transaction is pending. Open Markets to track it.");
  if (pending?.category === "send") say("A transfer is pending. Open Wallet to track it.");
  $("plan-state").replaceChildren(...rows);
  show("pending-box",!!pending && !pending.category && !!s && !!p);
  if (pending) put("pending-info","Awaiting a verified finalized receipt for " + pending.extrinsic_hash + "." + (state.trackingError ? " " + state.trackingError : ""));
}
function download(data, filename, type) {
  const url = URL.createObjectURL(new Blob([data],{type}));
  const link = document.createElement("a"); link.href = url; link.download = filename;
  link.click(); setTimeout(() => URL.revokeObjectURL(url),30000);
}
async function connect() {
  const network = endpointConfig($("endpoint").value,$("genesis").value);
  if (!network.loopback || network.endpoint.startsWith("https:")) {
    const origin = new URL(network.endpoint);
    const granted = await chrome.permissions.request({origins:[origin.protocol + "//" + origin.hostname + "/*"]});
    if (!granted) throw new Error("Permission to connect to this node was declined.");
  }
  const info = await identify(network);
  state.network = {...network,genesis:info.genesis};
  await save("network",state.network);
  ++state.epoch; clearNetwork();
  state.page = [null]; state.asset = ""; state.pending = null; state.receipt = null; state.tradeReceipt = null; state.stakeReceipt = null; state.sendReceipt = null;
  $("genesis").value = info.genesis;
  await refresh();
  if (state.snap) message("notice","Connected to " + info.name + ".");
}
function resetPasswords() { document.querySelectorAll('input[type=password]').forEach(i => { i.value = ""; }); }
async function prepare(operation) {
  const s = state.snap, p = state.profile;
  if (!s || !p || state.pending) throw new Error("Choose a connected account with no pending transaction.");
  const ticker = operation === "configure" ? $("plan-ticker").value.trim().toUpperCase() : null;
  const feeRevision = planFeePicker.revision;
  const review = await reviewPlan(s.call,{genesis:s.genesis,account:p.account,operation,ticker,
    feeChoice:planFeePicker.choice(ticker || state.plan?.ticker || state.asset)});
  const terms = operation === "configure" ? buyTerms($("plan-percent").value,$("plan-price").value,$("plan-cap").value,review.lotSize) : null;
  const rows = [["Network",s.name],["Genesis",review.genesis],["From",p.address],["Account nonce",review.nonce],...feeRows(review)];
  if (terms) rows.push(["Alpha",ticker],["Staking rewards",(terms.bps / 100) + "%"],
    ["Price per whole alpha",units(terms.perWhole) + " SILT"],["Price per lot",terms.maxPrice + " SILT grains"],
    ["Market lot",units(review.lotSize) + " " + ticker],["Cap per purchase",units(terms.maxSpend) + " SILT"]);
  else rows.push(["Cancel purchases of",review.plan.ticker]);
  if (review.plan) rows.push(["Reserved SILT returned on change",units(review.plan.pending) + " SILT at review"]);
  if (state.snap?.genesis !== s.genesis || state.profile?.account !== p.account || planFeePicker.revision !== feeRevision)
    throw new Error("The selected network, account or fee source changed.");
  state.review = {review,terms};
  put("review-title", operation === "cancel" ? "Cancel purchase plan" : review.plan ? "Replace purchase plan" : "Review purchase plan");
  reviewRows("review-terms",rows);
  show("confirmation",true); renderPlan(); (p.vault ? $("sign-password") : $("back-plan")).focus();
}
async function signAndTrack(review, request, passwordField, sign, submit, details = {}) {
  const s = state.snap, p = state.profile, endpoint = state.network?.endpoint;
  const secret = $(passwordField).value; $(passwordField).value = "";
  if (!review || !p?.vault || review.genesis !== s?.genesis || review.account !== p.account) throw new Error("Choose a signing account and review again.");
  if (p.vault.scheme === "sr25519" && !supportsRuntime(s.version,16)) throw new Error("This account requires a Silt SDK v16 network for spending.");
  ++state.epoch;
  const pendingKey = recordKey("pending",s,p);
  await navigator.locks.request(pendingKey,{ifAvailable:true}, async lock => {
    if (!lock || await get(pendingKey)) throw new Error("An account transaction is already being tracked.");
    const signed = await sign(p.vault,secret,request);
    const profileKey = "account:" + p.account;
    const selection = await db.get(["activeAccount","network",profileKey]);
    const selectedNetwork = selection.network && endpointConfig(selection.network.endpoint,selection.network.genesis);
    if (selection.activeAccount !== p.account || selectedNetwork?.genesis !== s.genesis ||
        selectedNetwork?.endpoint !== endpoint || state.network?.endpoint !== endpoint ||
        selection[profileKey]?.vault?.cipher?.data !== p.vault.cipher.data ||
        state.profile?.account !== p.account || state.snap?.genesis !== s.genesis) {
      throw new Error("The selected account or network changed. Review again.");
    }
    const pending = {...details,genesis:review.genesis,nonce:review.nonce,fee:review.fee,...(review.feeQuote ? {feeQuote:review.feeQuote} : {}),height:review.height,block:review.block,
      account:p.account,extrinsic:signed.extrinsic,extrinsic_hash:signed.extrinsic_hash,tx_id:signed.tx_id};
    await save(pendingKey,pending); state.pending = pending;
    clearReview(); renderPlan(); renderTrade(); renderSections();
    try { await submit(s.call,review,signed); }
    catch (error) {
      if (error.mayHaveBeenSubmitted === false) { await db.remove(pendingKey); state.pending = null; renderPlan(); renderTrade(); renderSections(); }
      throw error;
    }
    if (details.category === "trade") resetTicket();
    message("notice","Submitted. Tracking the transaction until finality.");
  });
  await refresh();
}
async function confirmPlan() {
  if (!state.review) throw new Error("Review the plan again before signing.");
  const {review,terms} = state.review;
  const request = {operation:review.operation,genesis:review.genesis,nonce:review.nonce,...feeInstruction(review.feeQuote)};
  if (terms) Object.assign(request,{ticker:review.ticker,bps:terms.bps,maxPrice:terms.maxPrice,maxSpend:terms.maxSpend});
  return signAndTrack(review,request,"sign-password",signBuyPlan,submitPlan);
}
async function confirmTrade() {
  const r = state.tradeReview;
  if (!r || r.ticker !== state.asset) throw new Error("Review this order before signing.");
  return signAndTrack(r,r.request,"trade-password",signTrade,submitTrade,{category:"trade",operation:r.operation,ticker:r.ticker,quantity:r.quantity});
}
for (const b of document.querySelectorAll("[data-view]")) b.addEventListener("click",() => { if (!state.busy) view(b.dataset.view); });
for (const b of document.querySelectorAll("[data-account]")) b.addEventListener("click",() => { if (!state.busy) entry(b.dataset.account); });
on("simple-view","click",async()=>{setMode(false); await save("advancedView",false);});
on("advanced-view","click",async()=>{setMode(true); await save("advancedView",true);});
on("browse-pairs","click",()=>{marketPanel.toggleDirectory();renderSections();});
on("brand","click",() => view("wallet")); on("net-open","click",() => view("settings"));
on("account-open","click",() => view("accounts"));
on("wallet-stake","click",() => { view("staking"); staking.selectAsset("SILT"); });
for (const op of ["create","watch","import","bittensor"]) on(op+"-open","click",() => entry(op));
on("network-form","submit",connect);
on("watch-form","submit", async () => { const p = await parseAddress($("watch-address").value.trim()); await storeProfile(p,false); $("watch-form").reset(); });
on("create-form","submit",async () => {
  const pass = $("new-password").value;
  if (pass !== $("new-confirm").value) throw new Error("The passwords must match.");
  const p = await createWallet(pass); resetPasswords(); await storeProfile(p,true);
  message("notice","Account created. Save its encrypted backup in Manage accounts.");
});
on("bittensor-form","submit",async () => {
  const pass = $("sr-password").value;
  if (pass !== $("sr-confirm").value) throw new Error("The passwords must match.");
  const phrase = $("sr-phrase").value, path = $("sr-path").value, phrasePassword = $("sr-passphrase").value;
  $("bittensor-form").reset();
  await storeProfile(await importBittensorWallet(phrase,pass,path,phrasePassword),true);
  message("notice","Bittensor key linked. Share the Silt receiving address for deposits.");
});
on("import-form","submit",async () => {
  const file = $("wallet-file").files[0];
  if (!file || file.size > 64 * 1024) throw new Error("Choose a Silt backup or a siltcli wallet.key.");
  const pass = $("import-password").value;
  $("import-password").value = "";
  let item;
  if (file.size === 32 || file.size === 148) {
    const raw = new Uint8Array(await file.arrayBuffer());
    try { item = file.size === 32 ? await importWalletKey(raw,pass) : await importBittensorKeyFile(raw,pass); } finally { raw.fill(0); }
  } else {
    const raw = JSON.parse(await file.text());
    const identity = await unlockWallet(raw,pass);
    // Retain only the public identity and authenticated encryption parameters.
    const vault = {type:raw.type,version:raw.version,...identity,...(raw.version === 2 ? {scheme:raw.scheme} : {}),
      kdf:{name:raw.kdf.name,iterations:raw.kdf.iterations,salt:raw.kdf.salt},
      cipher:{name:raw.cipher.name,iv:raw.cipher.iv,data:raw.cipher.data}};
    item = {...identity,vault};
  }
  resetPasswords(); $("wallet-file").value = ""; await storeProfile(item,true); message("notice","Wallet imported.");
});
on("account-picker","change",async () => {
  const chosen = state.saved.find(a => a.account === $("account-picker").value);
  if (chosen) { resetPasswords(); await select(chosen); }
});
on("unlock-form","submit",async () => {
  const pass = $("unlock-password").value; $("unlock-password").value = "";
  await unlockWallet(state.profile.vault,pass); state.unlocked = true; renderProfile();
});
on("lock","click",() => { state.unlocked = false; resetPasswords(); renderProfile(); });
on("backup","click",() => { if (state.unlocked) download(JSON.stringify(state.profile.vault,null,2),"silt-wallet-" + state.profile.account.slice(0,8) + ".json","application/json"); });
on("raw-form","submit",async () => {
  const vault = state.profile?.vault;
  if (!state.unlocked || !vault) return;
  if (vault.scheme !== "sr25519" && !confirm("Export the unencrypted spending key to this device’s downloads?")) return;
  const pass = $("raw-password").value; $("raw-password").value = "";
  const raw = vault.scheme === "sr25519" ? await exportBittensorKeyFile(vault,pass) : await exportWalletKey(vault,pass);
  try { download(raw,"wallet.key","application/octet-stream"); } finally { raw.fill(0); }
});
on("copy-address","click",async () => { await navigator.clipboard.writeText(state.profile.address); message("notice","Public address copied."); });
on("refresh","click",async () => { clearReview(); await refresh(); });
on("asset","change",async () => { resetTicket(); state.asset = $("asset").value; await refresh(); });
for (const section of ["Buy","Sell","Own"]) {
  for (const [action,forward] of [["back",false],["more",true]]) on("order-"+action+"-"+section,"click",async () => {
    if (pendingPage.has(section)) return;
    const book=state.market;
    pendingPage.add(section);
    try {
      pageFor(book,section);
      const next=await turnOrderPage(book,section,orderNavigation[section],forward);
      if (book?.ticker === state.market?.ticker && book?.genesis === state.market?.genesis && book?.account === state.market?.account) {
        orderNavigation[section]=next;
      }
    } finally {
      pendingPage.delete(section);
      if (state.market) { showDepth(state.market); renderTrade(); }
    }
  });
}
on("next-page","click",async () => { if (state.next) { resetTicket(); state.page.push(state.next); await refresh(); } });
on("prev-page","click",async () => { if (state.page.length > 1) { resetTicket(); state.page.pop(); await refresh(); } });
for (const op of ["buy","bid","ask"]) on("trade-" + op,"click",() => {
  resetTicket(); state.tradeMode = op; renderTrade(); $("trade-quantity").focus();
});
on("trade-accounts","click",() => view("accounts"));
on("trade-form","submit",() => prepareTrade(state.tradeMode));
on("cancel-id-form","submit",() => prepareTrade("cancelOrder",$("cancel-id").value));
on("own-orders","click",e => {
  const button = e.target.closest("button[data-order-id]");
  if (button) return prepareTrade("cancelOrder",button.dataset.orderId);
});
on("trade-sign-form","submit",confirmTrade);
on("trade-back","click",() => { clearReview(); renderTrade(); });
on("plan-form","submit",() => prepare("configure")); on("cancel-plan","click",() => prepare("cancel"));
on("sign-form","submit",confirmPlan); on("back-plan","click",() => { clearReview(); renderPlan(); });
async function stopTracking() {
  if (!state.snap || !state.profile || !state.pending || !confirm("Stop checking this transaction? It may still finalize on chain.")) return;
  const slot = receiptSlot(state.pending.category);
  const current = await finishTracking(db,navigator.locks,recordKey("pending"),recordKey(slot),state.pending,null);
  state.pending = current.pending; state[slot] = current.receipt; renderPlan(); renderTrade(); renderSections();
  if (!current.matched) message("notice","The tracked transaction changed in another wallet window.");
}
on("forget-pending","click",stopTracking); on("trade-forget","click",stopTracking);
on("assets-prev","click",async () => { if (state.page.length > 1) { state.page.pop(); await refresh(); } });
on("assets-next","click",async () => { if (state.next) { state.page.push(state.next); await refresh(); } });
on("expand-wallet","click",async () => {
  const url = new URL(chrome.runtime.getURL("popup.html"));
  url.searchParams.set("display","full");
  if (state.asset) url.searchParams.set("ticker",state.asset);
  for (const cursor of state.page.slice(1).slice(-32)) url.searchParams.append("after",cursor);
  if (state.view === "staking" && staking.selectedAsset) {
    url.searchParams.set("stake",staking.selectedAsset);
    for (const cursor of staking.pageCursors) url.searchParams.append("stakeAfter",cursor);
  }
  if (state.view === "miners" && miners.selectedAsset) {
    url.searchParams.set("miner",miners.selectedAsset);
    for (const cursor of miners.pageCursors) url.searchParams.append("minerAfter",cursor);
  }
  url.hash = routes.has(state.view) ? state.view : "accounts";
  await chrome.tabs.create({url:url.href});
});
window.addEventListener("popstate",() => {
  if (expanded) view(routes.has(location.hash.slice(1)) ? location.hash.slice(1) : "wallet",true);
});
const manifest = chrome.runtime.getManifest();
put("extension-version","v" + manifest.version); show("manage-extension",!manifest.update_url);
on("manage-extension","click",() => chrome.tabs.create({url:"chrome://extensions/"}));
function syncWalletWindows() {
  let selectionChanged = false, trackingChanged = false, queued = false;
  let selectionRevision = 0;
  function schedule() {
    if (queued) return;
    queued = true;
    setTimeout(async () => {
      try {
        if (state.busy) return;
        const loadSelection = selectionChanged, loadTransaction = trackingChanged;
        selectionChanged = false; trackingChanged = false;
        if (loadSelection) {
          const revision = selectionRevision;
          const saved = await db.get(null);
          if (state.busy || revision !== selectionRevision) {
            selectionChanged = true; trackingChanged ||= loadTransaction; return;
          }
          const profiles = Object.entries(saved).filter(([key]) => key.startsWith("account:")).map(([,p]) => p);
          const p = profiles.find(item => item.account === saved.activeAccount) || profiles[0] || null;
          const n = saved.network ? endpointConfig(saved.network.endpoint,saved.network.genesis) : null;
          const changedNetwork = n?.endpoint !== state.network?.endpoint || n?.genesis !== state.network?.genesis;
          const changedAccount = p?.account !== state.profile?.account || p?.vault?.cipher.data !== state.profile?.vault?.cipher.data;
          state.saved = profiles;
          if (changedAccount || changedNetwork) {
            ++state.epoch; state.profile = p; state.network = n; state.unlocked = false;
            state.pending = null; state.receipt = null; state.tradeReceipt = null; state.stakeReceipt = null; state.sendReceipt = null;
            resetPasswords();
            if (changedNetwork) {
              state.asset = ""; state.page = [null];
              $("endpoint").value = n?.endpoint || LOCAL_ENDPOINT; $("genesis").value = n?.genesis || "";
            }
            clearNetwork(); renderProfile(); await refresh(); return;
          }
          renderProfile();
        }
        if (loadTransaction) {
          if (state.snap && state.profile && await get(recordKey("pending"))) clearReview();
          await refresh();
        }
      } catch (error) {
        message("error",error.message);
      } finally {
        queued = false;
        if (selectionChanged || trackingChanged) schedule();
      }
    }, 100);
  }
  chrome.storage.onChanged.addListener((changes,area) => {
    if (area !== "local") return;
    if (changes.advancedView) setMode(changes.advancedView.newValue === true);
    const keys = Object.keys(changes);
    if (keys.some(k => k === "network" || k === "activeAccount" || k.startsWith("account:"))) {
      selectionChanged = true; selectionRevision++;
    }
    if (state.snap && state.profile && ["pending","receipt","tradeReceipt","stakeReceipt","sendReceipt"].some(k => recordKey(k) in changes)) trackingChanged = true;
    if (selectionChanged || trackingChanged) schedule();
  });
}
async function init() {
  await db.setAccessLevel({accessLevel:"TRUSTED_CONTEXTS"});
  syncWalletWindows();
  const saved = await db.get(null);
  state.saved = Object.entries(saved).filter(([k]) => k.startsWith("account:")).map(([,p]) => p);
  state.profile = state.saved.find(p => p.account === saved.activeAccount) || state.saved[0] || null;
  state.network = saved.network ? endpointConfig(saved.network.endpoint,saved.network.genesis) : null;
  $("endpoint").value = state.network?.endpoint || LOCAL_ENDPOINT; $("genesis").value = state.network?.genesis || "";
  setMode(saved.advancedView===true);
  const initial = location.hash.slice(1);
  if (expanded && validTicker(params.get("ticker"))) state.asset = params.get("ticker");
  if (expanded) state.page.push(...params.getAll("after").filter(validTicker).slice(-32));
  if (expanded && initial === "miners" && validTicker(params.get("miner"))) miners.restoreSelection(params.get("miner"),params.getAll("minerAfter"));
  renderProfile(); view(expanded && routes.has(initial) ? initial : "wallet",true); await refresh();
  if (expanded && initial === "staking" && validTicker(params.get("stake"))) staking.selectAsset(params.get("stake"),params.getAll("stakeAfter"));
  let running = false;
  setInterval(async () => {
    if (!state.busy && !running && !document.hidden && !state.review && !state.tradeReview && !staking.reviewing && !send?.reviewing && state.network) {
      running = true;
      try { await refresh(); } finally { running = false; }
    }
  }, 6000);
}
init().catch(error => message("error",error.message));
