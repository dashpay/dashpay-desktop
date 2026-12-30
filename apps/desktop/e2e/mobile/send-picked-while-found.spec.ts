import { expect, test } from "./base";
import { IDENTITY } from "../../src/fixture/dashpay";
import { PAYEE } from "../wallet";
import { openPhone } from "./phone";

// On a phone too, a balance picked while the username in the field is still being found is picked for them.
const MALLORY = `dashpay://user?id=${IDENTITY.mallory}&username=mallory`;
type Holding = { __find: () => void };
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

for (const reads of ["answer", "wait", "fail"] as const)
  test(`the Dash wallet picked while a username is found pays their Dash address, and goes with them: other reads ${reads}`, async ({ page }, info) => {
    await openPhone(page, "dashpay-registered", "light", reads === "wait" ? "&hold=shielded_status" : "", os(info.project.name));
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.evaluate((fails) => {
      const f = window.__dwFixture!;
      if (fails) f.fail("earlier_payments", "feature");
      (window as unknown as Holding).__find = f.hold("dashpay_verify_scanned", undefined, true);
    }, reads === "fail");
    await page.getByTestId("pay-address").fill(MALLORY);
    await page.getByTestId("compact-title").tap();
    await page.getByTestId("pay-from-fold").tap();
    await page.getByTestId("pay-from-core").tap();
    await page.evaluate(() => (window as unknown as Holding).__find());
    await expect(page.getByTestId("pay-recipient-note")).toContainText("at a public Dash address");
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
    if (reads === "wait") return;
    await page.getByTestId("pay-recipient-clear").tap();
    await page.getByTestId("pay-address").fill(PAYEE);
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "auto");
  });
