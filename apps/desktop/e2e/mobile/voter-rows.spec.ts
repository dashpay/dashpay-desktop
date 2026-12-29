import { test } from "./base";
import { LANGS, NO_SERVICE_LABELS, openPane, rowsAsWithoutTheRules, votersFit, type Pane } from "../voterRows";

// On a phone: a voting row's 64-character node name and its IPv6 service in a proposal's and a contested username's
// sheet (voterRows.ts), in every language, at the narrowest width and the largest text.

for (const pane of ["proposal", "name"] as Pane[])
  for (const lang of LANGS)
    for (const [width, height, scale] of [[360, 640, 1], [360, 640, 1.3], [390, 844, 1]] as const)
      test(`${pane} pane: a 64-character node name with an IPv6 service, ${width} × ${height}${scale === 1 ? "" : ` ×${scale}`}, ${lang}`, async ({ page }, info) => {
        await page.setViewportSize({ width, height });
        const where = { page, phone: true, lang, extra: `&device=${info.project.name.startsWith("android") ? "android" : "ios"}${scale === 1 ? "" : `&textScale=${scale}`}` };
        await openPane(where, pane);
        await votersFit(where, pane);
      });

// Rows without a service: box for box as without this change's rules, taken out of the page's style sheets in the same run.
for (const pane of ["proposal", "name"] as Pane[])
  for (const label of NO_SERVICE_LABELS)
    for (const [width, height, scale] of [[360, 640, 1.3], [390, 844, 1]] as const)
      test(`${pane} pane: rows without a service${label ? `, labelled "${label}"` : ""}, box for box as without the voting-row rules, ${width} × ${height}${scale === 1 ? "" : ` ×${scale}`}`, async ({ page }, info) => {
        await page.setViewportSize({ width, height });
        const where = { page, phone: true, lang: "en", extra: `&device=${info.project.name.startsWith("android") ? "android" : "ios"}${scale === 1 ? "" : `&textScale=${scale}`}` };
        await openPane(where, pane, label ? { label, service: null } : null);
        await rowsAsWithoutTheRules(where, pane);
      });
