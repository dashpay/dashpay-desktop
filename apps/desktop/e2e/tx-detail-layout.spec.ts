import { expect, test } from "@playwright/test";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { fixtureUrl } from "./helpers";

test("transaction detail inputs and outputs keep their values in separate boxes", async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 820 });
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  const txid = await page.evaluate(() => {
    const f = window.__dwFixture!;
    const row = f.world.wallets[0].rows.find((r) => r.amount < 0)!;
    row.amount = -1_234_512_345_678;
    row.address = null;
    row.fee = 0;
    f.relaunch();
    return row.txid;
  });
  await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
  await page.keyboard.press("Enter");
  await page.getByTestId("sidebar-activity").click();
  await page.getByTestId("tx-list").waitFor();
  await page.locator(`button.tx-row[data-txid="${txid}"]`).click();
  await page.getByTestId("tx-detail-facts").waitFor();
  await page.getByTestId("tx-detail-technical").click();
  await page.getByTestId("tx-detail-inputs").waitFor();
  await expect(page.getByTestId("tx-detail-technical-sheet")).toContainText("12 345.12345678");

  const problems = async () => page.evaluate(() => {
    const overlap = (a: DOMRect, b: DOMRect) => a.left < b.right - 0.5 && a.right > b.left + 0.5 && a.top < b.bottom - 0.5 && a.bottom > b.top + 0.5;
    const found: string[] = [];
    for (const row of document.querySelectorAll<HTMLElement>(".io-row")) {
      const ref = row.querySelector<HTMLElement>(".io-ref")?.getBoundingClientRect();
      const address = row.querySelector<HTMLElement>(".io-address")?.getBoundingClientRect();
      const amount = row.querySelector<HTMLElement>(".amount")?.getBoundingClientRect();
      if (ref && address && overlap(ref, address)) found.push("reference overlaps address");
      if (ref && amount && overlap(ref, amount)) found.push("reference overlaps amount");
      if (address && amount && overlap(address, amount)) found.push("address overlaps amount");
      if (amount && row.querySelector<HTMLElement>(".amount")!.getClientRects().length !== 1) found.push("amount wraps");
      for (const value of row.querySelectorAll<HTMLElement>(".copy-value")) {
        const button = value.querySelector<HTMLElement>(".copy-button")?.getBoundingClientRect();
        const content = value.firstElementChild?.getBoundingClientRect();
        if (button && content && overlap(button, content)) found.push("copy button overlaps its value");
        if (button && content && button.left < content.right - 0.5) found.push("copy button is before its value");
      }
    }
    return found;
  });

  for (const language of ["en", "de", "ru"]) {
    await page.evaluate((l) => window.__dwFixture!.setLanguage(l), language);
    await expect(page.locator("html")).toHaveAttribute("lang", language);
    expect(await problems()).toEqual([]);
  }
});
