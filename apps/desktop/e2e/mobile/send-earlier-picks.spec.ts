import { expect, test, type Page } from "./base";
import { doesWhatIsKnown, KNOWN, known, MALLORY, type Known } from "../earlierPicks";
import { dashWalletHolds } from "../sendFunds";
import { openPhone } from "./phone";

// On a phone, a balance picked says where the Dash comes from, whenever it is picked. It never answers for an earlier
// payment.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
type Held = { __find: () => void };
const PICKED = ["once the form shows the username", "again, once it is selected", "while the username is looked up", "before anybody is entered"] as const;

async function pick(page: Page) {
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-core").tap();
  if (await page.getByTestId("pay-from-fold-sheet").isVisible()) await page.waitForTimeout(400);
  if (await page.getByTestId("pay-from-fold-sheet").isVisible()) await page.keyboard.press("Escape");
  await expect(page.getByTestId("pay-from-fold-sheet")).toHaveCount(0);
}

for (const what of Object.keys(KNOWN) as Known[])
  for (const when of PICKED)
    test(`the Dash wallet picked ${when}, and ${what}`, async ({ page }, info) => {
      await openPhone(page, "dashpay-registered", "light", "", os(info.project.name));
      await page.getByTestId("hero").waitFor();
      await dashWalletHolds(page, 500_000_000);
      await known(page, what);
      await page.getByTestId("shortcut-send").tap();
      if (when.startsWith("before")) await pick(page);
      if (when.startsWith("while")) await page.evaluate(() => void ((window as unknown as Held).__find = window.__dwFixture!.hold("dashpay_verify_scanned", undefined, true)));
      await page.getByTestId("pay-address").fill(MALLORY);
      if (when.startsWith("while")) {
        await pick(page);
        await page.evaluate(() => (window as unknown as Held).__find());
      } else if (!when.startsWith("before")) {
        await pick(page);
        if (when.startsWith("again")) await pick(page);
      }
      await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
      if (!(await page.getByTestId("amount-keypad").isVisible())) await page.getByTestId("pay-amount").tap();
      for (const k of ["0", "point", "5"]) await page.getByTestId(`amount-key-${k}`).tap();
      await doesWhatIsKnown(page, what, (page, id) => page.getByTestId(id).tap());
    });
