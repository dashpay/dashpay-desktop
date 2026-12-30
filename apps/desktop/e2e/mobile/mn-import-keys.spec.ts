import { expect, test } from "./base";
import { SHIPPED_LOCALES } from "../../src/i18n/locales";
import { copyOutside, drawnRows, KEY_BOX } from "../keyBox";
import { fromMore, openPhone, settle } from "./phone";

// Import keys' masked box on a phone (#3136): a line per key, and how many keys it holds.

test.use({ trace: "off" });

test("Enter and a paste give each key its line, and the keys are counted", async ({ page }) => {
  await openPhone(page, "mn-evonodes");
  await fromMore(page, "masternodes");
  await page.getByTestId("mn-page-more").waitFor();
  await copyOutside(page, "k2\r\n\r\nk3\r\nk4\r\n");
  await page.getByTestId("mn-page-more").tap();
  await page.getByTestId("mn-page-more-import").tap();
  const box = page.getByTestId(KEY_BOX);
  await box.tap();
  await page.keyboard.type("k1");
  await page.keyboard.press("Enter");
  await page.keyboard.press("ControlOrMeta+V");
  await expect(box).toHaveValue("k1\nk2\n\nk3\nk4\n");
  expect(await drawnRows(page)).toBe(6);
  await expect(page.getByTestId("mn-import-keys-count")).toHaveText("4 keys");
  // A phone's keyboard neither corrects nor capitalizes what is typed.
  for (const [name, value] of [["autocorrect", "off"], ["autocapitalize", "off"], ["autocomplete", "off"], ["spellcheck", "false"]]) await expect(box).toHaveAttribute(name, value);
});

for (const tag of ["en", ...SHIPPED_LOCALES.map((l) => l.tag)])
  test(`the count fits beside the label on the narrowest phone, in ${tag}`, async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 640 });
    await openPhone(page, "mn-evonodes", "light", `&lang=${tag}&textScale=1.3`);
    await fromMore(page, "masternodes");
    await page.getByTestId("mn-page-more").tap();
    await page.getByTestId("mn-page-more-import").tap();
    const box = page.getByTestId(KEY_BOX);
    const before = (await box.boundingBox())!;
    await box.fill(Array.from({ length: 500 }, (_, i) => `k${i}`).join("\n"));
    const count = page.getByTestId("mn-import-keys-count");
    await expect(count).toContainText(/500|٥٠٠/);
    await settle(page);
    expect(await page.getByTestId("mn-import-keys-sheet").locator(".sheet-body").evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
    const [label, said, field] = [(await page.locator(`label[for="${await box.getAttribute("id")}"]`).boundingBox())!, (await count.boundingBox())!, (await box.boundingBox())!];
    const [first, last] = label.x < said.x ? [label, said] : [said, label];
    expect(first.x + first.width).toBeLessThanOrEqual(last.x);
    expect(first.x).toBeGreaterThanOrEqual(field.x - 1);
    expect(last.x + last.width).toBeLessThanOrEqual(field.x + field.width + 1);
    expect(field.width).toBe(before.width);
  });
