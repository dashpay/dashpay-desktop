import { test } from "./base";
import { CASES, LISTED_CASES, PHONE_CASES } from "../pageLongNames";

// On a phone: a 63-character username, a 64-character wallet or node name and a long host stay inside the pages and
// the remaining sheets that name them (pageLongNames.ts), App Connect's "Sign in as" list and a choice list among them. The backups in
// the app are listed on a tablet too.

const os = (project: string) => (project.startsWith("android") ? "android" : "ios");

for (const lang of ["en", "ar"])
  for (const [width, height, scale] of [[360, 640, "1.3"], [390, 844, "1"]] as const)
    for (const [name, run] of Object.entries({ ...CASES, ...PHONE_CASES, ...LISTED_CASES }))
      test(`${name}, at ${width} × ${height}, text ${scale}${lang === "ar" ? ", in Arabic" : ""}`, async ({ page }, info) => {
        test.setTimeout(120_000);
        await page.setViewportSize({ width, height });
        const extra = `&device=${os(info.project.name)}${scale === "1" ? "" : `&textScale=${scale}`}`;
        await run({ page, phone: true, lang, extra });
      });

for (const lang of ["en", "ar"])
  for (const [width, height, scale] of [[744, 1133, "1.3"], [1180, 820, "1"]] as const)
    for (const [name, run] of Object.entries(LISTED_CASES))
      test(`${name}, on a ${width} × ${height} tablet, text ${scale}${lang === "ar" ? ", in Arabic" : ""}`, async ({ page }, info) => {
        test.setTimeout(120_000);
        await page.setViewportSize({ width, height });
        await run({ page, phone: false, tablet: true, lang, extra: `&unlock=passphrase&device=${os(info.project.name)}${scale === "1" ? "" : `&textScale=${scale}`}` });
      });
