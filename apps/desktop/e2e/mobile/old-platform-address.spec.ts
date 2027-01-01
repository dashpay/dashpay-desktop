import { expect, test } from "./base";
import { endOldAddresses, savePlatformRequest } from "../helpers";
import { openPhone } from "./phone";

// From protocol version 16 Dash Platform pays no address of the old types (#3282), on the phone.

const shots = process.env.DW_ROUTE_SHOTS;

for (const theme of ["light", "dark"] as const) {
  const shot = (page: import("@playwright/test").Page, project: string, state: string) => (shots && project === "iphone-webkit" ? page.screenshot({ path: `${shots}/old-address-phone-${state}-${theme}.png` }) : undefined);

  test(`someone's old address is refused as it is entered (${theme})`, async ({ page }, info) => {
    await openPhone(page, "platform-old-addresses", theme);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-address").fill("tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h");
    await expect(page.getByTestId("pay-problem")).toHaveText("This Platform address is too old to receive. Ask for a new one.");
    await expect(page.getByTestId("pay-problem")).toBeInViewport();
    await shot(page, info.project.name, "send");
  });

  test(`a held payment can't be cancelled any more (${theme})`, async ({ page }, info) => {
    await openPhone(page, "platform-payout-failed-may-land", theme);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "activity" }));
    await endOldAddresses(page);
    await page.locator('button[data-txid="platform:contactPayment:cp-held:mayland"]').tap();
    await page.getByTestId("source-detail-cancel").tap();
    await expect(page.getByTestId("platform-cancel-quote-error")).toHaveText("This can't be cancelled any more. You can move the same funds to your Dash wallet instead.");
    await expect(page.getByTestId("source-detail-move-to-core")).toBeInViewport();
    await shot(page, info.project.name, "cancel");
    await page.getByTestId("source-detail-move-to-core").tap();
    await page.getByTestId("transfer-continue").tap();
    await expect(page.getByTestId("platform-move-exit-send")).toHaveAttribute("data-exit", "payment");
    await expect(page.getByTestId("platform-move-go")).toBeInViewport();
    await expect(page.getByTestId("platform-move-go")).toBeEnabled();
    await shot(page, info.project.name, "move-beside");
  });

  test(`a saved request on Platform can't be paid any more, and keeps Remove (${theme})`, async ({ page }, info) => {
    await openPhone(page, "funded", theme);
    await savePlatformRequest(page);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "receive" }));
    await page.locator('[data-testid^="request-show-"]').first().tap();
    const sheet = page.getByTestId("request-sheet");
    await expect(sheet.getByTestId("request-qr")).toBeVisible();
    await shot(page, info.project.name, "request-before");
    await endOldAddresses(page, true);
    await expect(sheet.getByTestId("request-ended")).toHaveText("This request can't be paid any more. Its Platform address is too old to receive.");
    for (const gone of ["request-qr", "request-copy-address", "request-share", "request-copy-link", "request-uri", "request-address"]) await expect(sheet.getByTestId(gone)).toHaveCount(0);
    await expect(sheet.getByTestId("request-ask")).toContainText("0.25");
    await expect(sheet.getByTestId("request-date")).toBeVisible();
    await shot(page, info.project.name, "request");
    await sheet.locator('[data-testid^="request-remove-"]').tap();
    await expect(sheet).toHaveCount(0);
    await expect(page.locator('[data-testid^="request-show-"]')).toHaveCount(0);
  });
}
