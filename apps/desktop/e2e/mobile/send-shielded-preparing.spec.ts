import { expect, test, type Page } from "./base";
import { IDENTITY } from "../../src/fixture/dashpay";
import { PAYEE } from "../wallet";
import { openPhone } from "./phone";

// A phone's Send while the app still prepares this wallet's Shielded account: the amount and From are there for a
// username, the row says what it waits for, and the Dash wallet can be chosen.
const MALLORY = `dashpay://user?id=${IDENTITY.mallory}&username=mallory`;
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const account = (page: Page, account: "binding" | "bound") =>
  page.evaluate((account) => {
    const f = window.__dwFixture!;
    const s = f.world.pending.shielded!;
    s.account = account;
    s.ready = account === "bound";
    f.emit({ kind: "platform", network: "testnet", walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
  }, account);
const keys = async (page: Page, text: string) => {
  for (const key of text) await page.getByTestId(`amount-key-${key === "." ? "point" : key}`).tap();
};

for (const how of ["it goes on by itself", "the Dash wallet is chosen"] as const)
  test(`a username entered while Shielded is prepared: ${how}, with every digit`, async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
    await account(page, "binding");
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").fill(MALLORY);
    await expect(page.getByTestId("pay-payee-name")).toHaveText("Mallory");
    await expect(page.getByTestId("pay-scan")).toHaveText("Syncing Shielded…");
    await keys(page, "0.0");
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    if (how === "it goes on by itself") {
      await account(page, "bound");
      await keys(page, "125");
      await expect(page.getByTestId("pay-recipient-note")).toContainText("privately in Shielded");
    } else {
      await keys(page, "125");
      await page.getByTestId("compact-title").tap();
      await page.getByTestId("pay-from-fold").tap();
      await page.getByTestId("pay-from-core").tap();
      await expect(page.getByTestId("pay-recipient-note")).toContainText("at a public Dash address");
    }
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.0125");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

for (const how of ["the answer comes", "the Dash wallet is chosen"] as const)
  test(`no answer about Shielded yet: a username is paid at no address until ${how}, with every digit`, async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", "&hold=shielded_status", os(info.project.name));
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").fill(MALLORY);
    await expect(page.getByTestId("pay-payee-name")).toHaveText("Mallory");
    await keys(page, "0.0");
    await page.waitForTimeout(4_000);
    await expect(page.getByTestId("pay-scan")).toHaveText("Syncing Shielded…");
    await expect(page.getByTestId("pay-recipient-note")).toHaveCount(0);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    if (how === "the answer comes") {
      await page.evaluate(() => window.__dwFixture!.release("shielded_status"));
      await keys(page, "125");
      await expect(page.getByTestId("pay-recipient-note")).toContainText("privately in Shielded");
    } else {
      await keys(page, "125");
      await page.getByTestId("compact-title").tap();
      await page.getByTestId("pay-from-fold").tap();
      await page.getByTestId("pay-from-core").tap();
      await expect(page.getByTestId("pay-recipient-note")).toContainText("at a public Dash address");
    }
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.0125");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

test("no answer about Shielded yet: an address is paid from the Dash wallet", async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", "&hold=shielded_status", os(info.project.name));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(PAYEE);
  await keys(page, "0.0125");
  await expect(page.getByTestId("pay-continue")).toBeEnabled({ timeout: 8_000 });
  await expect(page.getByTestId("pay-amount")).toHaveValue("0.0125");
});
