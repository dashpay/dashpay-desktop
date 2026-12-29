import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// The owner: "I want to always avoid "internal transfer" when possible. Terms to prefer: Shield,
// Unshield, Top Up". Choosing From and To, the sheet is Transfer; once the route is fixed (the
// review, and the PIN step in it) the title and the confirm are the route's verb, the word History
// names the move with. One line, and the confirm the sheet's full width, whatever the word.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

const ROUTES = [
  { route: "coreToShielded", from: null, to: null, go: "shielded-go", verb: "Shield", amount: "0.5" },
  { route: "coreToPlatform", from: null, to: "platform", go: "platform-fund-go", verb: "Top Up", amount: "0.5" },
  { route: "shieldedToCore", from: "shielded", to: "core", go: "shielded-go", verb: "Unshield", amount: "0.5" },
  { route: "shieldedToPlatform", from: "shielded", to: "platform", go: "shielded-go", verb: "Unshield", amount: "0.5" },
  { route: "platformToShielded", from: "platform", to: "shielded", go: "platform-shield-go", verb: "Shield", amount: "0.1" },
] as const;

async function pick(page: Page, end: "from" | "to", pool: string) {
  await page.getByTestId(`transfer-${end}`).tap();
  await page.getByTestId(`transfer-picker-${pool}`).tap();
}

async function toReview(page: Page, r: (typeof ROUTES)[number], scale = "1") {
  await openPhone(page, "funded", "light", `&textScale=${scale}`, os(test.info().project.name));
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-from").waitFor();
  if (r.from) await pick(page, "from", r.from);
  if (r.to) await pick(page, "to", r.to);
  await expect(page.locator("#transfer-sheet-title")).toHaveText("Transfer");
  for (const k of r.amount) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await expect(page.getByTestId("transfer-continue")).toBeEnabled();
  await page.getByTestId("transfer-continue").tap();
  await expect(page.getByTestId(r.go)).toBeEnabled();
  await settle(page);
}

for (const r of ROUTES)
  test(`${r.route}: the review is titled and confirmed "${r.verb}"`, async ({ page }) => {
    await toReview(page, r);
    await expect(page.locator("#transfer-sheet-title")).toHaveText(r.verb);
    await expect(page.getByTestId(r.go)).toHaveText(r.verb);
    await expect(page.getByTestId("transfer-sheet")).not.toContainText(/Confirm & move|internal transfer/i);
  });

test("at text size 1.3 the longest verb is one line and the confirm keeps the sheet's width", async ({ page }) => {
  const r = ROUTES[2];
  await toReview(page, r, "1.3");
  const title = page.locator("#transfer-sheet-title");
  const lines = await title.evaluate((el) => Math.round(el.getBoundingClientRect().height / parseFloat(getComputedStyle(el).lineHeight)));
  expect(lines).toBe(1);
  // Both read once the sheet has stopped, in the same frame.
  await settle(page);
  const { go, body } = await page.evaluate((goId) => {
    const width = (el: Element) => ({ width: el.getBoundingClientRect().width });
    return { go: width(document.querySelector(`[data-testid="${goId}"]`)!), body: width(document.querySelector("#transfer-sheet-title")!.closest(".sheet")!) };
  }, r.go);
  expect(go.width).toBeGreaterThan(body.width * 0.8);
});
