// Fee options stay collapsed unless the user wants to override automatic selection.
export function mountFeePicker(host, prefix, invalidate = () => {}) {
  const details = document.createElement("details");
  details.id = prefix + "-fee-options";
  details.innerHTML = '<summary>Fee payment · Automatic</summary><label>Pay the network fee with<select><option value="auto">Automatic</option><option value="native">SILT</option><option value="token">Subnet token from free balance</option><option value="withdrawal">Tokens from this withdrawal</option></select></label><label hidden>Fee token<input placeholder="GAMMA" maxlength="12" autocomplete="off" spellcheck="false"></label><p class="hint"></p>';
  host.append(details);
  const mode = details.querySelector("select"), token = details.querySelector("input"), summary = details.querySelector("summary");
  const help = details.querySelector(".hint");
  mode.id = prefix + "-fee-mode"; token.id = prefix + "-fee-ticker";
  let fallback = "", identity = "", revision = 0;
  function paint() {
    token.parentElement.hidden = mode.value !== "token";
    summary.textContent = "Fee payment · " + ({auto:"Automatic",native:"SILT",withdrawal:"From withdrawal",token:token.value.trim().toUpperCase() || "Choose token"}[mode.value]);
    help.hidden = mode.value !== "auto";
    help.textContent = "Use available SILT first. If it falls short, preview a sale of the selected subnet token into funded bids.";
  }
  mode.addEventListener("change",() => {
    if (mode.value === "token" && !token.value) token.value=fallback;
    revision++; paint(); invalidate();
  });
  token.addEventListener("input",() => { revision++; paint(); invalidate(); });
  return {
    get revision() { return revision; },
    update(key,ticker,canWithdraw = false) {
      if (identity !== key) { mode.value="auto"; token.value=""; details.open=false; identity=key; revision++; }
      fallback=ticker || ""; token.placeholder=fallback || "GAMMA";
      mode.querySelector('[value="withdrawal"]').hidden=!canWithdraw;
      if (!canWithdraw && mode.value === "withdrawal") mode.value="auto";
      paint();
    },
    choice(ticker = fallback) {
      return {mode:mode.value, ticker:mode.value === "token" ? token.value.trim().toUpperCase() : ticker};
    },
  };
}
