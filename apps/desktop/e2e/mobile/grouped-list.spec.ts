import { test } from "./base";
import { expectGroupedRows, groupedRows } from "./listGeometry";
import { fromMore, openPhone, settle, tab } from "./phone";

// One grouped-list row everywhere (audit C pattern 1, D's working grid): More's hub and lists and
// every Settings page measure the same.

const osOf = (project: string) => (project.startsWith("android") ? "android" : "ios");

const PAGES = ["settings-general", "settings-security", "settings-wallets", "settings-coinjoin", "settings-backups", "settings-advanced", "settings-about"];

test("More's hub and its Settings list: one row", async ({ page }, info) => {
  await openPhone(page, "fiat", "light", "", osOf(info.project.name));
  await tab(page, "more");
  await page.getByTestId("page-more").waitFor();
  await settle(page);
  expectGroupedRows(await groupedRows(page.getByTestId("page-more")));
  await page.getByTestId("more-settings").tap();
  await settle(page);
  expectGroupedRows(await groupedRows(page.locator("body")));
});

for (const id of PAGES)
  test(`Settings ▸ ${id.slice(9)}: every row is the one grouped-list row`, async ({ page }, info) => {
    await openPhone(page, "fiat", "light", "", osOf(info.project.name));
    await fromMore(page, id);
    await page.getByTestId("page-settings").waitFor();
    await settle(page);
    expectGroupedRows(await groupedRows(page.getByTestId("page-settings")));
  });

test("right to left: the same row, mirrored", async ({ page }, info) => {
  await openPhone(page, "fiat", "light", "&lang=ar", osOf(info.project.name));
  await fromMore(page, "settings-general");
  await page.getByTestId("page-settings").waitFor();
  await settle(page);
  expectGroupedRows(await groupedRows(page.getByTestId("page-settings")));
});

// The narrowest phone (360 wide) at the largest text size the layout follows: a short value stays
// whole (the title wraps beside it), a long one is cut only at its 55%, and nothing overlaps.
const TIGHT = "&textScale=1.5";
test("at 360 wide and the largest text size: More's hub and its Settings list", async ({ page }, info) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "fiat", "light", TIGHT, osOf(info.project.name));
  await tab(page, "more");
  await page.getByTestId("page-more").waitFor();
  await settle(page);
  expectGroupedRows(await groupedRows(page.getByTestId("page-more")));
  await page.getByTestId("more-settings").tap();
  await settle(page);
  expectGroupedRows(await groupedRows(page.locator("body")));
});

for (const id of PAGES)
  test(`at 360 wide and the largest text size: Settings ▸ ${id.slice(9)}`, async ({ page }, info) => {
    await page.setViewportSize({ width: 360, height: 740 });
    await openPhone(page, "fiat", "light", TIGHT, osOf(info.project.name));
    await fromMore(page, id);
    await page.getByTestId("page-settings").waitFor();
    await settle(page);
    expectGroupedRows(await groupedRows(page.getByTestId("page-settings")));
  });
