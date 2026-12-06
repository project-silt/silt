import {epochPolicy, formatUnits, fromHex, query, tickerBytes} from "./network.js";

export async function readHoldings(s, profile, page, market, first) {
  if (!profile) return [];
  return Promise.all(page.tickers.map(async ticker => {
    if (market?.ticker === ticker) return {ticker,amount:market.balance,registered:market.registeredMiner,usesEpochs:market.usesEpochs};
    const asset=tickerBytes(ticker);
    const [reader,subnet] = await Promise.all([query(s,2,[...asset,...fromHex("0x"+profile.account)]),
      first && !page.next ? query(s,3,asset) : null]);
    const amount = reader.u64(), registered = reader.flag();
    reader.done();
    if (subnet) subnet.take(52);
    return {ticker,amount,registered,usesEpochs:subnet ? epochPolicy(subnet) : null};
  }));
}

export function mountPortfolio(root, openMarket) {
  const rows = root.querySelector("tbody"), status = root.querySelector("#assets-status");
  root.addEventListener("click", e => {
    const b = e.target.closest("button[data-ticker]");
    if (b) openMarket(b.dataset.ticker);
  });
  return function update(holdings,page,previous,advanced) {
    const pager = root.querySelector(".pager");
    pager.hidden = !previous && !page?.next;
    root.querySelector("#assets-prev").disabled = !previous;
    root.querySelector("#assets-next").disabled = !page?.next;
    const visible = (holdings || []).filter(row => advanced || row.amount > 0n);
    rows.replaceChildren(...visible.map(({ticker,amount}) => {
      const tr = document.createElement("tr"), first = tr.insertCell();
      const mark = document.createElement("span"); mark.className="asset-mark"; mark.ariaHidden="true"; mark.textContent=ticker[0];
      first.append(mark,ticker);
      tr.insertCell().textContent = formatUnits(amount);
      const b = document.createElement("button"); b.className="secondary small"; b.textContent="Market"; b.dataset.ticker=ticker;
      b.setAttribute("aria-label","View "+ticker+" market"); tr.insertCell().append(b);
      return tr;
    }));
    root.querySelector("table").hidden = visible.length === 0;
    status.textContent = !page ? "Connect a node to see your tokens." : holdings == null ? "Balances unavailable."
      : visible.length ? "" : page.next || previous ? "No tokens on this page have a free balance." : "No subnet tokens have a free balance.";
    status.hidden = !status.textContent;
  };
}
