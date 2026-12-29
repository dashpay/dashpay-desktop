import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { artifactPath, authorize, fixtureUrl, fontsReady, THEMES, trackPageErrors, type Theme } from "./helpers";

// #1298: a contact request that came privately, on the fixture backend. This app replies only in
// public, which would publish what the sender kept private, so Accept is refused in words that say
// so and point to Ignore, which still dismisses the request.

const PRIVATE = "They sent you a private contact request, which this version can't accept. You can ignore it.";

async function openContacts(page: Page, theme: Theme) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("dashpay-private-request", theme));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
  await expect(page.getByTestId("page-contacts").locator("h1")).toBeFocused();
  return errors;
}

const group = (page: Page, section: string) => page.getByTestId(`contacts-group-${section}`);
const names = (page: Page, section: string) => group(page, section).locator(".contact-row-name");
const row = (page: Page, name: string) => page.getByTestId("contact-row").filter({ has: page.locator(".contact-row-name", { hasText: name }) });

for (const theme of THEMES) {
  test(`#1298 accepting a private request says why it can't be accepted here; Ignore dismisses it (${theme})`, async ({ page }, info) => {
    const errors = await openContacts(page, theme);
    await row(page, "Grace Hopper").click();
    await authorize(page, page.getByTestId("contact-accept"));
    await expect(page.getByText(PRIVATE)).toBeVisible();
    await expect(page.getByTestId("contact-accept")).toHaveText("Accept");
    await expect(names(page, "requests")).toHaveText(["@heidi", "Grace Hopper"]);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await fontsReady(page);
    await page.screenshot({ path: artifactPath(info, `private-request-refused-${theme}.png`) });

    await page.getByTestId("contact-ignore").click();
    await expect(page.getByTestId("contact-unignore")).toBeVisible();
    await expect(names(page, "requests")).toHaveText(["@heidi"]);
    expect(errors).toEqual([]);
  });
}

test("#1298 a public request from someone else is still accepted", async ({ page }) => {
  const errors = await openContacts(page, "light");
  await row(page, "heidi").click();
  await authorize(page, page.getByTestId("contact-accept"));
  await expect(page.locator(".toast-host")).toHaveText("You and @heidi are now contacts.");
  expect(errors).toEqual([]);
});
