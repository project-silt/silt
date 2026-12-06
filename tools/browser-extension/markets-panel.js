import {formatUnits as units, market, query, subnetBurn, tickerBytes} from "./network.js";
import {decodeSubnetRewards} from "./miner-rewards.js";

const unit = 1_000_000_000n;

// Prices are SILT grains per whole alpha and quantities are alpha grains.
export function bookStats({bids,asks}) {
  const bid = bids[0]?.price, ask = asks[0]?.price;
  return {
    spread:bid != null && ask != null ? ask - bid : null,
    bidFunds:bids.reduce((n,l) => n + l.price*l.quantity/unit, 0n),
    askSize:asks.reduce((n,l) => n + l.quantity, 0n)
  };
}

export async function marketSupply(s,ticker) {
  const asset = tickerBytes(ticker);
  const [record,custody,burn] = await Promise.all([
    query(s,3,asset), query(s,19,asset,20), s.version >= 15 ? subnetBurn(s,asset) : null
  ]);
  const {issued,asks,services,taskEscrow} = decodeSubnetRewards(record,null);
  if (burn && burn.issued !== issued) throw new Error("Conflicting subnet issuance at this block.");
  const burned = burn?.burned ?? 0n, circulating = issued - burned;
  const staked = custody.u64(); custody.u64(); custody.done();
  const free = circulating - asks - services - taskEscrow - staked;
  if (free < 0n) throw new Error("Custody exceeds issuance at this block.");
  return {issued,burned,circulating,free,staked,asks,reserved:services+taskEscrow};
}

function drawDepth(canvas, book) {
  const bids = book.bids, asks = book.asks;
  const prices = [...bids,...asks].map(l => l.price);
  if (!prices.length || !canvas.clientWidth) return;
  const low = prices.reduce((a,b)=>a<b?a:b), high = prices.reduce((a,b)=>a>b?a:b);
  const totals = [bids,asks].map(side=>side.reduce((n,l)=>n+l.quantity,0n));
  const max = totals[0] > totals[1] ? totals[0] : totals[1];
  const w=canvas.clientWidth,h=canvas.clientHeight, pad=7, dpr=Math.min(window.devicePixelRatio || 1, 3);
  canvas.width=Math.round(w*dpr);canvas.height=Math.round(h*dpr);
  const ctx=canvas.getContext("2d");ctx.scale(dpr,dpr);
  const ratio=(a,b)=>Number(a*1_000_000n/b)/1_000_000;
  const ticks=[max,max/2n,0n].filter((v,i,arr)=>arr.indexOf(v)===i);
  ctx.font="10px system-ui";
  const inset=Math.min(w*.33,Math.max(...ticks.map(q=>ctx.measureText(units(q)).width))+9);
  const x=p=>low===high ? (w+inset)/2 : inset+ratio(p-low,high-low)*(w-inset-pad);
  const y=q=>h-pad-ratio(q,max)*(h-2*pad);
  ctx.strokeStyle="#323c32";ctx.lineWidth=1;
  ctx.fillStyle="#b6bba9";ctx.textBaseline="middle";
  for (const tick of ticks) {
    const line=y(tick);ctx.fillText(units(tick),0,line,inset-5);
    ctx.beginPath();ctx.moveTo(inset,line);ctx.lineTo(w,line);ctx.stroke();
  }
  for(const [side,stroke,fill] of [[bids,"#b0d5a5","#9bc78a2f"],[asks,"#ecb399","#e6a58626"]]){
    if(!side.length)continue;
    let total=0n;
    const path=new Path2D();path.moveTo(x(side[0].price),y(0n));
    for (const level of side) {
      path.lineTo(x(level.price),y(total)); total+=level.quantity;path.lineTo(x(level.price),y(total));
    }
    const area=new Path2D(path);area.lineTo(x(side.at(-1).price),y(0n));area.closePath();
    ctx.fillStyle=fill;ctx.fill(area);ctx.strokeStyle=stroke;ctx.lineWidth=2;ctx.stroke(path);
  }
}

