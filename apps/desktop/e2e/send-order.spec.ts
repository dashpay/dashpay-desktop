import { expect, test, type Page } from "@playwright/test";
import { authorize, fixtureUrl, fontsReady, SHELL_WIDTHS, trackPageErrors } from "./helpers";
import { placesSeen, PLATFORM, RECIPIENTS, watchPlaces } from "./send-order";

// Send keeps the amount above From whoever is paid: a click aimed before the recipient was read lands on what it was aimed at.

for (const [kind, scenario, text] of RECIPIENTS)
  test(`${kind}: a click where the amount or a balance was before it was read still lands on it`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.setViewportSize(SHELL_WIDTHS.default);
    await page.goto(fixtureUrl(scenario, "light"));
    await page.getByTestId("toolbar").waitFor();
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-from-core-balance").waitFor();
    await fontsReady(page);
    const middle = async (id: string) => {
      const b = (await page.getByTestId(id).boundingBox())!;
      return [b.x + b.width / 3, b.y + b.height / 2] as const;
    };
    const amount = await middle("pay-amount");
    const mixed = await middle("pay-from-mixed");
    await watchPlaces(page, '[data-testid="pay-from-core"]');
    await page.getByTestId("pay-address").fill(text);
    await expect(page.getByTestId("pay-recipient-clear")).toBeVisible();
    await page.mouse.click(...amount);
    await expect(page.getByTestId("pay-amount")).toBeFocused();
    await page.keyboard.type("0.01");
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.01");
    await page.mouse.click(...mixed);
    await expect(page.getByTestId("pay-from-mixed").getByRole("radio")).toBeChecked();
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.01");
    const seen = await placesSeen(page);
    expect(seen.amount, "the amount's place in every frame that shows it").toHaveLength(1);
    expect(seen.from, "the balances' place in every frame that shows it").toHaveLength(1);
    expect(errors).toEqual([]);
  });

const openPriced = async (page: Page) => {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("fiat-testnet-dashpay", "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-from-core-balance").waitFor();
  await fontsReady(page);
  return errors;
};

test("in a narrow window, with prices and an amount typed, reading a recipient moves neither the amount nor the balances", async ({ page }) => {
  await page.setViewportSize(SHELL_WIDTHS.narrow);
  const errors = await openPriced(page);
  await page.getByTestId("pay-amount").fill("0.12345678");
  await expect(page.getByTestId("pay-amount-other")).toBeVisible();
  await watchPlaces(page, '[data-testid="pay-from-core"]');
  for (const [kind, , text] of RECIPIENTS) {
    await page.getByTestId("pay-address").fill(text);
    await expect(page.getByTestId("pay-recipient-clear")).toBeVisible();
    await expect(page.getByTestId("pay-amount"), kind).toHaveValue("0.12345678");
    await page.getByTestId("pay-recipient-clear").click();
    await page.getByTestId("pay-address").waitFor();
  }
  const seen = await placesSeen(page);
  expect(seen.amount, "the amount's place in every frame that shows it").toHaveLength(1);
  expect(seen.from, "the balances' place in every frame that shows it").toHaveLength(1);
  // The room is let go with the window's width.
  await page.getByTestId("pay-address").fill(PLATFORM);
  await page.getByTestId("platform-send-intro").waitFor();
  const room = async () => (await page.locator(".pay-amount-main").boundingBox())!.height;
  const kept = await room();
  await page.setViewportSize(SHELL_WIDTHS.default);
  await expect.poll(room).toBeLessThan(kept);
  expect(errors).toEqual([]);
});

test("a Platform address: an amount typed in dollars is reviewed and sent as the DASH the field said", async ({ page }) => {
  const errors = await openPriced(page);
  await page.getByTestId("pay-address").fill(PLATFORM);
  await page.getByTestId("platform-send-intro").waitFor();
  await page.getByTestId("pay-amount-toggle").click();
  await page.getByTestId("pay-amount").fill("1.23");
  const other = page.getByTestId("pay-amount-other");
  await expect(other).toHaveText(/^0\.\d{2,4} tDASH$/);
  // Its tooltip has every duff of it, as the review does.
  const said = (await other.locator("[title]").getAttribute("title"))!;
  expect(said).toMatch(/^0\.\d+ tDASH$/);
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("platform-send-confirm-amount")).toHaveText(said);
  await authorize(page, page.getByTestId("platform-send-go"));
  await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Sent");
  expect(errors).toEqual([]);
});

