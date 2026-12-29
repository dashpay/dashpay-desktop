import { expect, test, type Page } from "@playwright/test";
import { fixtureUrl } from "./helpers";

// Request an amount: Create keeps its look while the engine reads the typed amount (B-07). A press in
// that moment creates the request with the engine's reading of the same text, never the renderer's;
// a text the engine refuses is answered in the amount's line at once, and nothing is created.

async function openRequest(page: Page) {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero-amount").waitFor();
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("request-amount").waitFor();
}

const stored = (page: Page) => page.evaluate(() => window.__dwFixture!.world.wallets[0].receive.requests.map((r) => r.amount));

test("Create pressed while the amount is being read: the request takes the engine's reading", async ({ page }) => {
  await openRequest(page);
  const before = await stored(page);
  await page.evaluate(() => void ((window as unknown as { __release: () => void }).__release = window.__dwFixture!.hold("parse_amount")));
  await page.getByTestId("request-amount").fill("1.5");
  const create = page.getByTestId("request-create");
  await expect(create).toBeEnabled();
  await create.click();
  await page.evaluate(() => (window as unknown as { __release: () => void }).__release());
  await page.getByTestId("request-qr").waitFor();
  expect(await stored(page)).toEqual([...before, 150_000_000]);
});

test("a text the engine refuses, pressed before it is read: said in the amount's line at once, nothing created", async ({ page }) => {
  await page.clock.install();
  await openRequest(page);
  const before = await stored(page);
  // The amount's own reading waits 300 ms after the last key; with the clock stopped it never comes,
  // so whatever is said is the press's answer.
  await page.clock.pauseAt(Date.now() + 1_000);
  // Eleven digits before the point: well-formed to the renderer (1 tDASH), refused by the engine.
  await page.getByTestId("request-amount").fill("00000000001");
  const create = page.getByTestId("request-create");
  await expect(create).toBeEnabled();
  await create.click();
  await expect(page.locator(".request-form .field-error")).toHaveText(/Enter an amount/);
  await expect(page.getByTestId("request-qr")).toHaveCount(0);
  expect(await stored(page)).toEqual(before);
});
