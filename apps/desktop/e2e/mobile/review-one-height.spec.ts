import { expect, test } from "./base";
import { openPhone, settle } from "./phone";
import { sendFromDash } from "../helpers";

// B-19, B-03: a PIN wallet's review keeps one height from opening, while its policy is still read (the pad's room
// is held), to the PIN and to sending, at every phone size and text size. Every still frame is recorded from the sheet's
// opening (the browser's own word: a busy one can draw no frame of it) once the amount's number pad has gone; there is one
// height among them.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const SIZES = [
  [360, 640],
  [360, 740],
  [375, 667],
  [390, 844],
  [412, 915],
] as const;
const SHEET = '.sheet[data-testid="pay-confirm"]';
/** Still frames with the amount's number pad up. The sheet is first laid out in the room above the pad and slides up from
 * behind it; a busy browser may draw one or two frames after the slide but before the pad goes. More would show the sheet
 * at rest and then jump. */
const UNDER_PAD = 2;

for (const [width, height] of SIZES)
  for (const scale of ["1", "1.3"])
    test(`on a ${width} × ${height} phone at text size ${scale}, the review keeps one height while its policy is read, at the PIN and sending`, async ({ page }, info) => {
      test.slow();
      await page.setViewportSize({ width, height });
      await openPhone(page, "fiat", "light", `&unlock=pin-nobio&hold=draft_broadcast&textScale=${scale}`, os(info.project.name));
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-send").tap();
      await page.getByTestId("pay-address").fill("XNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
      await page.getByTestId("compact-title").tap();
      await settle(page);
      await sendFromDash(page);
      await page.getByTestId("pay-amount").tap().catch(() => undefined);
      for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
      await page.getByTestId("pay-fee-line").waitFor();
      await settle(page);
      await page.evaluate((sheet) => {
        const w = window as unknown as { __heights: number[]; __underPad: number; __padLate: boolean | null; __release: () => void };
        w.__release = window.__dwFixture!.hold("payment_authentication" as never);
        w.__heights = [];
        w.__underPad = 0;
        w.__padLate = null;
        const moving = () => document.getAnimations().some((a) => a.playState === "running" && a.effect?.getTiming().iterations !== Infinity);
        let opened = false;
        document.addEventListener("animationstart", (e) => void (opened ||= (e.target as Element).matches(sheet)));
        const typing = () => document.querySelector('[data-testid="amount-keypad"]') !== null;
        // The pad goes at once with the tap on Review: gone when this later timer runs, whatever was drawn in between.
        window.addEventListener("click", () => void setTimeout(() => (w.__padLate = typing()), 200), { capture: true, once: true });
        const tick = () => {
          const s = document.querySelector<HTMLElement>('[data-testid="pay-confirm"]');
          if (s && opened && typing() && !moving()) w.__underPad++;
          if (s && opened && !typing() && !moving()) w.__heights.push(Math.round(s.getBoundingClientRect().height * 2) / 2);
          requestAnimationFrame(tick);
        };
        requestAnimationFrame(tick);
      }, SHEET);
      await page.getByTestId("pay-continue").tap();
      // The policy still being read: the pad's room is held.
      await expect(page.getByTestId("pay-confirm-pad-ahead")).toBeVisible({ timeout: 15_000 });
      await settle(page);
      await page.waitForTimeout(600);
      await expect.poll(() => page.evaluate(() => (window as unknown as { __heights: number[] }).__heights.length), { message: "frames while the policy is read", timeout: 15_000 }).toBeGreaterThan(0);
      await page.evaluate(() => (window as unknown as { __release: () => void }).__release());
      await expect(page.getByTestId("pay-confirm-pin-key-1")).toBeEnabled({ timeout: 15_000 });
      await settle(page);
      for (const d of "123456") await page.getByTestId(`pay-confirm-pin-key-${d}`).tap();
      await expect(page.getByTestId("pay-confirm-pin")).toContainText("Sending");
      await settle(page);
      const heights = await page.evaluate(() => (window as unknown as { __heights: number[] }).__heights);
      expect(await page.evaluate(() => (window as unknown as { __underPad: number }).__underPad), "still frames under the number pad").toBeLessThanOrEqual(UNDER_PAD);
      expect(await page.evaluate(() => (window as unknown as { __padLate: boolean | null }).__padLate), "the number pad still up 200 ms after the tap on Review").toBe(false);
      expect(heights.length).toBeGreaterThan(10);
      expect([...new Set(heights)], "the review sheet's heights").toHaveLength(1);
    });

for (const [width, height] of SIZES)
  for (const scale of ["1", "1.3"])
    test(`on a ${width} × ${height} phone at text size ${scale}, a PIN wallet with its biometric keeps one review height to the prompt; a cancelled prompt's pad grows it once`, async ({ page }, info) => {
      test.slow();
      await page.setViewportSize({ width, height });
      await openPhone(page, "fiat", "light", `&prompt=hold&textScale=${scale}`, os(info.project.name));
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-send").tap();
      await page.getByTestId("pay-address").fill("XNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
      await page.getByTestId("compact-title").tap();
      await settle(page);
      await sendFromDash(page);
      await page.getByTestId("pay-amount").tap().catch(() => undefined);
      for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
      await page.getByTestId("pay-fee-line").waitFor();
      await settle(page);
      await page.evaluate((sheet) => {
        const w = window as unknown as { __heights: { height: number; pad: boolean; reading: boolean; pressable: boolean }[]; __underPad: number; __padLate: boolean | null; __release: () => void };
        w.__release = window.__dwFixture!.hold("payment_authentication" as never);
        w.__heights = [];
        w.__underPad = 0;
        w.__padLate = null;
        const moving = () => document.getAnimations().some((a) => a.playState === "running" && a.effect?.getTiming().iterations !== Infinity);
        let opened = false;
        document.addEventListener("animationstart", (e) => void (opened ||= (e.target as Element).matches(sheet)));
        const typing = () => document.querySelector('[data-testid="amount-keypad"]') !== null;
        // The pad goes at once with the tap on Review: gone when this later timer runs, whatever was drawn in between.
        window.addEventListener("click", () => void setTimeout(() => (w.__padLate = typing()), 200), { capture: true, once: true });
        const tick = () => {
          const s = document.querySelector<HTMLElement>('[data-testid="pay-confirm"]');
          const send = document.querySelector<HTMLButtonElement>('[data-testid="pay-confirm-send"]');
          if (s && opened && typing() && !moving()) w.__underPad++;
          if (s && opened && !typing() && !moving())
            w.__heights.push({
              height: Math.round(s.getBoundingClientRect().height * 2) / 2,
              pad: !!document.querySelector('[data-testid="pay-confirm-pin-key-1"]'),
              reading: !!send?.disabled && !!send.querySelector(".dash-button-spinner"),
              pressable: !!send && !send.disabled && !send.querySelector(".dash-button-spinner"),
            });
          requestAnimationFrame(tick);
        };
        requestAnimationFrame(tick);
      }, SHEET);
      await page.getByTestId("pay-continue").tap();
      // The policy still being read: Send in its place, not yet pressable.
      const send = page.getByTestId("pay-confirm-send");
      await expect(send).toBeDisabled({ timeout: 15_000 });
      // A slow read shows progress: Send's own spinner, in its box.
      await expect(send.locator(".dash-button-spinner")).toBeVisible();
      await settle(page);
      await page.waitForTimeout(600);
      const drawn = () => page.evaluate(() => (window as unknown as { __heights: { pad: boolean; reading: boolean; pressable: boolean }[] }).__heights);
      await expect.poll(async () => (await drawn()).some((h) => h.reading), { message: "frames with Send's spinner while the policy is read", timeout: 15_000 }).toBe(true);
      await page.evaluate(() => (window as unknown as { __release: () => void }).__release());
      await expect(send).toBeEnabled({ timeout: 15_000 });
      await expect(send.locator(".dash-button-spinner"), "the spinner gone once Send can be pressed").toHaveCount(0);
      await settle(page);
      // Tapped once it was seen ready, which a busy browser may take a while to draw.
      await expect.poll(async () => (await drawn()).some((h) => h.pressable), { message: "frames with Send pressable, no spinner", timeout: 15_000 }).toBe(true);
      await expect.poll(async () => (await drawn()).filter((h) => !h.pad).length, { message: "frames before the prompt", timeout: 15_000 }).toBeGreaterThan(10);
      await send.tap();
      await page.getByTestId("fixture-system-prompt").waitFor();
      await settle(page);
      await page.evaluate(() => window.__dwFixture!.answerPrompt("cancel"));
      await expect(page.getByTestId("pay-confirm-pin-key-1")).toBeVisible({ timeout: 15_000 });
      await settle(page);
      await expect.poll(() => page.evaluate(() => (window as unknown as { __heights: { pad: boolean }[] }).__heights.filter((h) => h.pad).length), { timeout: 5_000 }).toBeGreaterThan(5);
      const heights = await page.evaluate(() => (window as unknown as { __heights: { height: number; pad: boolean; reading: boolean; pressable: boolean }[] }).__heights);
      expect(await page.evaluate(() => (window as unknown as { __underPad: number }).__underPad), "still frames under the number pad").toBeLessThanOrEqual(UNDER_PAD);
      expect(await page.evaluate(() => (window as unknown as { __padLate: boolean | null }).__padLate), "the number pad still up 200 ms after the tap on Review").toBe(false);
      const before = [...new Set(heights.filter((h) => !h.pad).map((h) => h.height))];
      const after = [...new Set(heights.filter((h) => h.pad).map((h) => h.height))];
      expect(before, "one height from opening to the prompt").toHaveLength(1);
      expect(after, "the pad's height, once").toHaveLength(1);
      expect(after[0], "the pad grows the sheet, never shrinks it").toBeGreaterThanOrEqual(before[0]);
    });
