import { expect, test, type Page } from "@playwright/test";
import { doesWhatIsKnown, KNOWN, known, MALLORY, type Known } from "./earlierPicks";
import { fixtureUrl } from "./helpers";
import { dashWalletHolds } from "./sendFunds";

// A balance picked says where the Dash comes from, whenever it is picked. It never answers for an earlier payment.

const core = (page: Page) => page.getByTestId("pay-from-core").getByRole("radio");
type Held = { __find: () => void };
const PICKED = ["once the form shows the username", "again, once it is selected", "while the username is looked up", "before anybody is entered"] as const;

for (const what of Object.keys(KNOWN) as Known[])
  for (const when of PICKED)
    test(`the Dash wallet picked ${when}, and ${what}`, async ({ page }) => {
      await page.goto(fixtureUrl("dashpay-registered", "light"));
      await page.getByTestId("shortcut-send").waitFor();
      await dashWalletHolds(page, 500_000_000);
      await known(page, what);
      await page.getByTestId("shortcut-send").click();
      if (when.startsWith("before")) await core(page).check();
      if (when.startsWith("while")) await page.evaluate(() => void ((window as unknown as Held).__find = window.__dwFixture!.hold("dashpay_verify_scanned", undefined, true)));
      await page.getByTestId("pay-address").fill(MALLORY);
      if (when.startsWith("while")) {
        await core(page).check();
        await expect(page.getByTestId("pay-recipient-note")).toHaveCount(0);
        await page.evaluate(() => (window as unknown as Held).__find());
      } else if (!when.startsWith("before")) {
        await expect(page.getByTestId("pay-from-core")).toBeVisible();
        await core(page).check();
        if (when.startsWith("again")) await page.getByTestId("pay-from-core").click();
      }
      await page.getByTestId("pay-amount").fill("0.5");
      await doesWhatIsKnown(page, what, (page, id) => page.getByTestId(id).click());
    });

test("a click on the balance the wallet pays from is a pick too, and what is asked stays", async ({ page }) => {
  await page.goto(fixtureUrl("dashpay-registered", "light", "&hold=shielded_status"));
  await page.getByTestId("shortcut-send").waitFor();
  await dashWalletHolds(page, 500_000_000);
  await known(page, "one is open", true);
  await page.getByTestId("shortcut-send").click();
  // Without an answer about Shielded the Dash wallet is what the wallet pays an address from.
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await expect(core(page)).toBeChecked({ timeout: 10_000 });
  await page.getByTestId("pay-address").fill("");
  await page.getByTestId("pay-from-core").click();
  await page.getByTestId("pay-address").fill(MALLORY);
  await page.getByTestId("pay-amount").fill("0.5");
  await doesWhatIsKnown(page, "one is open", (page, id) => page.getByTestId(id).click());
});
