#!/usr/bin/env node
// `pnpm lint`: oxlint with .oxlintrc.json. Fails on a finding that scripts/lint-known.txt does not list.
//
// An entry there is `file | rule | what it says`, without a line number, so an edit elsewhere in the file does not move
// it. The same finding twice in one file is two lines. An entry whose finding is gone is only named.
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const KNOWN = "scripts/lint-known.txt";

const run = spawnSync(process.execPath, [resolve(root, "node_modules/oxlint/bin/oxlint"), "--format=json", "."], { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
let report;
try {
  report = JSON.parse(run.stdout);
} catch {
  console.error(`oxlint gave no report:\n${run.error ?? ""}${run.stdout ?? ""}${run.stderr ?? ""}`);
  process.exit(1);
}
if (!report.number_of_files || !Array.isArray(report.diagnostics)) {
  console.error("oxlint read no file");
  process.exit(1);
}

const left = new Map();
for (const line of readFileSync(resolve(root, KNOWN), "utf8").split("\n"))
  if (line.trim() && !line.startsWith("#")) left.set(line.trim(), (left.get(line.trim()) ?? 0) + 1);

/** What a finding says, its first sentence. oxlint names several dependencies in no fixed order: by name here. */
function said(message) {
  const first = message.split(". ")[0].replaceAll("\n", " ");
  const at = first.indexOf("missing dependencies: ");
  return at < 0 ? first : first.slice(0, at) + "missing dependencies: " + [...first.slice(at).matchAll(/'[^']+'/g)].map(([name]) => name).sort().join(", ");
}

const fresh = [];
for (const d of report.diagnostics) {
  const entry = [d.filename.replaceAll("\\", "/"), d.code ?? "error", said(d.message)].join(" | ");
  const n = left.get(entry) ?? 0;
  if (n > 0) left.set(entry, n - 1);
  else fresh.push({ entry, at: `${d.filename}:${d.labels?.[0]?.span.line ?? 1}`, help: d.help ?? "", url: d.url ?? "" });
}

for (const [entry, n] of left) if (n > 0) console.log(`no longer found${n > 1 ? ` (${n} times)` : ""}, take it out of ${KNOWN}: ${entry}`);
for (const { entry, at, help, url } of fresh) console.error(`\n${at}\n  ${entry}\n  ${help} ${url}`);
if (fresh.length > 0) {
  console.error(`\n${fresh.length} new: fix it, or if the code is right as it is, add the line above with the " | " to apps/desktop/${KNOWN} under the reason that holds for it.`);
  process.exit(1);
}
console.log(`oxlint: ${report.number_of_files} files, nothing new (${report.diagnostics.length} known).`);
