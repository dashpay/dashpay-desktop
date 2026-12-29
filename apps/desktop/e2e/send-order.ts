import type { Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { PAYEE } from "./wallet";

export const PLATFORM = "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h";

/** One of each kind of recipient, as pasted. */
export const RECIPIENTS = [
  ["a Dash address", "funded", PAYEE],
  ["a Shielded address", "funded", "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2"],
  ["a Platform address", "funded", PLATFORM],
  ["a username", "dashpay-registered", `dashpay://user?id=${IDENTITY.mallory}&username=mallory`],
] as const;

/** Records, from now on, every place the amount and From are seen at (the middle of the first of each). */
export async function watchPlaces(page: Page, from: string) {
  await page.evaluate((from) => {
    const seen: Record<string, number[]> = { amount: [], from: [] };
    (window as unknown as { __places: typeof seen }).__places = seen;
    const take = () => {
      for (const [k, s] of [["amount", '[data-testid="pay-amount"]'], ["from", from]]) {
        const r = document.querySelector(s)?.getBoundingClientRect();
        const top = r && Math.round(r.top);
        if (top !== undefined && seen[k].at(-1) !== top) seen[k].push(top);
      }
      requestAnimationFrame(take);
    };
    take();
  }, from);
}

export const placesSeen = (page: Page) => page.evaluate(() => (window as unknown as { __places: Record<string, number[]> }).__places);
