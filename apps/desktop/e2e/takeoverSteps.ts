import type { Page } from "@playwright/test";
import { authorize } from "./helpers";

/** The steps of "Bring your username here", each reached from the Join page. */
export const lookUpMaster = async (page: Page, key: string) => {
  await page.getByTestId("join-takeover").click();
  await page.getByTestId("takeover-key").fill(key);
  await page.getByTestId("takeover-find").click();
};
const review = async (page: Page) => {
  await lookUpMaster(page, "fixture-key-friends");
  await page.getByTestId("takeover-contacts").waitFor();
};
export const TAKEOVER_STEPS: Record<string, (page: Page) => Promise<void>> = {
  key: async (page) => (await lookUpMaster(page, "fixture-key-left"), await page.getByTestId("takeover-problem").filter({ hasText: /./ }).waitFor()),
  review,
  done: async (page) => {
    await lookUpMaster(page, "fixture-key-old");
    await authorize(page, page.getByTestId("takeover-confirm"));
    await page.getByTestId("takeover-done").waitFor();
  },
};
