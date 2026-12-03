// SPDX-License-Identifier: GPL-3.0-or-later
import { readFile, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

const here = dirname(fileURLToPath(import.meta.url));
const [upstream, output] = process.argv.slice(2);
const root = join(upstream, "apps/extension/src/ui");
const source = await readFile(join(root, "apps/dashboard/layout/DashboardAccountsSidebar.tsx"), "utf8");

function between(text, start, end) {
  const pos = text.indexOf(start);
  const stop = end === null ? text.length : text.indexOf(end, pos + start.length);
  if (pos < 0 || stop <= pos) throw new Error("Pinned dashboard component is missing.");
  return text.slice(pos, stop);
}

function change(text, original, replacement) {
  if (text.split(original).length !== 2) throw new Error("Pinned dashboard component changed.");
  return text.replace(original, replacement);
}

const tree = between(source, "const TreeAccounts:", "const AccountOption =");
let button = between(source, "const SidebarButtonBase:", null);
// Silt opts into accessible selected-state announcements and full receiving addresses.
button = change(button, "  logo: ReactNode", "  title: string\n  logo: ReactNode");
button = change(button, "({ logo, label, fiat, right, isSelected, onClick })",
                         "({ title, logo, label, fiat, right, isSelected, onClick })");
button = change(button, '      type="button"', '      type="button"\n      title={title}\n      aria-pressed={isSelected}');
button = change(button, "        \"flex h-28", "        \"account-option flex h-28");
const adapter = await readFile(join(here, "rows.tsx"), "utf8");
const contents = change(adapter, "/* PINNED_DASHBOARD_COMPONENTS */", tree + button);
await build({
  stdin: {contents, loader:"tsx", resolveDir:here, sourcefile:"SiltDashboardAccounts.tsx"},
  tsconfigRaw:{compilerOptions:{}}, bundle:true, format:"esm", platform:"browser", target:"chrome120", jsx:"automatic",
  minify:true, legalComments:"none", define:{"process.env.NODE_ENV":'"production"'},
  alias:{"silt-shorten-address":resolve(root, "util/shortenAddress.ts")},
  outfile:join(output, "account-rows.js"),
  banner:{js:"/*! Talisman Wallet v3.7.1 and Silt contributors — GPL-3.0-or-later. React, React DOM and Scheduler — MIT. See NOTICE, LICENSE and React-LICENSES.txt. */"},
});
const notices = [];
for (const name of ["react","react-dom","scheduler"]) {
  notices.push(name+"\n"+await readFile(join(here,"node_modules",name,"LICENSE"),"utf8"));
}
await writeFile(join(output, "React-LICENSES.txt"), notices.join("\n"));
