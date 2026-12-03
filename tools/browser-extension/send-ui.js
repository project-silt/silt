import {formatUnits} from "./network.js";
import {mountFeePicker} from "./fee-picker.js";
import {feeRows, receiptFeeText} from "./fee-payment.js";
import {parseAddress, signTransfer} from "./wallet.js";
import {reviewTransfer, submitTransfer} from "./send-rpc.js";

export function mountSend(root, {context, handled, onSign, stopTracking}) {
  root.innerHTML = `<button type="button" id="send-open" aria-expanded="false">Send</button>
    <form id="send-form" class="box" hidden><h2>Send tokens</h2>
      <label>Asset<select id="send-asset"></select></label>
      <label>Silt receiving address<input id="send-to" required spellcheck="false" autocomplete="off"></label>
      <label>Amount<input id="send-amount" required inputmode="decimal" autocomplete="off" placeholder="0.00"></label>
      <div id="send-fees"></div>
      <div class="actions"><button id="send-review">Review transfer</button>
        <button id="send-cancel" type="button" class="secondary">Cancel</button></div></form>
    <form id="send-sign" class="box" hidden><h2>Review transfer</h2><dl class="ledger" id="send-terms"></dl>
      <label>Wallet password<input id="send-password" type="password" required autocomplete="off"></label>
      <div class="actions"><button id="send-confirm">Sign and send</button>
      <button type="button" id="send-edit" class="secondary">Back</button></div></form>
    <p id="send-receipt" class="hint" role="status" hidden></p>
    <button type="button" id="send-stop" class="text-link" hidden>Stop tracking transfer</button>`;
  const el = id => root.querySelector("#send-" + id);
  const asset = el("asset");
  const feePicker = mountFeePicker(el("fees"),"send");
  let review = null, opened = false, identity = "", options = "", revision = 0;
  function clear() {
    revision++;
    review = null; opened = false;
    el("password").value = "";
    el("form").reset();
    el("form").hidden = true; el("sign").hidden = true;
    el("open").setAttribute("aria-expanded","false");
  }
  function render() {
    const {profile, snap, network, pending, sendReceipt, marketPage, alphaHoldings, trackingError} = context();
    const selected = [profile?.account, profile?.vault?.cipher?.data, network?.endpoint, snap?.genesis].join("/");
    if (identity !== selected) { clear(); identity = selected; }
    const tickers = ["SILT", ...(marketPage?.tickers || [])], key = tickers.join("/");
    if (options !== key) {
      const saved = asset.value;
      asset.replaceChildren(...tickers.map(ticker => new Option(ticker)));
      if (tickers.includes(saved)) asset.value = saved;
      options = key;
    }
    const feeTicker = asset.value === "SILT" ? alphaHoldings?.find(row => row.amount > 0n)?.ticker : asset.value;
    feePicker.update(identity, feeTicker);
    const enabled = !!(profile?.vault && snap?.pos && !snap.provisional && !pending);
    el("open").disabled = !enabled;
    el("open").title = !profile?.vault ? "Choose a signing account to send." :
      !snap?.pos ? "Connect to a finalized NPoS network to send." : pending ? "Waiting for your pending transaction." : "";
    el("open").hidden = opened;
    el("open").setAttribute("aria-expanded",String(opened));
    el("form").hidden = !opened || !!review;
    el("sign").hidden = !review;
    const awaiting = !!snap && pending?.category === "send";
    const summary = !snap || !profile ? "" : awaiting ? "Awaiting finalized transfer receipt. " + (trackingError || pending.extrinsic_hash) :
      !sendReceipt ? "" : (sendReceipt.error ? "Transfer failed · " + sendReceipt.error :
        "Sent " + formatUnits(sendReceipt.quantity) + " " + sendReceipt.ticker) +
        " · Block " + sendReceipt.height.toLocaleString("en-US") + receiptFeeText(sendReceipt);
    el("receipt").textContent = summary; el("receipt").hidden = !summary; el("stop").hidden = !awaiting;
  }
  el("open").addEventListener("click", () => { opened = true; render(); el("to").focus(); });
  el("stop").addEventListener("click",handled(stopTracking));
  el("cancel").addEventListener("click", () => { clear(); render(); el("open").focus(); });
  el("edit").addEventListener("click", () => { review = null; el("password").value = ""; render(); });
  asset.addEventListener("change", render);
  el("form").addEventListener("submit", handled(async () => {
    const stamp = revision, {profile, snap, saved} = context();
    if (!profile?.vault || !snap?.pos || context().pending) throw new Error("Connect a signing account first.");
    const raw = el("to").value.trim(), ticker = asset.value, amountInput = el("amount").value.trim();
    if (saved.some(p => p.bittensorAddress === raw)) {
      throw new Error("This is a linked Bittensor identity. Use its Silt receiving address or prefix it with bittensor:.");
    }
    const destination = await parseAddress(raw);
    const checked = await reviewTransfer(snap.call, {genesis:snap.genesis, account:profile.account,
      to:destination.account, ticker, amountInput, feeChoice:feePicker.choice()});
    if (stamp !== revision || context().view !== "wallet" || context().pending) return;
    const rows = [["Amount", formatUnits(checked.request.amount) + " " + ticker],["From",profile.address],
      ["To · Silt receiving address",destination.address],...feeRows(checked)];
    el("terms").replaceChildren(...rows.map(([label,value]) => {
      const row = document.createElement("div"), term = document.createElement("dt"), detail = document.createElement("dd");
      term.textContent = label; detail.textContent = value;
      if (label === "From" || label.startsWith("To ")) detail.className = "send-address";
      row.append(term,detail); return row;
    }));
    review = checked; render(); el("password").focus();
  }));
  el("sign").addEventListener("submit", handled(async () => {
    if (!review) throw new Error("Review your transfer first.");
    await onSign(review, review.request,"send-password",signTransfer,submitTransfer,
      {category:"send",ticker:review.ticker,quantity:review.request.amount,to:review.to});
  }));
  return {clear, render, get reviewing() { return !!review; }};
}
