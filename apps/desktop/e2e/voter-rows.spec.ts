import { test } from "@playwright/test";
import { LANGS, NO_SERVICE_LABELS, openPane, rowsAsWithoutTheRules, shortRowsUnwrapped, votersFit, votersFitAroundFlip, type Pane } from "./voterRows";

// In a window: a voting row's 64-character node name and its IPv6 service in a proposal's and a contested
// username's "Your masternodes" (voterRows.ts), in every language; the widths around where a row's status takes its
// own line; and the fixture's short names, whose rows never wrap.

const SIZES = [[920, 600], [1024, 768], [1280, 820]] as const;

for (const pane of ["proposal", "name"] as Pane[]) {
  for (const lang of LANGS)
    for (const [width, height] of SIZES)
      test(`${pane} pane: a 64-character node name with an IPv6 service, in a ${width} × ${height} window, ${lang}`, async ({ page }) => {
        await page.setViewportSize({ width, height });
        await openPane({ page, phone: false, lang }, pane);
        await votersFit({ page, phone: false, lang }, pane);
      });
  for (const lang of ["en", "ar"])
    test(`${pane} pane: a 64-character node name with an IPv6 service, one pixel either side of where the status takes its own line, ${lang}`, async ({ page }) => {
      await page.setViewportSize({ width: 1280, height: 820 });
      await openPane({ page, phone: false, lang }, pane);
      await votersFitAroundFlip({ page, phone: false, lang }, pane);
    });
  for (const [width, height] of SIZES)
    test(`${pane} pane: the fixture's short names keep every status on the name's line, in a ${width} × ${height} window`, async ({ page }) => {
      await page.setViewportSize({ width, height });
      await openPane({ page, phone: false, lang: "en" }, pane, null);
      await shortRowsUnwrapped({ page, phone: false, lang: "en" }, pane);
    });
}

// Rows without a service (NO_SERVICE_LABELS): box for box as without this change's rules (taken out of the page's style
// sheets in the same run), at the narrowest window and two wider ones.
for (const pane of ["proposal", "name"] as Pane[])
  for (const label of NO_SERVICE_LABELS)
    for (const [width, height] of SIZES)
      test(`${pane} pane: rows without a service${label ? `, labelled "${label}"` : ""}, box for box as without the voting-row rules, in a ${width} × ${height} window`, async ({ page }) => {
        await page.setViewportSize({ width, height });
        await openPane({ page, phone: false, lang: "en" }, pane, label ? { label, service: null } : null);
        await rowsAsWithoutTheRules({ page, phone: false, lang: "en" }, pane);
      });
