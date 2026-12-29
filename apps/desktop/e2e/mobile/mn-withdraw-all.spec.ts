import { expect, test, type Page } from "./base";
import { CLUB, DEPOT, EVONODE_KEY_FILE, GUILD } from "../../src/fixture/masternodes";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { fromMore, horizontalOverflow, openPhone, settle } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";

// Import keys and Withdraw all rewards on a phone: nothing wider than the screen at any step, and on a
// PIN wallet one PIN approves every evonode's withdrawal.

const shots = process.env.DW_ROUTE_SHOTS;

async function masternodes(page: Page, scenario: string, extra = "") {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, scenario, "light", extra);
  await fromMore(page, "masternodes");
  await page.getByTestId("page-masternodes").waitFor();
}

async function step(page: Page, name: string) {
  await settle(page);
  expect(await horizontalOverflow(page), name).toEqual([]);
  if (shots && test.info().project.name === "android-chromium") await page.screenshot({ path: `${shots}/phone-${name}.png`, animations: "disabled" });
}

const calls = (page: Page, name: string) => page.evaluate((command) => window.__dwFixture!.calls.filter((call) => call === command).length, name);

test("keys are imported and every evonode's rewards withdrawn with one PIN", async ({ page }) => {
  await masternodes(page, "mn-evonodes", "&unlock=pin-nobio");
  await page.getByTestId("mn-page-more").tap();
  await page.getByTestId("mn-page-more-import").tap();
  const sheet = page.getByTestId("mn-import-keys-sheet");
  await sheet.getByTestId("mn-import-keys-input").fill(EVONODE_KEY_FILE);
  await step(page, "import");
  await sheet.getByTestId("mn-import-keys-submit").tap();
  await expect(sheet.getByTestId("mn-import-result")).toHaveText("Keys added for 3 masternodes.");
  await step(page, "imported");
  await sheet.getByTestId("mn-import-withdraw").tap();

  const all = page.getByTestId("mn-withdraw-all");
  await expect(all.getByTestId("mn-withdraw-all-total")).toContainText("3 evonodes");
  await step(page, "choose");
  await all.getByTestId("mn-withdraw-all-to-wallet").tap();
  await step(page, "to-wallet");
  await all.getByTestId("mn-withdraw-all-next").tap();
  await expect(all.getByTestId("mn-withdraw-all-review")).toContainText("2.275");
  await step(page, "review");
  await all.getByTestId("mn-withdraw-all-send").tap();
  await page.getByTestId("mn-withdraw-all-pin-step").waitFor();
  await settle(page);
  // The step says what the one PIN approves: the whole amount, from how many evonodes.
  const says = await page.getByTestId("mn-withdraw-all-pin-summary").evaluate((p) => p.textContent ?? "");
  expect(says).toContain("Withdraw 2.275");
  expect(says).toContain("from 3 evonodes");
  await step(page, "pin");
  expect(await calls(page, "authorize_set")).toBe(0);
  await enterPin(page, "mn-withdraw-all-pin", PIN);
  await expect(all.getByTestId("mn-withdraw-all-progress")).toHaveText("3 of 3 withdrawals sent.", { timeout: 15_000 });
  await step(page, "sent");
  expect(await calls(page, "authorize_set")).toBe(1);
  expect(await calls(page, "authorize")).toBe(0);
  const records = await page.evaluate(() => window.__dwFixture!.world.masternodes.withdrawals.map((record) => [record.proTxHash, record.key]));
  expect(records).toEqual([[CLUB, "payout"], [DEPOT, "payout"], [GUILD, "owner"]]);
});

test("an empty My masternodes offers both ways in, side by side or stacked, never cut", async ({ page }) => {
  await masternodes(page, "mn-empty");
  await expect(page.getByTestId("mn-empty-import")).toBeVisible();
  await step(page, "empty");
  for (const id of ["mn-empty-track", "mn-empty-import"]) {
    const box = (await page.getByTestId(id).boundingBox())!;
    expect(box.x, id).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width, id).toBeLessThanOrEqual(page.viewportSize()!.width);
  }
});
