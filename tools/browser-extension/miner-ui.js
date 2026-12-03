import {supportsRuntime, formatUnits, subnetPage} from "./network.js";
import {minerRewards} from "./miner-rewards.js";

const block = n => n.toLocaleString("en-US");
const validTicker = value => typeof value === "string" && /^[A-Z][A-Z0-9]{1,11}$/.test(value) && value !== "SILT";
const savedCursorLimit = 32;
function element(tag, text, cls) {
  const node = document.createElement(tag);
  if (text != null) node.textContent = text;
  if (cls) node.className = cls;
  return node;
}
export function mountMinerRewards(host) {
  host.innerHTML = `
    <div class="title-row"><h1>Miner rewards</h1><button type="button" class="secondary small" data-miner="refresh">Refresh</button></div>
    <div class="miner-picker" data-miner="picker" hidden>
      <label>Subnet alpha<select data-miner="asset"></select></label>
      <div class="actions" data-miner="pages" hidden>
        <button type="button" class="secondary small" data-miner="previous" aria-label="Previous page of subnets">‹</button>
        <button type="button" class="secondary small" data-miner="next" aria-label="Next page of subnets">›</button>
      </div>
    </div>
    <p class="hint" data-miner="message" role="status"></p>
    <div class="miner-report" data-miner="report" hidden>
      <div class="miner-summary">
        <div class="miner-total">
          <span class="miner-caption" data-miner="label">Miner rewards earned</span>
          <strong data-miner="total"></strong><span class="miner-period" data-miner="period"></span>
          <span class="miner-period" data-miner="bounties" hidden></span>
        </div>
        <p class="hint" data-miner="role"></p>
        <p class="hint" data-miner="coverage" hidden></p>
      </div>
      <div class="miner-history">
        <div class="section-row"><h2>Reward history</h2><span class="subtle" data-miner="count"></span></div>
        <ol class="miner-list" data-miner="history"></ol>
        <p class="hint" data-miner="empty"></p>
        <button type="button" class="secondary small" data-miner="earlier">Load earlier blocks</button>
      </div>
    </div>`;
  const find = id => host.querySelector('[data-miner="'+id+'"]');
  let context = {}, anchor, identity = null, generation = 0, busy = false;
  let pages = [null], nextPage = null, selected = "", report = null;
  let initialSelection = null;

  function paint() {
    const r = report; find("report").hidden = !r;
    if (!r) return;
    find("total").replaceChildren(formatUnits(r.amount) + " ", element("span", r.ticker, "miner-unit"));
    find("label").textContent = r.complete ? "Miner rewards earned" : "Verified miner rewards";
    find("period").textContent = "Finalized blocks " + block(r.start) + "–" + block(r.end);
    find("bounties").hidden = !r.bounties;
    find("bounties").textContent = "Additional task bounties: " + formatUnits(r.bounties) + " " + r.ticker;
    find("role").textContent = r.isOwner ? "You own this subnet. This view counts your miner income. Owner payouts go to your wallet separately." : "Includes miner rewards credited directly to subnet stake.";
    find("coverage").hidden = r.complete;
    find("coverage").textContent = r.unattributed
      ? "Some older payouts have no recorded owner in this block’s participant list. The amount shown is the verified minimum."
      : "Some issuance has no surviving per-miner receipt in these blocks. The verified amount is a lower bound.";
    const list = find("history");
    list.replaceChildren(...r.rows.map(row => {
      const li = element("li"), info = element("div"), amount = element("div",null,"miner-amount");
      const title = row.kind === "Epoch" ? "Scoring period" : row.kind + " #" + row.id;
      info.append(element("strong",title), element("span","Paid at block " + block(row.height),"subtle"));
      if (row.kind === "Epoch" && row.id !== row.height) info.append(element("span","Scored through block " + block(row.id),"subtle"));
      amount.append(element("strong","+" + formatUnits(row.amount) + " " + r.ticker));
      if (row.bounty) amount.append(element("span","Bounty +" + formatUnits(row.bounty),"subtle"));
      li.append(info,amount); return li;
    }));
    find("count").textContent = r.rows.length ? r.rows.length + (r.rows.length===1 ? " payout" : " payouts") : "";
    find("empty").hidden = r.rows.length > 0;
    find("empty").textContent = r.complete ? "This account received no miner rewards in these blocks." : "No miner credit for this account appears in the available receipts.";
    find("earlier").hidden = r.start <= r.born;
    find("earlier").textContent = "Load earlier blocks";
  }
  function lock(value) {
    busy = value;
    for (const id of ["asset","earlier","refresh"]) find(id).disabled = value;
    find("previous").disabled = value || pages.length < 2; find("next").disabled = value || !nextPage;
  }
  async function load({earlier=false,refreshPage=false}={}) {
    const ticket = ++generation, s = anchor, p = context.profile;
    const prior = earlier ? report : null;
    if (!prior) { report=null; paint(); }
    lock(true); find("message").textContent = "Reading finalized rewards…";
    try {
      if (refreshPage) {
        const page = await subnetPage(s,pages.at(-1));
        if (ticket !== generation) return;
        nextPage = page.next;
        const choices = page.tickers;
        if (!choices.includes(selected)) selected = choices[0] || "";
        find("asset").replaceChildren(...choices.map(t => new Option(t,t)));
        find("asset").value = selected;
        find("picker").hidden = !selected && pages.length === 1;
        find("pages").hidden = !nextPage && pages.length === 1;
      }
      if (!selected) { find("message").textContent = pages.length === 1 ? "No registered subnets at this block." : "No subnets on this page."; return; }
      const page = await minerRewards(s,selected,p.account,prior ? prior.start-1 : s.height);
      if (ticket !== generation) return;
      report = prior ? {...page,end:prior.end,amount:prior.amount+page.amount,bounties:prior.bounties+page.bounties,
        unattributed:(prior.unattributed ?? 0n) + (page.unattributed ?? 0n), complete:prior.complete && page.complete,rows:[...prior.rows,...page.rows]} : page;
      find("message").textContent = ""; paint();
    } catch (err) {
      if (ticket === generation) find("message").textContent = (prior ? "Earlier history unavailable. " : "Reward history unavailable. ") +
        "Use an archive RPC for historical blocks. " + (err.message || "The request failed.");
    } finally { if (ticket === generation) lock(false); }
  }
  function latest() { anchor=context.snap; return load({refreshPage:true}); }
  find("refresh").addEventListener("click",()=>{ if (!busy && anchor) latest(); });
  find("earlier").addEventListener("click",()=>{ if (!busy && report && report.start>report.born) load({earlier:true}); });
  find("asset").addEventListener("change",()=>{ selected=find("asset").value; load(); });
  find("next").addEventListener("click",()=>{ if (!busy && nextPage) { pages.push(nextPage); load({refreshPage:true}); } });
  find("previous").addEventListener("click",()=>{ if (!busy && pages.length>1) { pages.pop(); load({refreshPage:true}); } });

  function update(next) {
    context = next;
    if (!next.visible) {
      if (identity !== null) { ++generation; identity=null; anchor=null; }
      return;
    }
    const s=next.snap, p=next.profile, ok=s?.pos && !s.provisional && supportsRuntime(s.version) && p;
    const key=ok ? [s.genesis,p.account].join("/") : "";
    if (identity===key && ok) return; // Keep the displayed range fixed until Refresh or navigation.
    if (identity!==key) {
      ++generation;
      const restored = ok && initialSelection;
      pages = restored ? [null,...restored.cursors] : [null];
      selected = restored ? restored.ticker : next.ticker || "";
      if (ok) initialSelection = null;
      nextPage=null; report=null; paint();
      find("picker").hidden=true; find("pages").hidden=true;
      identity=key;
    }
    if (!ok) {
      anchor=null; lock(false); find("refresh").disabled=true;
      find("message").textContent = !p ? "Choose an account to see its miner rewards." : !s ? "Connect your node to read miner rewards."
        : !s.pos || s.provisional ? "Subnet miner rewards open after the first finalized NPoS block." : "This view supports Silt SDK v11–v27.";
      return;
    }
    latest();
  }
  return {
    update,
    get selectedAsset() { return selected; },
    get pageCursors() { return pages.slice(1).slice(-savedCursorLimit); },
    restoreSelection(ticker, cursors = []) {
      if (!validTicker(ticker) || !Array.isArray(cursors)) return;
      const last = cursors.slice(-savedCursorLimit);
      if (last.every(validTicker) && new Set(last).size === last.length) initialSelection = {ticker, cursors:last};
    }
  };
}
