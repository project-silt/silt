const recorded = new URLSearchParams(location.search).get("rehearsal") === "1";
const $ = (id) => document.getElementById(id);
const scale = 1_000_000_000n;
const numberFormat = new Intl.NumberFormat("en", { notation: "compact", maximumSignificantDigits: 3 });
let state, symbol, side = "buy", activity = "orders", busy = false, polling = false;
let accessSequence = 0;
let plottedLevels = [];

function grains(value) {
  const match = /^(\d+)(?:\.(\d{0,9}))?$/.exec(String(value).trim());
  if (!match) return null;
  return BigInt(match[1]) * scale + BigInt((match[2] || "").padEnd(9, "0"));
}
function decimal(n, places = 9) {
  const negative = n < 0n;
  const text = (negative ? -n : n).toString().padStart(places + 1, "0");
  const fraction = text.slice(-places).replace(/0+$/, "");
  return (negative ? "−" : "") + text.slice(0, -places) + (fraction ? "." + fraction : "");
}
function grouped(value) {
  const [whole, fraction] = String(value).split(".");
  return whole.replace(/\B(?=(\d{3})+(?!\d))/g, ",") + (fraction ? "." + fraction : "");
}
function element(tag, value, className) {
  const node = document.createElement(tag);
  if (value != null) node.textContent = value;
  if (className) node.className = className;
  return node;
}
function market() { return state?.markets.find((item) => item.symbol === symbol); }
function status(text, failed = false) {
  $("ticket-status").textContent = text;
  $("ticket-status").classList.toggle("error", failed);
}
function connected(online) {
  $("network-dot").classList.toggle("online", online);
}
function drawTabs() {
  const nav = $("markets");
  const oldButtons = new Map(Array.from(nav.children, (button) => [button.dataset.symbol, button]));
  for (const item of state.markets) {
    let button = oldButtons.get(item.symbol);
    if (!button) {
      button = element("button");
      button.type = "button";
      button.dataset.symbol = item.symbol;
      button.onclick = () => selectMarket(item.symbol);
      nav.append(button);
    }
    const parts = [element("b", item.symbol)];
    if (item.name && item.name !== item.symbol) parts.push(element("span", item.name));
    button.replaceChildren(...parts);
    button.setAttribute("aria-pressed", String(item.symbol === symbol));
    oldButtons.delete(item.symbol);
  }
  oldButtons.forEach((button) => button.remove());
}
function selectMarket(next) {
  if (busy || next === symbol) return;
  symbol = next;
  const url = new URL(location.href);
  url.searchParams.set("market", symbol);
  history.replaceState(null, "", url);
  $("quantity").value = "";
  status("");
  drawMarket(true);
}
function defaultPrice() {
  const book = market();
  const top = (side === "buy" ? book.bids : book.asks)[0];
  $("limit-price").value = top?.price ?? "";
}
function updateTicket() {
  const price = grains($("limit-price").value), quantity = grains($("quantity").value);
  $("order-value").textContent = price !== null && quantity !== null
    ? grouped(decimal(price * quantity, 18)) + " SILT" : "—";
  $("buy").setAttribute("aria-pressed", String(side === "buy"));
  $("sell").setAttribute("aria-pressed", String(side === "sell"));
  $("place").classList.toggle("sell", side === "sell");
  $("place").textContent = busy ? "Submitting…" : (side === "buy" ? "Place buy order" : "Place sell order");
}
function setSide(value) {
  if (!market() || busy) return;
  side = value;
  status("");
  defaultPrice();
  updateTicket();
}
function useLevel(value, price) {
  if (!market() || state.readOnly || busy) return;
  setSide(value);
  $("limit-price").value = price;
  updateTicket();
  $("quantity").focus();
}
function emptyRow(columns, text) {
  const tr = element("tr"), td = element("td", text, "empty");
  td.colSpan = columns;
  tr.append(td);
  return tr;
}
function drawBook(id, levels) {
  const body = $(id);
  if (!levels.length) {
    body.replaceChildren(emptyRow(3, id === "bids" ? "No funded bids" : "No funded asks"));
    return;
  }
  const maximum = levels.reduce((max, row) => Math.max(max, Number(row.quantity)), 0);
  const orderSide = id === "bids" ? "sell" : "buy";
  body.replaceChildren(...levels.map((row) => {
    const tr = element("tr", null, "level");
    tr.style.setProperty("--fill", (100 * Number(row.quantity) / maximum).toFixed(2) + "%");
    const first = element("td");
    if (state.readOnly) {
      first.textContent = grouped(row.price);
    } else {
      const pick = element("button", grouped(row.price));
      pick.type = "button";
      pick.setAttribute("aria-label", (orderSide === "buy" ? "Buy" : "Sell") + " " + symbol + " at " + row.price + " SILT");
      first.append(pick);
      tr.onclick = () => useLevel(orderSide, row.price);
    }
    tr.append(first, element("td", grouped(row.quantity)), element("td", grouped(row.total)));
    return tr;
  }));
}
function drawActivity() {
  const book = market();
  if (!book || state.readOnly) return;
  const orders = activity === "orders";
  $("my-orders").setAttribute("aria-pressed", String(orders));
  $("prints").setAttribute("aria-pressed", String(!orders));
  const fields = orders ? ["Side", "Price (SILT)", "Open size (" + symbol + ")", ""] : ["Time (local)", "Side", "Price (SILT)", "Size (" + symbol + ")"];
  const heading = element("tr");
  heading.append(...fields.map((field) => element("th", field)));
  $("activity-head").replaceChildren(heading);
  const rows = orders ? book.orders : book.trades;
  $("activity-body").replaceChildren(...(rows.length ? rows.map((row) => {
    const tr = element("tr");
    if (!orders) {
      tr.append(element("td", new Date(row.time).toLocaleTimeString([], {hour12:false})));
    }
    tr.append(element("td", row.side === "buy" ? "Buy" : "Sell", row.side === "buy" ? "tag-buy" : "tag-sell"),
      element("td", grouped(row.price)), element("td", grouped(row.quantity)));
    if (orders) {
      const cell = element("td"), button = element("button", "Cancel", "cancel");
      button.type = "button";
      button.disabled = busy;
      button.setAttribute("aria-label", "Cancel " + row.side + " order at " + row.price + " SILT");
      button.onclick = () => mutate("/api/cancel", {symbol, id:row.id});
      cell.append(button);
      tr.append(cell);
    }
    return tr;
  }) : [emptyRow(4, orders ? "No open orders for this market." : "No trades recorded.")]));
}
function drawBalances() {
  const holdings = Object.entries(state.account.balances);
  holdings.sort(([a], [b]) => a === "SILT" ? -1 : b === "SILT" ? 1 : a.localeCompare(b));
  $("balances").replaceChildren(...holdings.map(([asset, amount]) => {
    const row = element("div");
    row.append(element("dt", asset), element("dd", grouped(amount)));
    return row;
  }));
}
function drawChart() {
  const book = market();
  if (!book || $("workspace").hidden) return;
  const canvas = $("depth"), width = canvas.clientWidth, height = canvas.clientHeight;
  if (width < 1 || height < 1) return;
  const ratio = window.devicePixelRatio || 1;
  canvas.width = Math.round(width * ratio);
  canvas.height = Math.round(height * ratio);
  const ctx = canvas.getContext("2d");
  ctx.scale(ratio, ratio);
  ctx.font = '10px "IBM Plex Mono", monospace';
  const left = 39, right = width - 16, top = 6, bottom = height - 22;
  const all = [...book.bids, ...book.asks];
  plottedLevels = [];
  if (!all.length) {
    ctx.fillStyle = "#c3c9b8";
    ctx.textAlign = "center";
    ctx.fillText("No resting liquidity", width / 2, height / 2);
    return;
  }
  const sortedPrices = [...new Set(all.map((row) => grains(row.price)))].sort(
    (a, b) => a < b ? -1 : a > b ? 1 : 0,
  );
  const low = sortedPrices[0], high = sortedPrices.at(-1);
  // Preserve one-grain spreads even when the price itself exceeds JS Number precision.
  const margin = (high - low) / 25n || grains(book.priceTick) || 1n;
  const min = low >= margin ? low - margin : 0n;
  const max = high + margin;
  const sum = (rows) => rows.reduce((n, row) => n + Number(row.quantity), 0);
  const cap = Math.max(sum(book.bids), sum(book.asks));
  const x = (p) => left + Number(p - min) / Number(max - min) * (right - left);
  const y = (n) => bottom - n/cap*(bottom-top);
  ctx.lineWidth = 1;
  for (let i=0;i<=3;i++) {
    const amount = cap * i / 3, yy = y(amount);
    ctx.strokeStyle = "#3b4435"; ctx.beginPath(); ctx.moveTo(left,yy); ctx.lineTo(right,yy); ctx.stroke();
    ctx.fillStyle = "#b3b9a9"; ctx.textAlign = "right"; ctx.fillText(numberFormat.format(amount), left-5, yy+3);
  }
  function series(rows, edge, stroke, fill) {
    if (!rows.length) return;
    const first = x(grains(rows[0].price));
    ctx.beginPath(); ctx.moveTo(first,bottom);
    let lastY = bottom, total = 0n;
    for (const row of rows) {
      const xx = x(grains(row.price));
      ctx.lineTo(xx,lastY);
      total += grains(row.quantity);
      lastY = y(Number(total)/1e9);
      ctx.lineTo(xx,lastY);
      plottedLevels.push({x:xx, price:row.price, total:decimal(total)});
    }
    ctx.lineTo(edge,lastY);
    ctx.strokeStyle = stroke; ctx.lineWidth = 1.8; ctx.stroke();
    ctx.lineTo(edge,bottom); ctx.lineTo(first,bottom); ctx.closePath();
    ctx.fillStyle = fill; ctx.fill();
  }
  series(book.bids,left,"#9bd6b8","rgba(114,181,140,.22)");
  series(book.asks,right,"#edb7a7","rgba(216,151,129,.19)");
  // Price labels use real levels at the extremes and center to preserve decimal precision.
  const labels = [...new Set([low, sortedPrices[Math.floor(sortedPrices.length / 2)], high])];
  let lastEnd = -Infinity;
  for (const price of labels) {
    const label = decimal(price);
    const w = ctx.measureText(label).width;
    const start = Math.max(0, Math.min(width-w, x(price)-w/2));
    if (start < lastEnd+5) continue;
    ctx.textAlign = "left"; ctx.fillStyle = "#bfc6b5"; ctx.fillText(label,start,bottom+15); lastEnd=start+w;
  }
}
function drawMarket(resetPrice) {
  drawTabs();
  const book = market();
  $("workspace").hidden = !book;
  $("connection").textContent = book ? "" : "No subnets have registered on this network yet.";
  if (!book) return;
  const otherView = new URL("/", location.href);
  if (!recorded) otherView.searchParams.set("rehearsal", "1");
  otherView.searchParams.set("market", symbol);
  $("source-link").href = otherView;
  $("workspace").classList.toggle("read-only", !!state.readOnly);
  for (const name of ["ticket", "wallet", "activity"]) {
    document.querySelector("." + name).hidden = !!state.readOnly;
  }
  $("pair-symbol").textContent = symbol;
  $("best-bid").textContent = book.bids[0] ? grouped(book.bids[0].price) : "—";
  $("best-ask").textContent = book.asks[0] ? grouped(book.asks[0].price) : "—";
  $("spread").textContent = book.bids.length && book.asks.length
    ? grouped(decimal(grains(book.asks[0].price) - grains(book.bids[0].price))) : "—";
  $("chart-axis").textContent = "Cumulative " + symbol;
  $("chart-hover").textContent = "";
  $("book-unit").textContent = "Size in " + symbol;
  // Older recorded SDK snapshots contain placeholder empty trade arrays.
  $("trade-history-status").hidden = state.tradeHistoryAvailable ?? !state.readOnly;
  const coverage = $("depth-coverage");
  coverage.hidden = !book.visibleOrdersPerSide;
  coverage.textContent = book.visibleOrdersPerSide
    ? "Depth shows the first " + book.visibleOrdersPerSide + " orders per side. This pair has " +
      grouped(book.bidOrders) + " bids and " + grouped(book.askOrders) + " asks." : "";
  drawBook("bids",book.bids); drawBook("asks",book.asks);
  if (!state.readOnly) {
    if (resetPrice) defaultPrice();
    $("quantity-unit").textContent = symbol;
    $("price-unit").textContent = "SILT per " + symbol;
    $("fee").textContent = grouped(state.fee) + " SILT";
    drawBalances(); drawActivity(); updateTicket();
  }
  drawChart();
}
function display(next) {
  const changed = !state || next.revision !== state.revision ||
    next.readOnly !== state.readOnly || next.finalizedHash !== state.finalizedHash;
  state = next;
  connected(true);
  $("network-label").textContent = recorded ? "Recorded localnet" : state.readOnly ? (state.network || "Silt SDK") : "Local reference network";
  const sourceLink = $("source-link");
  sourceLink.hidden = state.readOnly && !recorded;
  sourceLink.textContent = recorded ? "Open trading demo" : "View recorded localnet";
  $("network-detail").textContent = state.readOnly ? "Read-only · Finalized block " + grouped(state.finalizedHeight) : "Demo funds · Prices in SILT";
  if (changed || !symbol) {
    const selected = state.markets.some((item) => item.symbol === symbol);
    if (!selected) {
      const requested = new URLSearchParams(location.search).get("market");
      symbol = state.markets.find((item) => item.symbol === requested)?.symbol ?? state.markets[0]?.symbol;
    }
    drawMarket(!selected);
  } else if (market()) {
    $("connection").textContent = "";
  }
}
async function refresh() {
  if (polling || busy) return;
  const seq = accessSequence;
  polling = true;
  try {
    const response = await fetch(recorded ? "/api/rehearsal" : "/api/state", {cache:"no-store"});
    if (!response.ok) throw new Error("Market data is unavailable.");
    const next = await response.json();
    if (seq === accessSequence) display(next);
  } catch {
    if (seq === accessSequence) {
      connected(false);
      $("connection").textContent = recorded ? "Could not load the recorded localnet. Reload this page to retry." : state ? "Connection lost. Showing the last received market snapshot." : "Could not reach the market server. Retrying…";
    }
  } finally { polling = false; }
}
function disableControls(value) {
  for (const target of ["buy", "sell", "limit-price", "quantity", "place"]) $(target).disabled = value;
  for (const button of document.querySelectorAll("#markets button,.cancel")) button.disabled = value;
}
async function mutate(path, body) {
  if (busy || !state || state.readOnly) return;
  busy = true; accessSequence++; disableControls(true); updateTicket(); status("");
  try {
    const response = await fetch(path,{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify(body)});
    const result = await response.json();
    if (!response.ok) throw new Error(result.error || "Order request failed.");
    display(result.state);
    if (path === "/api/orders") $("quantity").value="";
    status(result.message || "Order updated.");
  } catch (error) {
    status(error.message || "Could not reach the market server.",true);
  } finally {
    busy=false; disableControls(false); updateTicket(); drawActivity();
  }
}
$("order-form").addEventListener("submit", (event) => {
  event.preventDefault();
  const price = $("limit-price").value.trim(), quantity = $("quantity").value.trim();
  const priceGrains = grains(price), quantityGrains = grains(quantity);
  if (priceGrains === null || priceGrains <= 0n || quantityGrains === null || quantityGrains <= 0n) {
    status("Enter positive decimal amounts with up to nine fractional places.",true);
    return;
  }
  const book = market();
  const lot = grains(book.lotSize), tick = grains(book.priceTick);
  if (lot && quantityGrains % lot !== 0n) {
    status("Quantity must be a multiple of " + book.lotSize + " " + symbol + ".",true); return;
  }
  if (tick && priceGrains % tick !== 0n) {
    status("Price must be a multiple of " + book.priceTick + " SILT.",true); return;
  }
  mutate("/api/orders",{symbol,side,quantity:decimal(quantityGrains),price:decimal(priceGrains)});
});
$("buy").onclick = () => setSide("buy");
$("sell").onclick = () => setSide("sell");
$("limit-price").oninput = $("quantity").oninput = updateTicket;
$("my-orders").onclick = () => {activity="orders";drawActivity();};
$("prints").onclick = () => {activity="trades";drawActivity();};
$("depth").onpointermove = (event) => {
  const xx = event.clientX - $("depth").getBoundingClientRect().left;
  const level = plottedLevels.reduce((nearest, row) => !nearest || Math.abs(row.x-xx)<Math.abs(nearest.x-xx) ? row : nearest, null);
  $("chart-hover").textContent = level ? grouped(level.total) + " " + symbol + " at " + grouped(level.price) + " SILT" : "";
};
$("depth").onpointerleave = () => {$("chart-hover").textContent="";};
new ResizeObserver(drawChart).observe($("canvas-frame"));
refresh();
if (!recorded) {
  setInterval(() => {if (!document.hidden) refresh();}, 3000);
  document.addEventListener("visibilitychange", () => {if (!document.hidden) refresh();});
}
