"use strict";
const field = document.querySelector("#search");
const results = document.querySelector("#results");
const menu = document.querySelector("#menu");
const nav = document.querySelector("#nav");
for (const table of document.querySelectorAll("article table")) {
  const wrapper = document.createElement("div");
  wrapper.className = "table-wrap";
  table.replaceWith(wrapper);
  wrapper.append(table);
}
const macLink = document.querySelector("#mac-cli-release");
let macReleaseLookup;
function loadMacRelease() {
  if (macReleaseLookup) return;
  macReleaseLookup = import("./mac-cli-release.js")
    .then(module => module.latestMacRelease())
    .then(release => {
      if (!release) return;
      const guide = window.siltDocs.find(page => page.url === "siltcli.html");
      if (guide) guide.text += " " + release.version + " " + release.wheel;
      const install = document.querySelector("#mac-cli-install");
      if (macLink && install) {
        macLink.href = release.url;
        macLink.textContent = "Mac CLI " + release.version + " for Apple Silicon";
        install.textContent = install.textContent.replace("project_silt_cli-*-py3-none-macosx_*_arm64.whl", release.wheel);
      }
      if (!results.hidden && field.value.trim()) showResults();
    })
    .catch(() => { /* The static guide links to the release list and installs the verified wheel. */ });
}
if (macLink) loadMacRelease();
function showResults() {
  const query = field.value.trim().toLowerCase();
  results.replaceChildren();
  results.hidden = !query;
  if (!query) return;
  if (/rc\d|\d+\.\d+/.test(query)) loadMacRelease();
  const words = query.split(/\s+/);
  const matches = window.siltDocs
    .map((page) => {
      const section = page.sections.find(([, title]) =>
        words.every((w) => title.toLowerCase().includes(w))
      );
      const titleMatch = words.every((w) =>
        page.title.toLowerCase().includes(w)
      );
      const score = titleMatch
        ? 3
        : section
        ? 2
        : words.every((w) => page.text.toLowerCase().includes(w))
        ? 1
        : 0;
      return { page, section: titleMatch ? null : section, score };
    })
    .filter((hit) => hit.score)
    .sort((a, b) => b.score - a.score);
  for (const { page, section } of matches) {
    const a = document.createElement("a");
    a.href = page.url + (section ? "#" + section[0] : "");
    a.textContent = page.title;
    if (section) {
      const detail = document.createElement("small");
      detail.textContent = section[1];
      a.append(detail);
    }
    results.append(a);
  }
  if (!matches.length) {
    const empty = document.createElement("p");
    empty.textContent = "No guides match this search.";
    results.append(empty);
  }
}
field.addEventListener("input", showResults);
field.addEventListener("focus", showResults);
document.addEventListener("keydown", (event) => {
  if (
    event.key === "/" &&
    !event.metaKey &&
    !event.ctrlKey &&
    !event.altKey &&
    document.activeElement !== field
  ) {
    event.preventDefault();
    field.focus();
  }
  if (event.key === "Escape") {
    if (!results.hidden) {
      field.focus();
      results.hidden = true;
    }
    if (nav.classList.contains("open")) {
      nav.classList.remove("open");
      menu.setAttribute("aria-expanded", "false");
      menu.focus();
    }
  }
  if (
    event.target === field &&
    !results.hidden &&
    (event.key === "ArrowDown" || event.key === "Enter")
  ) {
    const top = results.querySelector("a");
    if (top) {
      event.preventDefault();
      if (event.key === "Enter") top.click();
      else top.focus();
    }
  } else if (
    !results.hidden &&
    results.contains(event.target) &&
    ["ArrowUp", "ArrowDown"].includes(event.key)
  ) {
    event.preventDefault();
    const links = Array.from(results.querySelectorAll("a"));
    const index = links.indexOf(event.target);
    const next =
      event.key === "ArrowUp"
        ? index - 1
        : Math.min(index + 1, links.length - 1);
    (links[next] || field).focus();
  }
});
document.addEventListener("focusin", (event) => {
  if (!event.target.closest(".search")) results.hidden = true;
});
document.addEventListener("click", (event) => {
  if (!event.target.closest(".search")) results.hidden = true;
});
menu.addEventListener("click", () =>
  menu.setAttribute("aria-expanded", String(nav.classList.toggle("open")))
);
