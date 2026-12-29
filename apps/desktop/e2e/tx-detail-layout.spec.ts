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
    row.address = row.address ?? f.world.wallets[0].rows.find((r) => r.address)?.address ?? "yTestAddressForLayoutChecks";
    row.fee = 0;
    f.relaunch();
    return row.txid;
  });

  const openDetails = async () => {
    await page.getByTestId("lock-field").fill(FIXTURE_PASSPHRASE);
    await page.keyboard.press("Enter");
    await page.getByTestId("sidebar-activity").click();
    await page.getByTestId("tx-list").waitFor();
    await page.locator(`button.tx-row[data-txid="${txid}"]`).click();
    await page.getByTestId("tx-detail-facts").waitFor();
    await page.getByTestId("tx-detail-technical").click();
    await page.getByTestId("tx-detail-inputs").waitFor();
    await page.evaluate(() => document.getAnimations().forEach((a) => a.finish()));
  };

  const inspect = async () => page.evaluate(() => {
    const overlap = (a: DOMRect, b: DOMRect) => a.left < b.right - 0.5 && a.right > b.left + 0.5 && a.top < b.bottom - 0.5 && a.bottom > b.top + 0.5;
    const found: string[] = [];
    for (const row of document.querySelectorAll<HTMLElement>(".io-row")) {
      const cells = [...row.children] as HTMLElement[];
      const ref = cells[0]?.getBoundingClientRect();
      const address = cells[1]?.getBoundingClientRect();
      const amountElement = cells[2]?.matches(".amount") ? cells[2] : undefined;
      const amount = amountElement?.getBoundingClientRect();
      if (!ref) found.push("reference is missing");
      if (!address) found.push("address cell is missing");
      if (!amount) found.push("amount is missing");
      if (ref && address && ref.bottom > address.top + 0.5) found.push("reference is not above address");
      if (ref && amount && ref.bottom > amount.top + 0.5) found.push("reference is not above amount");
      if (address && amount && overlap(address, amount)) found.push("address overlaps amount");
      if (amount && amountElement!.getClientRects().length !== 1) found.push("amount wraps");
      if (amount && amount.right > row.getBoundingClientRect().right + 0.5) found.push("amount exceeds row");
      for (const value of row.querySelectorAll<HTMLElement>(".copy-value")) {
        const button = value.querySelector<HTMLElement>(".copy-button")?.getBoundingClientRect();
        const content = value.querySelector<HTMLElement>(".identifier")?.getBoundingClientRect();
        if (button && content && overlap(button, content)) found.push("copy button overlaps its value");
        if (button && content && button.left < content.right - 0.5) found.push("copy button is before its value");
        if (amount && content && overlap(content, amount)) found.push("address or reference overlaps amount");
        if (amount && button && overlap(button, amount)) found.push("copy button overlaps amount");
      }
      const marker = row.querySelector<HTMLElement>(".io-marker")?.getBoundingClientRect();
      if (amount && marker && overlap(marker, amount)) found.push("marker overlaps amount");
    }
    return found;
  });

  await openDetails();
  await expect(page.getByTestId("tx-detail-technical-sheet")).toContainText("12 345.12345678");

  for (const language of ["en", "de", "ru"]) {
    await page.evaluate((l) => window.__dwFixture!.setLanguage(l), language);
    await expect(page.locator("html")).toHaveAttribute("lang", language);
    expect(await inspect()).toEqual([]);
  }

  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const row = f.world.wallets[0].rows.find((r) => r.amount < 0)!;
    row.address = null;
    f.relaunch();
  });
  await expect(page.getByTestId("lock-field")).toBeVisible();
  await openDetails();
  expect(await inspect()).toEqual([]);
});