test("a Platform address: Max says nothing of what was typed, and typing or another balance ends it", async ({ page }) => {
  const errors = await openPriced(page);
  await page.getByTestId("pay-address").fill(PLATFORM);
  await page.getByTestId("platform-send-intro").waitFor();
  const amount = page.getByTestId("pay-amount");
  const max = page.getByTestId("pay-max");
  await page.getByTestId("pay-amount-toggle").click();
  await amount.fill("1.234");
  await expect(amount).toHaveAttribute("aria-invalid", "true");
  await max.click();
  await expect(max).toHaveAttribute("aria-pressed", "true");
  await expect(amount).toHaveValue("");
  await expect(amount).toHaveAttribute("placeholder", "Max");
  await expect(amount).toHaveAttribute("aria-invalid", "false");
  await expect(amount).toHaveAccessibleDescription("Everything on your Platform addresses. The fee comes out of the amount.");
  await expect(page.getByTestId("pay-amount-toggle")).toHaveCount(0);
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await expect(page.getByTestId("pay-problem")).toHaveCount(0);
  // Typed over in dollars, which the label still says: dollars.
  await expect(page.getByLabel("Amount (USD)")).toHaveValue("");
  await amount.pressSequentially("2");
  await expect(max).toHaveAttribute("aria-pressed", "false");
  await expect(amount).toHaveValue("2");
  await expect(page.getByTestId("pay-amount-other")).toHaveText(/tDASH/);
  await amount.fill("1.234");
  await max.click();
  await max.click();
  await expect(amount).toHaveValue("1.234");
  await page.getByTestId("pay-amount-toggle").click();
  await max.click();
  await amount.pressSequentially("0.01");
  await expect(max).toHaveAttribute("aria-pressed", "false");
  await expect(amount).toHaveValue("0.01");
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("platform-send-confirm-amount")).toHaveText("0.01 tDASH");
  await page.getByTestId("platform-send-cancel").click();
  await max.click();
  await expect(max).toHaveAttribute("aria-pressed", "true");
  await page.getByTestId("pay-from-core").getByRole("radio").check();
  await page.getByTestId("pay-from-platform").getByRole("radio").check();
  await expect(max).toHaveAttribute("aria-pressed", "false");
  await expect(amount).toHaveValue("0.01");
  expect(errors).toEqual([]);
});

test("a Platform address: everything sent with Max leaves nothing of a refused amount for the next payment", async ({ page }) => {
  const errors = await openPriced(page);
  await page.getByTestId("pay-address").fill(PLATFORM);
  await page.getByTestId("platform-send-intro").waitFor();
  const amount = page.getByTestId("pay-amount");
  await page.getByTestId("pay-amount-toggle").click();
  await amount.fill("1.234");
  await expect(amount).toHaveAttribute("aria-invalid", "true");
  await page.getByTestId("pay-max").click();
  await page.getByTestId("pay-continue").click();
  await authorize(page, page.getByTestId("platform-send-go"));
  await expect(page.getByTestId("platform-send-outcome-title")).toHaveText("Sent");
  await page.getByTestId("platform-send-done").click();
  await expect(page.getByTestId("platform-send-sheet")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await expect(amount).toHaveValue("");
  await expect(amount).toHaveAttribute("aria-invalid", "false");
  expect(errors).toEqual([]);
});

test("a Shielded address: Max fills in the figure it sends", async ({ page }) => {
  const errors = await openPriced(page);
  await page.getByTestId("pay-address").fill(RECIPIENTS[1][2]);
  await expect(page.getByTestId("pay-from-shielded").getByRole("radio")).toBeChecked();
  await page.getByTestId("pay-max").click();
  await expect(page.getByTestId("pay-amount")).toHaveValue(/^1\.2\d+$/);
  await expect(page.getByTestId("pay-amount-other")).toBeVisible();
  expect(errors).toEqual([]);
});
