// SPDX-License-Identifier: GPL-3.0-or-later
// Adapted 2026-12-01 from Talisman v3.7.1 popup/BottomNav, NavigationDrawer,
// dashboard/DashboardAccountsSidebar, and CopyAddress/CopyAddressCopyForm.
// The popup and dashboard share the Silt account selector and transaction screens.
import {chooseWalletAccount, walletAccounts} from "./popup.js";
import {sidebarAccounts, accountList} from "./sidebar-accounts.js";
import qrcode from "./qr-code.js";

const byId = id => document.getElementById(id);
const nav = document.querySelector("nav");
const select = chooseWalletAccount;

function button(label, handler) {
  const el = document.createElement("button");
  el.type = "button";
  el.textContent = label;
  el.addEventListener("click", handler);
  return el;
}

function modal(title, id) {
  const dialog = document.createElement("dialog");
  dialog.id = id;
  dialog.className = "wallet-sheet";
  dialog.setAttribute("aria-labelledby", id + "-title");
  const heading = document.createElement("h2");
  heading.id = id + "-title";
  heading.textContent = title;
  const close = button("Close", () => dialog.close());
  close.className = "secondary small";
  const header = document.createElement("div");
  header.className = "sheet-heading";
  header.append(heading, close);
  dialog.append(header);
  document.body.append(dialog);
  return dialog;
}

const sidebar = accountList("Accounts", {
  select, manage: () => byId("toolbar-account").click(), add: () => byId("create-open").click()
});
sidebar.element.id = "fork-sidebar";
nav.querySelector('[data-view="settings"]').before(sidebar.element);
const accountManager = accountList("Your accounts", {select});
accountManager.element.id = "fork-accounts";
byId("picker-label").before(accountManager.element);

// Like Talisman's bottom navigation, keep the primary portfolio actions in reach
// and group the less-frequent routes in a keyboard-accessible sheet.
const more = modal("More", "fork-navigation");
const links = document.createElement("div");
links.className = "drawer-links";
const routes = [["accounts","Accounts"],["miners","Miner rewards"],["plans","Purchase plans"],["settings","Network settings"]];
for (const [route, label] of routes) {
  links.append(button(label, () => {
    more.close();
    if (route === "accounts") byId("toolbar-account").click();
    else nav.querySelector('[data-view="' + route + '"]').click();
  }));
}
more.append(links);
const moreButton = button("More", () => more.showModal());
moreButton.id = "fork-more";
moreButton.setAttribute("aria-haspopup", "dialog");
moreButton.setAttribute("aria-controls", more.id);
nav.append(moreButton);
const extraRoutes = Array.from(nav.querySelectorAll('[data-view="miners"],[data-view="plans"],[data-view="settings"]'));
function markMore() {
  const current = extraRoutes.find(item => item.hasAttribute("aria-current"));
  moreButton.classList.toggle("more-current", Boolean(current));
  moreButton.setAttribute("aria-label", current ? "More, viewing " + current.getAttribute("aria-label") : "More");
}
const routeObserver = new MutationObserver(markMore);
for (const item of extraRoutes) routeObserver.observe(item, {attributes: true, attributeFilter: ["aria-current"]});
markMore();

const receive = modal("Receive on Silt", "fork-receive-sheet");
const canvas = document.createElement("canvas");
canvas.id = "fork-receive-qr";
canvas.setAttribute("role", "img");
canvas.setAttribute("aria-label", "QR code for this Silt receiving address");
const address = document.createElement("code");
address.id = "fork-receive-address";
const receipt = document.createElement("p");
receipt.className = "hint";
receipt.setAttribute("role", "status");
let displayedAddress;

function drawQr(data) {
  const code = qrcode(0, "M");
  code.addData(data, "Byte");
  code.make();
  const count = code.getModuleCount();
  // Each module has an integral pixel width, with a four-module quiet zone.
  const cell = 5;
  canvas.width = canvas.height = (count + 8) * cell;
  const ctx = canvas.getContext("2d");
  ctx.fillStyle = "#ffffff";
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  ctx.fillStyle = "#111511";
  for (let y = 0; y < count; y++) {
    for (let x = 0; x < count; x++) {
      if (code.isDark(y, x)) ctx.fillRect((x + 4) * cell, (y + 4) * cell, cell, cell);
    }
  }
}

const copy = button("Copy Silt address", async () => {
  if (!displayedAddress || walletAccounts().selected !== displayedAddress) {
    receive.close();
    return;
  }
  try {
    await navigator.clipboard.writeText(displayedAddress);
    receipt.textContent = "Silt address copied.";
  } catch {
    receipt.textContent = "Select and copy the full address above.";
  }
});
copy.id = "fork-receive-copy";
receive.append(canvas, address, copy, receipt);
receive.addEventListener("close", () => {
  displayedAddress = null;
  receipt.textContent = "";
  address.textContent = "";
});
const openReceive = button("Receive", () => {
  const {profiles, selected} = walletAccounts();
  if (!selected || profiles.some(p => p.address === selected && p.type === "historical")) return;
  displayedAddress = selected;
  address.textContent = selected;
  drawQr(selected);
  receive.showModal();
});
openReceive.id = "fork-receive";
openReceive.className = "secondary small";
openReceive.setAttribute("aria-haspopup", "dialog");
openReceive.setAttribute("aria-controls", receive.id);
byId("copy-address").after(openReceive);

function render() {
  const {profiles, selected} = walletAccounts();
  openReceive.disabled = profiles.some(p => p.address === selected && p.type === "historical");
  if (receive.open && (selected !== displayedAddress || openReceive.disabled)) receive.close();
  const catalog = sidebarAccounts(profiles);
  sidebar.update(catalog, selected);
  accountManager.update(catalog, selected);
  accountManager.element.hidden = profiles.length === 0;
}
document.addEventListener("silt-fork-accounts", () => queueMicrotask(render));
render();
