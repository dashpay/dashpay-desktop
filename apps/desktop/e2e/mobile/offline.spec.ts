import { expect, test } from "./base";
import { TOKEN } from "../../src/fixture/tokens";
import { network, syncReading, trackPageErrors } from "../helpers";
import { fromMore, leaveAndReturn, openPhone, settle } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS } from "./pin";

// The network goes while the app is open, as in a lift or a plane (src/api/queryDefaults.ts).

for (const how of ["Lock wallet", "a return to the app"] as const)
  test(`a PIN wallet locked with no network opens with its PIN (${how})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await openPhone(page, "funded", "light", "&unlock=pin-nobio");
    await settle(page);
    await network(page, false);
    await fromMore(page, "lock");
    if (how === "a return to the app") await leaveAndReturn(page);
    await expect(page.getByTestId("lock-pin-key-1")).toBeEnabled();
    await enterPin(page, "lock-pin", FIXTURE_PIN_DIGITS);
    await expect(page.getByTestId("lock-screen")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

test("an action tapped with no network fails then, and does not run when the network is back", async ({ page }) => {
  const adds = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "token_add").length);
  await openPhone(page, "dashpay-registered");
  await fromMore(page, "profile");
  await page.getByTestId("profile-tokens-row").tap();
  await page.getByTestId("tokens-add").tap();
  await page.getByTestId("token-add-input").fill(TOKEN.unnamed);
  await network(page, false);
  await page.evaluate(() => window.__dwFixture!.fail("token_add", "none"));
  await page.getByTestId("token-add-submit").tap();
  await expect(page.getByTestId("token-add-sheet").getByRole("alert").filter({ hasText: /\S/ })).toBeVisible();
  expect(await adds()).toBe(1);
  await page.evaluate(() => window.__dwFixture!.fail("token_add", null));
  await page.getByTestId("token-add-sheet-header").locator(".sheet-close").tap();
  await network(page, true);
  await settle(page);
  await page.waitForTimeout(500);
  expect(await adds()).toBe(1);
  expect(await page.evaluate(() => Object.values(window.__dwFixture!.world.tokens?.added ?? {}).flat())).not.toContain(TOKEN.unnamed);
});

test("a phone goes by its own word on the network, whatever sync says", async ({ page }) => {
  await openPhone(page, "funded");
  const line = page.getByTestId("hero-sync-line");
  await expect(line).toHaveText("");
  await network(page, false);
  await expect(line).toHaveText("No connection");
  await syncReading(page, { connectedPeers: (await syncReading(page)).connectedPeers + 1 });
  await page.waitForTimeout(500);
  await expect(line).toHaveText("No connection");
});
