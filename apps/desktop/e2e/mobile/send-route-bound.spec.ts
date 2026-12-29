import { expect, test } from "./base";
import { authorize } from "../helpers";
import { openPhone } from "./phone";

// Each takes 20 to 30 s on a loaded runner: the slow budget, not the 30 s default.
test.slow();

// A two-step payment whose step 2 is still to send: the finish review's "Total, up to" is the bound the
// passphrase or PIN then binds, read from the grant Finish asks for, not worked out again here.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

test("the finish review's Total, up to, is the spend Finish's grant binds", async ({ page }, info) => {
  await openPhone(page, "two-step-ready", "light", "", os(info.project.name));
  await page.locator('[data-txid="route:route-1"]').tap();
  const sheet = page.getByTestId("route-sheet");
  const total = sheet.getByTestId("route-sheet-total");
  await expect(total).toBeVisible();
  const shown = Math.round(Number((await total.locator("bdi").innerText()).replace(/[^\d.]/g, "")) * 1e8);
  await authorize(page, sheet.getByTestId("route-sheet-finish"));
  const bound = await page.waitForFunction(() => {
    const spend = window.__dwFixture!.world.grants.map((g) => g.grant.purpose as { kind: string; maxDuffs?: number }).filter((p) => p.kind === "payment").at(-1);
    return spend ? spend.maxDuffs! : null;
  });
  expect(await bound.jsonValue(), `shown ${shown} duffs`).toBe(shown);
});