export function mountMarkets(select) {
  const node = id=>document.getElementById(id);
  const panel=node("depth-panel"), canvas=node("market-depth"), directory=node("pair-directory");
  let frame=null,revision=0,last="",supplyKey="",dirKey="";
  const redraw=()=>{if(frame && !panel.hidden) drawDepth(canvas,frame);};
  new ResizeObserver(redraw).observe(canvas);
  directory.addEventListener("click",event=>{
    const pair=event.target.closest("button[data-pair]");
    if(pair) {directory.hidden=true;node("browse-pairs").setAttribute("aria-expanded","false");select(pair.dataset.pair);}
  });
  function loadDirectory(s,page,book) {
    const key=[s.at,book.ticker,...page.tickers].join("/");
    if (directory.hidden || dirKey===key) return;
    dirKey=key;
    const rows=directory.querySelector("tbody");
    const items=page.tickers.map(ticker=>{
      const tr=document.createElement("tr"),button=document.createElement("button");
      button.textContent=ticker+" / SILT";button.className="text-link";button.dataset.pair=ticker;
      tr.insertCell().append(button);tr.insertCell().textContent="…";tr.insertCell().textContent="…";
      return tr;
    });
    rows.replaceChildren(...items);
    page.tickers.forEach(async (ticker,i)=>{
      try {
        const m=ticker===book.ticker?book:await market(s,ticker);
        items[i].cells[1].textContent=m.bids.length?units(m.bids[0].price):"—";
        items[i].cells[2].textContent=m.asks.length?units(m.asks[0].price):"—";
      }catch{items[i].cells[1].textContent=items[i].cells[2].textContent="Unavailable";}
    });
  }
  function update(s,page,book) {
    if (!s || !book || !page) {
      revision++; last=dirKey=supplyKey=""; frame=null;directory.hidden=true;
      node("browse-pairs").setAttribute("aria-expanded","false");node("browse-pairs").disabled=true;return;
    }
    node("browse-pairs").disabled=false;
    frame=book;
    const k=s.genesis+"/"+book.ticker;
    if(last!==k){last=k;node("market-issued").textContent="…";node("market-custody").replaceChildren();}
    node("pair-mark").textContent=book.ticker[0];
    const stats=bookStats(book);
    node("market-spread").textContent=stats.spread==null?"—":units(stats.spread)+" SILT";
    const prices=[...book.bids,...book.asks].map(l=>l.price);
    panel.hidden=!prices.length;
    if(prices.length){
      node("depth-low").textContent=units(prices.reduce((a,b)=>a<b?a:b));node("depth-high").textContent=units(prices.reduce((a,b)=>a>b?a:b));
      node("depth-unit").textContent=(book.pages ? "Depth on first page · " : "Cumulative ")+book.ticker;
      canvas.setAttribute("aria-label",(book.pages ? "Depth on the first page. " : "Funded depth. ")+units(stats.bidFunds)+" SILT in bids and "+units(stats.askSize)+" "+book.ticker+" in asks.");
      redraw();
    }
    loadDirectory(s,page,book);
    if(supplyKey===s.at+"/"+k) return;
    supplyKey=s.at+"/"+k;
    const active=++revision;
    marketSupply(s,book.ticker).then(values=>{
      if(active!==revision)return;
      node("market-issued").textContent=units(values.circulating)+" "+book.ticker;
      const entries=[["In free balances",values.free],["Staked",values.staked],["In sell orders",values.asks],["Reserved for work and services",values.reserved]].map(([a,n])=>[a,units(n)+" "+book.ticker]);
      if (values.burned > 0n) entries.push(["Total issued",units(values.issued)+" "+book.ticker],
        ["Permanently burned",units(values.burned)+" "+book.ticker]);
      const bidLabel = book.pages?.Buy.next ? "SILT funding the first page of bids" : "SILT funding buy orders";
      entries.push([bidLabel,units(stats.bidFunds)+" SILT"]);
      node("market-custody").replaceChildren(...entries.map(([a,v])=>{
        const row=document.createElement("div"),label=document.createElement("dt"),amount=document.createElement("dd");
        label.textContent=a;amount.textContent=v;row.append(label,amount);return row;
      }));
    }).catch(()=>{if(active===revision){node("market-issued").textContent="Unavailable";node("market-custody").replaceChildren();}});
  }
  return {update,toggleDirectory() {directory.hidden=!directory.hidden;dirKey="";node("browse-pairs").setAttribute("aria-expanded",String(!directory.hidden));}};
}
