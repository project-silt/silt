import {canSign, rejectHistoricalTarget} from "./wallet.js";
import {supportsRuntime, formatUnits, subnetPage} from "./network.js";
import {readStake, reviewStake, submitStake} from "./staking-rpc.js";
import {parseAddress, signStake} from "./wallet.js";
import {mountFeePicker} from "./fee-picker.js";
import {feeRows, receiptFeeText} from "./fee-payment.js";

const operations = {
  nominate: "Stake SILT", unbond: "Nomination unstake request", unbondSelf:"Validator unstake request", withdraw: "SILT collection",
  delegate: "Stake alpha", undelegate: "Alpha unstake",
};

function el(tag, value, className) {
  const node = document.createElement(tag);
  if (value !== undefined) node.textContent = value;
  if (className) node.className = className;
  return node;
}

function tokenAmount(amount, ticker) { return formatUnits(amount) + " " + ticker; }
function hasAmount(value) { return value != null && BigInt(value) > 0n; }
export function nativeExit(position, requestMore = false) {
  const ready = BigInt(position.withdrawable);
  let mature = 0n, nextHeight = null;
  for (const {height, amount} of position.unlocking) {
    if (position.instantExit || height <= position.height) mature += BigInt(amount);
    else if (nextHeight === null || height < nextHeight) nextHeight = height;
  }
  const canRequest = (hasAmount(position.nominated) || hasAmount(position.bonded)) && (position.instantExit || position.unlocking.length < 64);
  const hasQueue = position.unlocking.length > 0;
  const requesting = canRequest && (requestMore || !hasQueue);
  const step = requesting ? "request" : ready > 0n ? "collect" : hasQueue ? "wait" : "empty";
  return {step, canRequest, hasQueue, ready, held:mature - ready, nextHeight};
}
function compact(address) { return address.slice(0, 8) + "…" + address.slice(-7); }
function commission(value) {
  return (Number(value) * 100 / 65535).toLocaleString("en-US", {maximumFractionDigits: 3}) + "%";
}
function ledger(parent, entries) {
  parent.replaceChildren(...entries.map(([label, value]) => {
    const row = el("div");
    row.append(el("dt", label), el("dd", value));
    return row;
  }));
}

