import type { Page } from "@playwright/test";

/** The steps of "Move a username here", each reached from a screen that offers it. */
const lookUp = async (page: Page, key: string) => {
  await page.getByTestId("old-identity-open").click();
  await page.getByTestId("old-identity-key").fill(key);
  await page.getByTestId("old-identity-find").click();
};
const choose = async (page: Page) => {
  await lookUp(page, "fixture-key-carol");
  await page.getByTestId("old-identity-only-name").waitFor();
};
export const OLD_IDENTITY_STEPS: Record<string, (page: Page) => Promise<void>> = {
  key: async (page) => (await lookUp(page, "fixture-key-transfer"), await page.getByTestId("old-identity-problem").waitFor()),
  names: async (page) => (await lookUp(page, "fixture-key-dave"), await page.getByTestId("old-identity-name").first().waitFor()),
  choose,
  done: async (page) => {
    await choose(page);
    await page.getByTestId("old-identity-move").click();
    await page.getByTestId("old-identity-done").waitFor();
  },
};
