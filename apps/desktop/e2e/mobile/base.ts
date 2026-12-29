import { expect, test as base } from "@playwright/test";
import { UNNAMED_ALLOWED, UNNAMED_EXPECTED } from "./unnamed";

export * from "@playwright/test";

/** Every phone spec's `test`: after each, no PIN step opened naming nothing unless ./unnamed.ts
 * allows it, or the test said it would. Recorded across reloads of its page. */
export const test = base.extend<{ unnamedSteps: void }>({
  unnamedSteps: [
    async ({ page }, use, info) => {
      const seen: string[] = [];
      await page.exposeFunction("__dwNoteUnnamed", (who: string) => void seen.push(who));
      await use();
      const expected = new Set(info.annotations.filter((a) => a.type === UNNAMED_EXPECTED).map((a) => a.description));
      expect(seen.filter((who) => !(who in UNNAMED_ALLOWED) && !expected.has(who)), "PIN steps that opened naming nothing (e2e/mobile/unnamed.ts)").toEqual([]);
    },
    { auto: true },
  ],
});