export function mountStaking(root, {getContext, onSign, openAccounts, openSettings, stopTracking}) {
  root.innerHTML = `
    <div class="title-row"><h1>Staking</h1></div>
    <div class="stake-switch" role="group" aria-label="Staking asset">
      <button id="stake-chain" type="button" aria-pressed="true"><strong>SILT</strong><small>Chain validators</small></button>
      <button id="stake-alpha" type="button" aria-pressed="false"><strong>Subnet alpha</strong><small>Subnet validators</small></button>
    </div>
    <div id="stake-account-note" hidden><p id="stake-notice" class="stake-notice" role="status" hidden></p>
    <button id="stake-route" class="text-link" hidden></button></div>
    <section id="stake-assets" hidden><div class="stake-asset-select">
      <label>Subnet token<select id="stake-asset"></select></label>
      <div id="stake-asset-pager" class="pager" hidden><button class="secondary small" id="stake-assets-prev" aria-label="Previous subnet tokens">‹</button>
      <button class="secondary small" id="stake-assets-next" aria-label="Next subnet tokens">›</button></div>
    </div></section>
    <p id="stake-loading" class="hint" role="status" hidden>Reading finalized stake…</p>
    <p id="stake-error" class="stake-error" role="alert" hidden></p>
    <button id="stake-retry" class="secondary small" hidden>Retry</button>
    <div id="stake-content" class="stake-layout" hidden>
      <div class="stake-position-column">
        <section class="stake-overview">
          <h2 id="stake-position-label">Active backing</h2>
          <p class="stake-headline"><strong id="stake-headline">—</strong> <span id="stake-unit"></span></p>
          <p id="stake-position-comment" class="stake-explainer"></p>
          <dl class="stake-amounts" id="stake-balances"></dl>
        </section>
        <section id="stake-queue" class="stake-list-section" hidden><h2>Unstake requests</h2><dl id="stake-queue-list" class="ledger"></dl></section>
        <section class="stake-list-section"><div class="stake-section-head"><h2 id="stake-validators-title">Validators</h2>
          <div id="stake-validator-pager" class="pager" hidden>
          <button class="secondary small" id="stake-vals-prev" aria-label="Previous validators">‹</button>
          <button class="secondary small" id="stake-vals-next" aria-label="Next validators">›</button></div></div>
          <p id="stake-no-validators" class="hint" hidden></p>
          <ul id="stake-validators" class="stake-validators" aria-label="Select a validator"></ul>
        </section>
      </div>
      <div class="stake-action-column">
        <section class="stake-manage">
          <h2 id="stake-manage-title">Manage stake</h2>
          <p id="stake-kind-description" class="stake-explainer"></p>
          <div id="stake-operations" role="group" aria-label="Staking action"></div>
          <div id="stake-exit" hidden>
            <h3 id="stake-exit-title"></h3>
            <p id="stake-exit-status" class="hint" role="status"></p>
            <button id="stake-exit-other" class="text-link" type="button" hidden></button>
          </div>
          <form id="stake-form">
            <label id="stake-source-field" hidden>Unstake from<select id="stake-source"><option value="unbond">Nomination</option><option value="unbondSelf">Validator self-bond</option></select></label>
            <div id="stake-destination" class="stake-destination" hidden><span>Validator</span><code id="stake-destination-address"></code></div>
            <label id="stake-amount-field"><span id="stake-amount-label">Amount</span><input id="stake-amount" inputmode="decimal" autocomplete="off" placeholder="0.00"></label>
            <button id="stake-full-bond" class="text-link" type="button" hidden>Use full validator bond</button>
            <label id="stake-all-field" class="stake-check" hidden><input id="stake-all" type="checkbox">Unstake entire position</label>
            <div id="stake-fee-picker"></div>
            <p id="stake-action-help" class="hint"></p>
            <button id="stake-review" type="submit">Review stake</button>
          </form>
          <div id="stake-confirmation" hidden><h3 id="stake-review-title">Review stake</h3><dl class="ledger" id="stake-terms"></dl>
          <form id="stake-sign-form"><label>Wallet password<input id="stake-password" type="password" autocomplete="off" required></label>
          <button id="stake-sign" type="submit">Sign and submit</button></form>
          <button id="stake-back" class="secondary small" type="button">Back</button></div>
        </section>
        <section id="stake-pending" class="box" hidden><h2>Pending transaction</h2><p class="hint" id="stake-pending-text"></p>
          <button class="secondary small" id="stake-stop">Stop tracking</button></section>
        <p class="stake-receipt" role="status" id="stake-receipt" hidden></p>
      </div>
    </div>`;

  const $ = id => root.querySelector("#" + id);
  const show = (id, yes) => { $(id).hidden = !yes; };
  const write = (id, value) => { $(id).textContent = value; };
  const notice = (id, value = "") => { write(id, value); show(id, !!value); };
  let alpha = false, token = "", operation = "nominate", validator = "";
  let unstaking = false, requestMore = false, stakeSource = "unbond";
  let subnetCursors = [null], valiCursors = [null], assets = null;
  let request = 0, identity = "", networkGenesis = "", readKey = "", data = null, review = null, signing = false;
  const addresses = new Map();
  const ticker = () => alpha ? token : "SILT";
  const selected = () => data?.validators.find(row => row.account === validator);
  const address = account => addresses.get(account) || account;
  function clearReview() {
    review = null;
    $("stake-password").value = "";
    show("stake-confirmation", false);
  }
  let previewAttempt = 0;
  function invalidateReview() { previewAttempt++; clearReview(); }
  const feePicker = mountFeePicker($("stake-fee-picker"),"stake",invalidateReview);
  function resetForm() {
    invalidateReview();
    $("stake-amount").value = "";
    $("stake-all").checked = false;
    notice("stake-error");
    show("stake-retry", false);
  }
  function resetReads() {
    request++;
    data = null;
    readKey = "";
    show("stake-content", false);
  }
  function chooseKind(isAlpha, wanted = "", cursors = []) {
    alpha = isAlpha; token = wanted;
    subnetCursors = [null,...cursors]; valiCursors = [null]; assets = null;
    operation = isAlpha ? "delegate" : "nominate"; validator = ""; unstaking = false; requestMore = false; stakeSource = "unbond";
    resetForm(); resetReads(); render();
  }
  function selectAsset(asset, cursors = []) {
    const safe = Array.isArray(cursors) ? cursors.slice(-32).filter(
      cursor => typeof cursor === "string" && /^[A-Z][A-Z0-9]{1,11}$/.test(cursor) && cursor !== "SILT") : [];
    chooseKind(asset !== "SILT", asset !== "SILT" ? asset : "", asset === "SILT" ? [] : safe);
  }

  function showAccountNotice(s, profile) {
    let msg = "", route = "";
    if (!s) { msg = "Connect to your Silt node to see staking."; route = "Network settings"; }
    else if (!profile) { msg = "Choose a wallet account to see its stake."; route = "Manage accounts"; }
    else if (!s.pos || s.provisional) msg = "This wallet opens staking after the first finalized NPoS block. Use siltcli for staking operations during mining.";
    else if (!supportsRuntime(s.version)) msg = "The staking view supports Silt SDK versions 11 through 32.";
    else if (!canSign(profile)) { msg = "Watch only. You can view stake and preview transactions."; route = "Manage accounts"; }
    notice("stake-notice", msg); notice("stake-route", route); show("stake-account-note", !!msg);
    return !!s?.pos && !s.provisional && !!profile && supportsRuntime(s.version);
  }

  function showTracking() {
    const {pending, stakeReceipt, trackingError} = getContext();
    show("stake-pending", !!pending);
    if (pending) write("stake-pending-text", "Waiting for finality. " + pending.extrinsic_hash +
      (trackingError ? " " + trackingError : ""));
    show("stake-stop", pending?.category === "stake");
    notice("stake-receipt", stakeReceipt ? (stakeReceipt.error ? "Transaction failed · " + stakeReceipt.error :
      (operations[stakeReceipt.operation] || "Stake transaction") + " finalized") + " · Block " +
      stakeReceipt.height.toLocaleString("en-US") + receiptFeeText(stakeReceipt) : "");
  }

  function showValidators() {
    write("stake-validators-title", alpha ? "Subnet validators" : "Elected validators");
    notice("stake-no-validators", !data.validators.length ? (alpha ? "No registered validators on this page." : "No validators are currently elected.") : "");
    show("stake-validator-pager", !!data.next || valiCursors.length > 1);
    $("stake-vals-prev").disabled = valiCursors.length === 1;
    $("stake-vals-next").disabled = !data.next;
    $("stake-validators").replaceChildren(...data.validators.map(row => {
      const li = el("li"), button = el("button");
      const dest = address(row.account);
      button.type = "button"; button.className = "stake-validator";
      button.dataset.account = row.account; button.title = dest;
      button.setAttribute("aria-label", "Select validator " + dest);
      button.setAttribute("aria-pressed", String(row.account === validator));
      const ident = el("span", undefined, "stake-validator-id");
      ident.append(el("strong", compact(dest)), el("small", row.eligible ? tokenAmount(row.backing, ticker()) + " backing" : "Unavailable for new stake"));
      const info = el("span", undefined, "stake-validator-data");
      if (alpha && row.commission != null) info.append(el("span", commission(row.commission) + " commission"));
      if (hasAmount(row.allocation)) info.append(el("small", tokenAmount(row.allocation, ticker()) + " yours"));
      button.append(el("i", undefined, "stake-radio"), ident, info);
      button.disabled = !!review || signing;
      li.append(button); return li;
    }));
  }

  function showPosition() {
    const v = selected(), unit = ticker(), ctx = getContext();
    const focused = root.contains(document.activeElement) ? document.activeElement.dataset : {};
    write("stake-position-label", alpha ? "Your stake with this validator" : "Your active backing");
    write("stake-headline", alpha && !v ? "—" : formatUnits(alpha ? v.allocation : data.active));
    write("stake-unit", unit);
    write("stake-position-comment", alpha ? (v ? "Subnet validator " + compact(address(v.account)) : "Select a subnet validator to view your position.") :
      (hasAmount(data.nominated) && !hasAmount(data.active) ? "Your nomination is awaiting election allocation." : "Stake assigned to the current chain validator set."));
    const rows = [["Spendable", tokenAmount(data.free, unit)]];
    if (alpha) {
      rows.push(["Position earnings", v ? tokenAmount(v.earnings, unit) : "—"]);
      if (v?.commission != null) rows.push(["Published commission", commission(v.commission)]);
      if (v?.currentCommission != null && v.currentCommission !== v.commission) rows.push(["Current epoch commission", commission(v.currentCommission)]);
    } else {
      rows.push(["Nominated", tokenAmount(data.nominated, unit)], ["Self-bonded", tokenAmount(data.bonded, unit)],
        ["Ready to collect", tokenAmount(data.withdrawable, unit)]);
    }
    ledger($("stake-balances"), rows);
    const queue = alpha ? [] : data.unlocking;
    show("stake-queue", !!queue.length);
    ledger($("stake-queue-list"), queue.map(entry => ["Maturity at block " + entry.height.toLocaleString("en-US"), tokenAmount(entry.amount, unit)]));
    showValidators();
    showTracking();
    write("stake-kind-description", alpha ? "Back a subnet validator and earn its token when the subnet awards dividends." :
      "Nominate a chain validator to share its SILT staking rewards.");
    write("stake-manage-title", "Manage " + unit + " stake");
    const exit = !alpha && unstaking ? nativeExit(data,requestMore) : null;
    if (exit?.step === "request" && !review) {
      const available = hasAmount(data.nominated) && hasAmount(data.bonded) ? stakeSource :
        (hasAmount(data.bonded) ? "unbondSelf" : "unbond");
      if (available !== stakeSource) { stakeSource = available; resetForm(); }
    }
    if (!review) operation = alpha ? (unstaking ? "undelegate" : "delegate") :
      (unstaking ? (exit.step === "collect" ? "withdraw" : stakeSource) : "nominate");
    $("stake-operations").replaceChildren(...["stake","unstake"].map(op => {
      const b = el("button", op === "stake" ? "Stake" : "Unstake");
      b.type = "button"; b.dataset.op = op;
      b.setAttribute("aria-pressed", String((op === "unstake") === unstaking)); b.disabled = signing || !!review;
      return b;
    }));
    // Polling refreshes validator weights and action availability while keyboard users navigate.
    if (focused.account) $("stake-validators").querySelector(`[data-account="${focused.account}"]`)?.focus({preventScroll:true});
    if (focused.op) $("stake-operations").querySelector(`[data-op="${focused.op}"]`)?.focus({preventScroll:true});
    const isWithdrawal = operation === "withdraw", needValidator = alpha || operation === "nominate";
    show("stake-fee-picker",operation !== "nominate");
    feePicker.update(identity + "/" + unit,alpha ? unit : ctx.asset,operation === "undelegate");
    const canAct = !exit || exit.step === "request" || exit.step === "collect";
    const selfBond = operation === "unbondSelf";
    show("stake-source-field",exit?.step === "request" && hasAmount(data.nominated) && hasAmount(data.bonded));
    $("stake-source").value = stakeSource;
    show("stake-full-bond",selfBond && exit?.step === "request");
    show("stake-exit", !!exit && !review);
    if (exit) {
      const titles = {request:data.instantExit ? "Unstake SILT" : "Request unstake", collect:"Ready to collect", wait:"Unstaking in progress", empty:"No staked SILT"};
      write("stake-exit-title",titles[exit.step]);
      const details = [];
      if (exit.step === "request") {
        if (selfBond) details.push("Your validator has " + tokenAmount(data.bonded,unit) + " bonded. Keep at least " + tokenAmount(data.minimumBond,unit) + " to remain a candidate, or unstake the entire bond to leave.");
        else details.push("You can request up to " + tokenAmount(data.nominated,unit) + " from your nomination.");
      }
      if (exit.step === "empty") details.push("Your account has no nomination or validator self-bond.");
      if (exit.step === "collect") details.push(tokenAmount(exit.ready,unit) + " can move to your spendable balance now.");
      if (exit.held > 0n) details.push(tokenAmount(exit.held,unit) + " has matured and still backs the elected validators.");
      if (exit.nextHeight !== null) details.push("Next maturity at block " + exit.nextHeight.toLocaleString("en-US") + ".");
      write("stake-exit-status",details.join(" "));
      show("stake-exit-other",exit.canRequest && exit.hasQueue);
      write("stake-exit-other",exit.step === "request" ? "Back to pending requests" : "Request more SILT");
      $("stake-exit-other").disabled = signing || !!ctx.pending;
    }
    show("stake-form", !review && canAct);
    show("stake-destination", needValidator && !!v);
    if (v) write("stake-destination-address", address(v.account));
    show("stake-amount-field", !isWithdrawal);
    show("stake-all-field", operation === "undelegate" && hasAmount(v?.allocation));
    write("stake-amount-label", "Amount in " + unit);
    const fullExit = operation === "undelegate" && $("stake-all").checked;
    $("stake-amount").disabled = isWithdrawal || fullExit;
    $("stake-amount").required = !isWithdrawal && !fullExit;
    const helpText = {
      nominate: "The next funded election can assign your nomination to a chain validator.",
      unbond: data.instantExit ? "The amount returns to your spendable SILT balance in this transaction." : "Sign to start the " + data.unbondDelay + "-block wait. Once the election releases your SILT, return here to sign for collection. Each signature submits a transaction with its own fee.",
      unbondSelf: data.instantExit ? "SILT returns in this transaction if enough validator self-bonds remain. Keep signing while elected." : (data.elected ? "Your current election duties continue after this request. " : "") +
        "After " + data.unbondDelay + " blocks and election release, return here to sign for collection. Each transaction has its own fee.",
      withdraw: "Sign once to collect all eligible SILT. The collection has its own network fee.",
      delegate: "Stake with the selected validator. Dividends are credited in " + unit + ".",
      undelegate: "One signed transaction returns " + unit + " to your spendable balance.",
    };
    const wrongTarget = operation === "nominate" && data.targets.length > 0 &&
      (data.targets.length !== 1 || data.targets[0] !== v?.account);
    let blocked = "";
    if (ctx.pending) blocked = "Wait for the pending account transaction to finalize.";
    else if (needValidator && !v) blocked = "Choose a validator to continue.";
    else if ((operation === "nominate" || operation === "delegate") && !v?.eligible) blocked = "This validator is unavailable for new stake.";
    else if (wrongTarget) blocked = data.targets.length > 1 ? "This account nominates multiple validators. Use siltcli to keep or change those targets." :
      "Select the validator you already nominate to add SILT. Use siltcli to replace your targets.";
    else if (operation === "unbond" && !hasAmount(data.nominated)) blocked = "You have no nomination to unbond.";
    else if (isWithdrawal && !hasAmount(data.withdrawable)) blocked = "No SILT is currently ready to withdraw.";
    else if (operation === "undelegate" && !hasAmount(v?.allocation)) blocked = "You have no redeemable stake with this validator.";
    else if ((operation === "delegate" || operation === "nominate") && !hasAmount(data.free)) blocked = "There is no spendable " + unit + " available to stake.";
    write("stake-action-help", blocked || helpText[operation]);
    $("stake-review").disabled = !canAct || !!blocked || signing;
    write("stake-review", {nominate:"Review stake",unbond:"Review unstake request",unbondSelf:"Review validator unstake",withdraw:"Review collection",delegate:"Review stake",undelegate:"Review unstake"}[operation]);
  }

  async function load(s, p, run) {
    if (alpha) {
      const page = await subnetPage(s, subnetCursors.at(-1));
      if (run !== request) return;
      assets = page;
      const suggested = getContext().asset;
      // An expanded tab can open a selected asset from a later subnet page.
      // The finalized position query below also verifies that the asset exists.
      const nextToken = token || (page.tickers.includes(suggested) ? suggested : page.tickers[0]) || "";
      if (nextToken !== token) {
        validator = ""; valiCursors = [null]; data = null; resetForm(); show("stake-content", false);
      }
      token = nextToken;
      const options = token && !page.tickers.includes(token) ? [token,...page.tickers] : page.tickers;
      $("stake-asset").replaceChildren(...options.map(t => new Option(t,t)));
      $("stake-asset").value = token; $("stake-asset").disabled = !token;
      show("stake-asset-pager", !!page.next || subnetCursors.length > 1);
      $("stake-assets-prev").disabled = subnetCursors.length === 1; $("stake-assets-next").disabled = !page.next;
      if (!token) {
        resetReads(); show("stake-loading", false); notice("stake-loading", "No subnet tokens are registered on this page.");
        return;
      }
    }
    const result = await readStake(s, p.account, ticker(), valiCursors.at(-1));
    if (run !== request) return;
    for (const item of result.validators) {
      if (!addresses.has(item.account)) {
        const parsed = await parseAddress(item.account);
        if (run !== request) return;
        if (addresses.size >= 256) addresses.delete(addresses.keys().next().value);
        addresses.set(item.account, parsed.address);
      }
    }
    if (run !== request || root.hidden) return;
    data = result;
    if (!selected()) {
      validator = (data.validators.find(v => hasAmount(v.allocation)) || data.validators.find(v =>
        !alpha && data.targets.includes(v.account)) || data.validators.find(v => v.eligible) || data.validators[0])?.account || "";
    }
    show("stake-content", true); show("stake-loading", false);
    showPosition();
  }

  function render() {
    const ctx = getContext(), s = ctx.snap, p = ctx.profile;
    if (ctx.view !== "staking" || root.hidden) { request++; readKey = ""; return; }
    const newIdentity = [s?.genesis || "", p?.account || "", canSign(p), ctx.network?.endpoint || ""].join("/");
    if (identity !== newIdentity) {
      if (s?.genesis && networkGenesis && s.genesis !== networkGenesis) { token = ""; subnetCursors = [null]; }
      if (s?.genesis) networkGenesis = s.genesis;
      identity = newIdentity; validator = ""; valiCursors = [null]; requestMore = false; stakeSource = "unbond";
      assets = null; resetForm(); resetReads();
    }
    $("stake-chain").setAttribute("aria-pressed", String(!alpha));
    $("stake-alpha").setAttribute("aria-pressed", String(alpha));
    const valid = showAccountNotice(s,p);
    show("stake-assets", alpha && valid);
    if (!valid) { resetReads(); show("stake-loading", false); return; }
    showTracking();
    if (review) return;
    const key = [s.at, alpha, subnetCursors.at(-1), valiCursors.at(-1)].join("|");
    if (readKey === key) { if (data) showPosition(); return; }
    readKey = key;
    if (!data) notice("stake-loading", "Reading finalized stake…");
    const run = ++request;
    load(s,p,run).catch(err => {
      if (run !== request) return;
      data = null; show("stake-content",false); show("stake-loading",false);
      notice("stake-error","Could not read staking data. " + err.message); show("stake-retry",true);
    });
  }

  function bind(id, event, handler) {
    $(id).addEventListener(event, async e => {
      e.preventDefault();
      if (signing || getContext().busy) return;
      const submitter = e.submitter; if (submitter) submitter.disabled = true;
      try { notice("stake-error"); await handler(e); }
      catch (err) { notice("stake-error",err.message || String(err)); }
      finally { if (submitter) submitter.disabled = false; }
    });
  }
  bind("stake-chain","click",() => chooseKind(false));
  bind("stake-alpha","click",() => chooseKind(true));
  bind("stake-route","click",() => getContext().snap ? openAccounts() : openSettings());
  bind("stake-retry","click",() => { subnetCursors = [null]; valiCursors = [null]; resetReads(); show("stake-retry", false); render(); });
  bind("stake-asset","change",() => { token = $("stake-asset").value; validator = ""; valiCursors = [null]; resetForm();resetReads();render(); });
  for (const [prefix, cursors, next, pageAssets] of [
    ["assets", () => subnetCursors, () => assets?.next, true],
    ["vals", () => valiCursors, () => data?.next, false],
  ]) {
    for (const direction of ["prev","next"]) bind("stake-" + prefix + "-" + direction,"click",() => {
      if (direction === "next" && next()) cursors().push(next());
      else if (direction === "prev" && cursors().length > 1) cursors().pop();
      else return;
      if (pageAssets) { token = ""; valiCursors = [null]; }
      validator = ""; resetForm(); resetReads(); render();
    });
  }
  bind("stake-validators","click",e => {
    const button = e.target.closest("button[data-account]");
    if (button && !review) { validator = button.dataset.account; resetForm(); showPosition(); $("stake-validators").querySelector('[aria-pressed="true"]')?.focus(); }
  });
  bind("stake-operations","click",e => {
    const button = e.target.closest("button[data-op]");
    if (button && !review) {
      unstaking = button.dataset.op === "unstake"; requestMore = false;
      resetForm(); showPosition(); $("stake-operations").querySelector('[aria-pressed="true"]').focus();
    }
  });
  bind("stake-exit-other","click",() => {
    if (review || !unstaking || alpha || !data || getContext().pending) return;
    requestMore = !requestMore; resetForm(); showPosition();
    if (requestMore) $("stake-amount").focus();
  });
  bind("stake-source","change",() => {
    if (!review && !alpha) { stakeSource = $("stake-source").value; resetForm(); showPosition(); }
  });
  bind("stake-full-bond","click",() => {
    if (!review && operation === "unbondSelf") {
      invalidateReview(); $("stake-amount").value = formatUnits(data.bonded).replaceAll(",",""); $("stake-amount").focus();
    }
  });
  bind("stake-all","change",() => { invalidateReview(); if (data) showPosition(); });
  $("stake-amount").addEventListener("input", invalidateReview);
  bind("stake-form","submit",async () => {
    const ctx = getContext(), s = ctx.snap, p = ctx.profile, run = ++previewAttempt;
    if (review || $("stake-form").hidden) return;
    if (!s || !p || !data || ctx.pending) throw new Error("Refresh the staking position before reviewing.");
    const needsTarget = operation === "nominate" || alpha;
    if (["nominate","delegate"].includes(operation) && validator) await rejectHistoricalTarget(validator, ctx.saved);
    const input = {genesis:s.genesis, account:p.account, operation,ticker:ticker(),validator:needsTarget ? validator : null,
      feeChoice:operation === "nominate" ? null : feePicker.choice(),
      after:valiCursors.at(-1), amountInput:operation === "undelegate" && $("stake-all").checked ? "all" : $("stake-amount").value};
    const confirmed = await reviewStake(s.call,input), live = getContext();
    if (run !== previewAttempt || live.view !== "staking" || live.profile?.account !== p.account || live.snap?.genesis !== s.genesis ||
        input.ticker !== ticker() || input.operation !== operation || (needsTarget && validator !== input.validator) || live.pending) return;
    review = confirmed;
    request++; readKey = "";
    write("stake-review-title", {nominate:"Review nomination",unbond:"Review unstake request",unbondSelf:"Review validator unstake",withdraw:"Review collection",delegate:"Review subnet stake",undelegate:"Review subnet unstake"}[operation]);
    const terms = [["Amount", tokenAmount(review.amount, ticker())]];
    if (["nominate","delegate","undelegate"].includes(operation)) terms.push(["Validator",address(validator)]);
    if (review.commission != null) terms.push(["Published commission",commission(review.commission)]);
    if (review.currentCommission != null && review.currentCommission !== review.commission) terms.push(["Current epoch commission",commission(review.currentCommission)]);
    if (operation === "delegate") terms.push(["Validator admission","The subnet checks eligibility at inclusion. A rejected stake can still incur the network fee."]);
    if (review.all && operation === "undelegate") terms.push(["Position","Withdraw all shares at execution"]);
    if (operation === "withdraw") terms.push(["Withdrawal","All eligible funds at execution"]);
    if (operation === "unbond" || operation === "unbondSelf") {
      terms.push(["Source",operation === "unbondSelf" ? "Validator self-bond" : "Nomination"]);
      if (review.selfExit) {
        const {remaining,minimum,elected,sole} = review.selfExit;
        terms.push(["Remaining validator bond",tokenAmount(remaining,"SILT")],["Minimum validator bond",tokenAmount(minimum,"SILT")]);
        if (!hasAmount(remaining)) terms.push(["Validator candidacy","A full exit ends your candidacy for future elections."]);
        if (elected) terms.push(["Current duties",sole && !data.instantExit ? "You are the only elected validator. Keep signing until a replacement is elected. Stopping now can halt finality and keep your bond locked." : "Keep signing while you are elected."]);
      }
      if (data.instantExit) {
        terms.push(["Spendable","When this unstake is included."]);
        if (review.selfExit) terms.push(["Network requirement","Enough validator self-bonds must remain for the next committee. A rejected request can incur the network fee."]);
      } else terms.push(["Maturity",data.unbondDelay + " blocks after inclusion"],["Collection","Return to Unstake after election release and sign a second transaction with its own fee."]);
    }
    terms.push(...feeRows(review));
    if (review.feeQuote?.source === "withdrawal") {
      const sale = BigInt(review.feeQuote.tokensSold), value = BigInt(review.amount);
      terms.push(["Redeem from stake",tokenAmount(review.all ? value : value + sale,ticker())],
        ["Receive after fee",tokenAmount(review.all ? value - sale : value,ticker())]);
    }
    terms.push(["Account",p.address],["Network",s.name],["Finalized block",String(review.height)]);
    ledger($("stake-terms"),terms); showPosition(); show("stake-confirmation",true);
    show("stake-sign-form",canSign(p)); (canSign(p) ? $("stake-password") : $("stake-back")).focus();
  });
  bind("stake-back","click",() => { invalidateReview(); if (data) showPosition(); render(); });
  bind("stake-sign-form","submit",async () => {
    const r = review, ctx = getContext();
    if (!r || !canSign(ctx.profile) || ctx.view !== "staking" || r.account !== ctx.profile.account || r.genesis !== ctx.snap?.genesis)
      throw new Error("Choose your signing account and review again.");
    signing = true;
    try {
      await onSign(r,r.request,"stake-password",signStake,submitStake,{category:"stake",operation:r.operation,ticker:r.ticker,quantity:r.amount});
      requestMore = false;
      resetForm(); resetReads();
    } finally { signing = false; render(); }
  });
  bind("stake-stop","click",stopTracking);
  return {
    render, clearReview: invalidateReview, selectAsset,
    get selectedAsset() { return ticker(); },
    get pageCursors() { return subnetCursors.slice(1).slice(-32); },
    get reviewing() { return !!review || signing; },
  };
}
