import { expect, test, type Page } from "./base";
import { fromMore, openPhone } from "./phone";

// Back from the background, the shell's cover stays until the renderer has drawn the return (the
// lock screen, if Auto-Lock locked); the lock screen's own prompt opens only after that cover went,
// never over it.

const prompts = (page: Page) => page.evaluate(() => window.__dwFixture!.world.phone!.prompts);
const uncovered = (page: Page) => page.evaluate(() => (window as { __dwUncovered?: number }).__dwUncovered ?? -1);
const presence = (page: Page, state: "front" | "away") => page.evaluate((state) => window.__dwFixture!.shellEvent({ kind: "presence", state }), state);

test("the lock screen's prompt waits for the shell's cover to go", async ({ page }) => {
    await openPhone(page, "funded", "light", "&unlock=device&covers=1");
    await presence(page, "front");
    await expect.poll(() => uncovered(page)).toBe(1);
    await page.getByTestId("compact-topbar").waitFor();
    const before = await prompts(page);
    await fromMore(page, "lock");
    await page.getByTestId("lock-screen").waitFor();
    await presence(page, "away");
    await page.waitForTimeout(600);
    expect(await prompts(page)).toBe(before);
    expect(await uncovered(page)).toBe(1);
    await presence(page, "front");
    await expect.poll(() => uncovered(page)).toBe(2);
    await expect.poll(() => prompts(page)).toBe(before + 1);
});
