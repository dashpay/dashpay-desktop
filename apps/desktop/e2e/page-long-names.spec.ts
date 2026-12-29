import { test } from "@playwright/test";
import { CASES } from "./pageLongNames";

// In a window: a 63-character username, a 64-character wallet or node name and a long host stay inside the pages
// and the remaining sheets that name them (pageLongNames.ts); the pay sheets and the sheets of
// sheet-long-names.spec.ts have their own.

for (const lang of ["en", "ar"])
  for (const [width, height] of [[920, 600], [1280, 820]] as const)
    for (const [name, run] of Object.entries(CASES))
      test(`${name}, in a ${width} × ${height} window${lang === "ar" ? ", in Arabic" : ""}`, async ({ page }) => {
        test.setTimeout(120_000);
        await page.setViewportSize({ width, height });
        await run({ page, phone: false, lang });
      });
