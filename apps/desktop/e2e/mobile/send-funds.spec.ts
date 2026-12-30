import { expect, test, type Page } from "./base";
import { dashWalletHolds, made } from "../sendFunds";
import { IDENTITY } from "../../src/fixture/dashpay";
import { seedEarlier } from "../earlierPayment";
import { authorize } from "../helpers";
import { horizontalOverflow, openPhone, settle } from "./phone";

// A phone's Send with no balance picked: From reads "Any balance", Shielded pays where it can, and a balance picked
// that is too small says so, with the way back to any balance under Options, where it moves nothing.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

async function open(page: Page, project: string, amount: string, duffs: number) {
  await openPhone(page, "funded", "light", "", os(project));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, duffs);
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  for (const k of amount) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
}

test("nothing picked: Shielded pays, whatever the Dash wallet holds", async ({ page }, info) => {
  await open(page, info.project.name, "0.5", 200_000_000);
  await expect(page.getByTestId("pay-from-fold")).toContainText("Any balance");
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).tap();
  await expect(page.getByTestId("pay-route-confirm-from")).toHaveText("Shielded balance");
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect.poll(() => made(page, ["unshield_to_core", "send_route_start", "draft_broadcast"])).toEqual(["send_route_start"]);
});

for (const balance of ["core", "shielded"] as const)
  test(`a balance picked before the recipient waits for a two-step payment to them: ${balance}`, async ({ page }, info) => {
    await openPhone(page, "two-step-moving", "light", "", os(info.project.name));
    await page.getByTestId("hero").waitFor();
    await page.getByTestId("shortcut-send").tap();
    const from = page.getByTestId("pay-from-fold");
    const take = async (source: string) => {
      await from.tap();
      await page.getByTestId(`pay-from-${source}`).tap();
      await expect(page.getByTestId("pay-from-fold-sheet")).toHaveCount(0);
    };
    await take(balance);
    await page.getByTestId("pay-address").fill(ADDRESS);
    await expect(page.getByTestId("amount-keypad")).toBeVisible();
    for (const k of ["0", "point", "5"]) await page.getByTestId(`amount-key-${k}`).tap();
    await expect(from).toContainText(balance === "core" ? "Dash wallet" : "Shielded balance");
    await expect(page.getByText("Another payment is pending. Wait for it to finish or cancel it first.")).toBeVisible();
    await page.waitForTimeout(700);
    await expect(page.getByTestId("pay-continue")).toBeDisabled();
    if (balance === "core") await take("shielded");
    await take("core");
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });

test("an earlier payment that arrived after all is told first, and the next one goes to their Dash address", async ({ page }, info) => {
  await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
  await page.getByTestId("hero").waitFor();
  await dashWalletHolds(page, 500_000_000);
  await seedEarlier(page, { used: true, said: { arrived: false, at: 1 }, look: "arrived" });
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill(`dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
  await expect(page.getByTestId("pay-recipient-note")).toContainText("privately in Shielded");
  if (!(await page.getByTestId("amount-keypad").isVisible())) await page.getByTestId("pay-amount").tap();
  for (const k of ["1", "point", "5"]) await page.getByTestId(`amount-key-${k}`).tap();
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).tap();
  await authorize(page, page.getByTestId("pay-route-go"));
  await expect(page.getByTestId("pay-route-refused")).toContainText("arrived");
  await settle(page);
  await page.getByTestId("pay-route-review-again").tap();
  await expect(page.getByTestId("pay-recipient-note")).toContainText("at a public Dash address");
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.untold)).toEqual([]);
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).tap();
  await expect(page.getByTestId("pay-confirm-from-core")).toContainText("Dash wallet");
});

test("both pay: the review names each with its part, on lines of their own", async ({ page }, info) => {
  await open(page, info.project.name, "2", 100_000_000);
  await page.getByTestId("pay-continue").and(page.locator(":enabled")).tap();
  const [shielded, core] = [page.getByTestId("pay-confirm-from-shielded"), page.getByTestId("pay-confirm-from-core")];
  await expect(shielded).toContainText(/Shielded balance.*\d/);
  await expect(core).toContainText(/Dash wallet.*\d/);
  await settle(page);
  expect((await core.boundingBox())!.y).toBeGreaterThan((await shielded.boundingBox())!.y);
  expect(await horizontalOverflow(page)).toEqual([]);
});

test("a picked balance that is too small moves nothing on the form, and Use any balance goes back", async ({ page }, info) => {
  await open(page, info.project.name, "2", 100_000_000);
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-core").tap();
  await expect(page.getByTestId("pay-from-fold-sheet")).toHaveCount(0);
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-from-use-any")).toBeVisible();
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
  await settle(page);
  const tops = async () => [(await page.getByTestId("pay-from-fold").boundingBox())!.y, (await page.getByTestId("pay-options-fold").boundingBox())!.y];
  const before = await tops();
  await page.getByTestId("pay-from-use-any").tap();
  await expect(page.getByTestId("pay-from-fold")).toContainText("Any balance");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await settle(page);
  expect(await tops()).toEqual(before);
});

test("who pays is written whole in From's row, in the longest languages too", async ({ page }, info) => {
  await page.setViewportSize({ width: 360, height: 740 });
  for (const lang of ["en", "de", "fr", "ru", "uk"]) {
    await openPhone(page, "funded", "light", `&textScale=1.3&lang=${lang}`, os(info.project.name));
    await page.getByTestId("hero").waitFor();
    await dashWalletHolds(page, 100_000_000);
    await page.getByTestId("shortcut-send").tap();
    await page.getByTestId("pay-address").fill(ADDRESS);
    await expect(page.getByTestId("amount-keypad")).toBeVisible();
    await page.getByTestId("amount-key-2").tap();
    const names = page.getByTestId("pay-from-value").locator(".pay-from-value-detail");
    await expect(names).toContainText("+");
    expect(await names.evaluate((e) => e.scrollWidth <= e.clientWidth + 1 && e.scrollHeight <= e.clientHeight + 1), lang).toBe(true);
    expect(await horizontalOverflow(page), lang).toEqual([]);
  }
});
