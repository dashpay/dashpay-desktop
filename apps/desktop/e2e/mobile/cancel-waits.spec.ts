import { THEMES } from "../helpers";
import { expect, test } from "./base";
import { openActivity, openPhone, settle } from "./phone";

// A Cancel that waits until another payment is sent says so in place of what the sheet says of its payment: the
// sheet keeps its height, and its buttons their places (src/screens/pay/cancelWaits.ts).

const TXID = "5e".repeat(32);
const WAITS = "Waiting for another payment to finish sending.";

for (const theme of THEMES)
  test(`a Cancel that waits for another payment says so, and nothing in its sheet moves: ${theme}`, async ({ page }) => {
    await openPhone(page, "two-step-unknown", theme);
    await openActivity(page);
    await page.getByTestId("tx-list").locator(`[data-txid="${TXID}"]`).tap();
    const sheet = page.getByTestId("route-sheet");
    const text = sheet.getByTestId("route-sheet-text");
    await expect(text).toContainText("This payment may have been sent");
    await settle(page);
    const places = () => Promise.all(["route-sheet", "route-sheet-cancel", "route-sheet-finish"].map((id) => page.getByTestId(id).boundingBox()));
    const before = await places();
    await page.evaluate(() => void (window.__dwFixture!.world.sendRouteCancel = { ends: null }));
    await sheet.getByTestId("route-sheet-cancel").tap();
    await page.getByTestId("pay-route-cancel-yes").tap();
    await expect(text).toHaveText(WAITS);
    await settle(page);
    expect(await places()).toEqual(before);
    for (const id of ["route-sheet-cancel", "route-sheet-finish"]) await expect(sheet.getByTestId(id)).toBeDisabled();
    await page.evaluate(() => void (window.__dwFixture!.world.sendRouteCancel!.ends = "goes"));
    await expect(text).toContainText("Payment cancelled.");
  });
