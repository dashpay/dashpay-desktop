import { expect, type Page } from "@playwright/test";
import { fontsReady } from "./helpers";
import { expectLanguagesFit, LANGS } from "./languageFit";

// A voted username's screens in every shipped language, for the window (username-vote-fit.spec.ts) and for the phone.

/** Each language drawn once on the screen now open, its fonts loaded: one that loads on first use would be measured
 * in the fallback's widths. */
async function drawEach(page: Page) {
  for (const lang of [...LANGS, "en"]) {
    await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
    await fontsReady(page);
  }
}

/** Every "@name" drawn now whose "@" is not at the name's left, in a language read either way. */
export const strayAt = (page: Page) =>
  page.evaluate(() => {
    const stray: string[] = [];
    const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    const nodes: Text[] = [];
    while (walk.nextNode()) nodes.push(walk.currentNode as Text);
    const left = (node: Text, at: number) => {
      const range = document.createRange();
      range.setStart(node, at);
      range.setEnd(node, at + 1);
      return range.getClientRects()[0];
    };
    nodes.forEach((node, i) => {
      for (const { index } of node.data.matchAll(/@/g)) {
        const [next, at] = index + 1 < node.data.length ? [node, index + 1] : [nodes[i + 1], 0];
        if (!next?.data) continue;
        const [sign, letter] = [left(node, index), left(next, at)];
        if (sign && letter && sign.top < letter.bottom && letter.top < sign.bottom && sign.left >= letter.left) stray.push(`${node.data}${next === node ? "" : next.data}`);
      }
    });
    return stray;
  });

/** The lines of `testId` the user cannot see now: past the window, or under something else (a phone's action bar). */
export const hiddenLines = (page: Page, testId: string) =>
  page.getByTestId(testId).evaluate((el) => {
    const range = document.createRange();
    range.selectNodeContents(el);
    return [...range.getClientRects()]
      .filter((r) => r.width > 1 && [r.top + 1, r.bottom - 1].some((y) => !el.contains(document.elementFromPoint((r.left + r.right) / 2, y))))
      .map((r) => `${Math.round(r.top)}–${Math.round(r.bottom)}`);
  });

/** The screen now open holds its text in each language, each "@" left of its name, and every line of `inView` in sight. */
export async function fitsEach(page: Page, inView?: string) {
  await drawEach(page);
  await expectLanguagesFit(page, async (lang) => {
    expect(await strayAt(page), lang).toEqual([]);
    if (inView) await expect.poll(() => hiddenLines(page, inView), { message: lang }).toEqual([]);
  });
  await page.evaluate(() => window.__dwFixture!.setLanguage("en"));
}

/** The name step's status line, its information button and Continue stay where they are as each of `names`' fee arrives,
 * in each language. */
export async function holdsWhilePriced(page: Page, names: string[], read: "registration_quote" | "grant_request" = "registration_quote") {
  const line = page.getByTestId("registration-availability");
  const boxes = () =>
    page.getByTestId("registration-name").evaluate((el) =>
      [...el.querySelectorAll(".registration-availability, .info-sheet-tip, .registration-actions .dash-button")].map((e) => {
        const r = e.getBoundingClientRect();
        return [e.className, r.left, r.top, r.right, r.bottom].map((v) => (typeof v === "number" ? Math.round(v) : v)).join(" ");
      }),
    );
  await drawEach(page);
  const moved: string[] = [];
  for (const label of names)
    for (const [i, lang] of [...LANGS, "en"].entries()) {
      // Another spelling of the same name each time: a fee once read is kept.
      const name = [...label].map((c, at) => ((i >> at) & 1 ? c.toUpperCase() : c)).join("");
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      const release = await page.evaluateHandle((command) => window.__dwFixture!.hold(command), read);
      await page.getByTestId("registration-name-field").fill("");
      await page.getByTestId("registration-name-field").fill(name);
      await expect(line).toHaveAttribute("data-fee-room", /0[.,]2/);
      await fontsReady(page);
      const waiting = await boxes();
      await release.evaluate((resume) => resume());
      await expect(line).not.toHaveAttribute("data-fee-room");
      const priced = await boxes();
      if (String(priced) !== String(waiting)) moved.push(`${lang} ${name}: ${waiting} → ${priced}`);
    }
  expect(moved).toEqual([]);
}

/** From the name step with a voted name typed: that step, the offer, Confirm (with the instant username, too) and its
 * Details. */
export async function walkVote(page: Page, press: (testId: string) => Promise<void>, instant = false) {
  await expect(page.getByTestId("registration-voting-info")).toBeVisible();
  await expect(page.getByTestId("registration-next")).toBeEnabled();
  await fitsEach(page, "registration-availability");
  await press("registration-next");
  await page.getByTestId("instant-offer").waitFor();
  await fitsEach(page, "instant-offer-create");
  await press(instant ? "instant-offer-create" : "instant-offer-decline");
  if (instant) {
    await expect(page.getByTestId("registration-next")).toBeEnabled();
    await fitsEach(page, "registration-instant-check");
    await press("registration-next");
    await expect(page.getByTestId("registration-confirm-instant")).toBeVisible();
  }
  await expect(page.getByTestId("registration-pay")).toBeEnabled();
  await fitsEach(page, "registration-confirm-contested");
  await press("registration-cost-details");
  await page.getByTestId("registration-cost-details-sheet").waitFor();
  await fitsEach(page);
}
