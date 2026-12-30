import { expect, test, type Page } from "./base";
import { confirmSend, openPhone } from "./phone";
import { sendFromDash } from "../helpers";

// Send to a username while DashPay starts (the masternode list is still syncing): the recipient list says so
// once, quietly; the amount can be entered meanwhile; once DashPay is up the name resolves in place, and the
// payment completes with nothing typed again.

async function setStarting(page: Page, starting: boolean) {
  await page.evaluate((starting) => {
    type Startup = { startup: string };
    const f = window.__dwFixture! as unknown as { world: { dashpay: { status: unknown; startup: Startup; ready?: [unknown, Startup] }; launch: { network: { dirName: string } }; wallets: { summary: { walletId: string } }[] }; emit(e: unknown): void };
    const d = f.world.dashpay;
    if (starting) {
      d.ready = [d.status, d.startup];
      d.status = { kind: "startupIncomplete", startup: "starting" };
      d.startup = { ...d.startup, startup: "starting" };
    } else [d.status, d.startup] = d.ready!;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "startup" } });
  }, starting);
}

for (const theme of ["light", "dark"] as const)
  test(`a username typed while DashPay starts: one quiet state, the amount kept, paid once it resolves (${theme})`, async ({ page }) => {
    await openPhone(page, "dashpay-registered", theme);
    await setStarting(page, true);
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    const field = page.getByTestId("pay-address");
    const starting = page.getByTestId("pay-contact-starting");
    // A name no saved address matches still opens the list, which says DashPay is starting.
    await field.fill("mar");
    await expect(starting).toBeVisible();
    await field.fill("bo");
    await expect(starting).toBeVisible();
    await expect(starting).toHaveText("Starting DashPay…");
    await expect(starting.locator(".spinner")).toHaveCount(1);
    await expect(page.getByText("Starting DashPay…")).toHaveCount(1);
    // The amount goes in meanwhile: a tap outside the list closes it.
    await page.getByTestId("compact-title").tap();
    await expect(starting).toHaveCount(0);
    await sendFromDash(page);
    await page.getByTestId("pay-amount").tap();
    for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.1");
    // DashPay comes up: the name resolves in the list, with the text as typed.
    await setStarting(page, false);
    await field.tap();
    await expect(field).toHaveValue("bo");
    await expect(starting).toHaveCount(0);
    await page.getByRole("option", { name: /Bob Builder/ }).first().tap();
    await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.1");
    await page.getByTestId("pay-continue").tap();
    await confirmSend(page);
    await expect(page.getByTestId("pay-result-sent")).toBeVisible();
  });
