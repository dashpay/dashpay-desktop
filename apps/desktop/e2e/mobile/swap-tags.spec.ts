import { expect, test, type Page } from "./base";
import { openPhone } from "./phone";

// A swap pays an address alone: a scanned code with a tag or memo is refused, and the chains whose
// exchanges need one say so wherever the destination is given.
const XRP = "rN7n7otQDd6FczFgLdSqtcsAUxDkw6fzRH";
const NO_MEMO = "Swaps can't send a tag or memo. Use an address that needs none.";

async function openWith(page: Page, project: string, clip: string) {
  await page.addInitScript((text) => {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText: async () => text } });
  }, clip);
  await openPhone(page, "funded", "light", "&network=mainnet", project.startsWith("android") ? "android" : "ios");
}

test("the scanner says a swap cannot send a code's tag, and keeps scanning", async ({ page }, info) => {
  await openWith(page, info.project.name, `ripple:${XRP}?amount=10&dt=104398712`);
  await page.getByTestId("shortcut-scan").tap();
  await page.getByTestId("scan-screen-paste").tap();
  await expect(page.getByTestId("scan-screen-status")).toHaveText(NO_MEMO);
  await expect(page.getByTestId("scan-screen")).toBeVisible();
});

test("an XRP address says it on Send, in the lines kept under the field, and on the swap's review", async ({ page }, info) => {
  await openWith(page, info.project.name, XRP);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  const feedback = page.getByTestId("pay-scan");
  const box = () => feedback.evaluate((el) => ({ height: el.clientHeight, over: el.scrollHeight - el.clientHeight }));
  const { height } = await box();
  await page.getByTestId("pay-paste").tap();
  await expect(page.getByTestId("pay-memo-note")).toHaveText(NO_MEMO);
  expect(await box()).toEqual({ height, over: 0 });
  await page.getByTestId("pay-amount").fill("0.5");
  await page.getByTestId("pay-continue-dex").tap();
  const notice = page.getByTestId("dex-sell-review").getByTestId("dex-no-memo");
  await expect(notice).toHaveText(NO_MEMO);
  // Read before Confirm can be pressed: over the docked buttons as the review opens, not scrolled to.
  const confirm = page.getByTestId("dex-sell-confirm");
  await expect(confirm).toBeEnabled();
  const [line, button] = [(await notice.boundingBox())!, (await confirm.boundingBox())!];
  expect(line.y + line.height).toBeLessThan(button.y);
});
