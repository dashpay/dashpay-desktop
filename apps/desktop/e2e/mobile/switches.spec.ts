import { expect, test, type Page } from "./base";
import { backUpNow, fromMore, openPhone, protectWallet, settle } from "./phone";

// Every on/off control a phone draws as a switch is announced as one: role switch, its state, and
// the words of its row as its name (VoiceOver read three of them as "0").
const DRAWN_AS_SWITCH = '.checkbox-row > input[type="checkbox"], input[type="checkbox"]:is([role="switch"], [data-testid="onboarding-24-words"], [data-testid="restore-core-compat"], [data-testid="contact-hide"])';

const ROUTES = ["settings-currency", "settings-security", "settings-advanced", "settings-coinjoin", "notifications"];

async function expectNamedSwitches(page: Page) {
  const drawn = page.locator(DRAWN_AS_SWITCH).filter({ visible: true });
  const switches = page.getByRole("switch");
  await expect(switches).toHaveCount(await drawn.count());
  for (const control of await drawn.all()) {
    await expect(control).toHaveAttribute("role", "switch");
    await expect(control).toHaveAttribute("aria-checked", String(await control.isChecked()));
    await expect(control).toHaveAccessibleName(/\p{L}{2}/u);
  }
  return drawn.count();
}

for (const route of ROUTES) {
  test(`every switch on ${route} has a role, a state and a name`, async ({ page }, info) => {
    await openPhone(page, "fiat-contacts", "light", "&coinjoin=on", info.project.name.startsWith("android") ? "android" : "ios");
    await fromMore(page, route);
    await settle(page);
    const seen = await expectNamedSwitches(page);
    if (route !== "notifications") expect(seen).toBeGreaterThan(0);
  });
}

test("a switch's state follows a tap", async ({ page }) => {
  await openPhone(page, "fiat-contacts");
  await fromMore(page, "settings-security");
  const hide = page.getByRole("switch", { name: "Hide balances at start" });
  const before = await hide.getAttribute("aria-checked");
  await hide.tap();
  await expect(hide).not.toHaveAttribute("aria-checked", before!);
  await expect(hide).toHaveAttribute("aria-checked", String(await hide.isChecked()));
});

test("the onboarding switch is announced as a switch", async ({ page }) => {
  await openPhone(page, "no-wallet");
  await page.getByTestId("onboarding-create").tap();
  await protectWallet(page);
  await backUpNow(page);
  await page.getByTestId("create-advanced").tap();
  await settle(page);
  expect(await expectNamedSwitches(page)).toBeGreaterThan(0);
});
