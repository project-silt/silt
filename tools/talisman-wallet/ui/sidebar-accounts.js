// SPDX-License-Identifier: GPL-3.0-or-later
// Adapted 2026-12-01 from Talisman v3.7.1 DashboardAccountsSidebar.tsx.
// Silt supplies public profiles and uses its own receiving addresses for selection.
import {addAccount} from "./account-catalog.js";
import {mountAccountRows} from "./account-rows.js";

/** Adapt the upstream portfolio/watched trees to Silt's public account snapshot. */
export function sidebarAccounts(profiles) {
  const catalog = {portfolio: [], watched: []};
  const accounts = new Map();
  for (const profile of profiles) {
    accounts.set(profile.address, profile);
    addAccount(profile.type === "ML-DSA-65" ? catalog.portfolio : catalog.watched, profile.address);
  }
  const treeItemToOption = item => accounts.get(item.address);
  return {
    portfolio: catalog.portfolio.map(treeItemToOption),
    watched: catalog.watched.map(treeItemToOption)
  };
}

export function accountList(title, {manage, add, select}) {
  const shelf = document.createElement("section");
  shelf.className = "account-shelf";
  shelf.setAttribute("aria-label", title);
  const heading = document.createElement("h2");
  heading.textContent = title;
  const head = document.createElement("div");
  head.className = "shelf-heading";
  head.append(heading);
  if (manage) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "text-link";
    button.textContent = "Manage";
    button.addEventListener("click", manage);
    head.append(button);
  }
  const tree = document.createElement("div");
  shelf.append(head, tree);
  const updateRows = mountAccountRows(tree, select);
  const addButton = add && document.createElement("button");
  if (addButton) {
    addButton.type = "button";
    addButton.className = "secondary";
    addButton.textContent = "Add account";
    addButton.addEventListener("click", add);
    shelf.append(addButton);
  }
  function update(groups, selected) {
    updateRows(groups, selected);
    if (addButton) addButton.hidden = Boolean(groups.portfolio.length || groups.watched.length);
  }
  return {element: shelf, update};
}
