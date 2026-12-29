import { expect, test, type Page } from "./base";
import { openPhone, settle, tab } from "./phone";

// iOS's accessibility frames do not follow a CSS transform on an ancestor: VoiceOver and Switch
// Control then hit the wrong control. Controls at rest sit under no transform, and Home's
// shortcuts' accessible boxes are side by side inside their card.

async function underTransform(page: Page): Promise<string[]> {
  await page.evaluate(() => Promise.all(document.getAnimations().filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished.catch(() => undefined))));
  return page.evaluate(() => {
    const out = new Set<string>();
    const moved = (cs: CSSStyleDeclaration) => (cs.transform !== "none" && cs.transform !== "matrix(1, 0, 0, 1, 0, 0)") || cs.translate !== "none" || (cs.scale !== "none" && cs.scale !== "1");
    for (const el of document.querySelectorAll<HTMLElement>("button, a[href], input, [role=button], [role=tab], [role=link], [role=switch]")) {
      if (!el.getClientRects().length || el.closest("[inert], [aria-hidden=true]")) continue;
      for (let a = el.parentElement; a && a !== document.body; a = a.parentElement)
        if (moved(getComputedStyle(a))) {
          out.add(`${el.dataset.testid ?? el.textContent?.trim().slice(0, 24)} under .${a.className}`);
          break;
        }
    }
    return [...out];
  });
}

for (const os of ["ios", "android"] as const) {
  test(`${os}: Home's shortcuts have their own accessible boxes, side by side in the card`, async ({ page }) => {
    await openPhone(page, "funded", "light", "&safeTop=47&safeBottom=34", os);
    await settle(page);
    // Home's balance rows may still arrive and move the card: measure once it has stopped moving.
    const where = () => page.getByTestId("shortcut-card").evaluate((el) => new Promise<number>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done(el.getBoundingClientRect().y)))));
    let last = await where();
    await expect.poll(async () => last === (last = await where())).toBe(true);
    const card = (await page.getByTestId("shortcut-card").boundingBox())!;
    const boxes = [];
    for (const name of ["Receive", "Send", "Scan", "Transfer"]) {
      const box = (await page.getByTestId("shortcut-card").getByRole("button", { name, exact: true }).boundingBox())!;
      expect(box.x).toBeGreaterThanOrEqual(card.x);
      expect(box.x + box.width).toBeLessThanOrEqual(card.x + card.width + 0.5);
      expect(box.y).toBeGreaterThanOrEqual(card.y);
      boxes.push(box);
    }
    for (let i = 1; i < boxes.length; i++) expect(boxes[i].x).toBeGreaterThanOrEqual(boxes[i - 1].x + boxes[i - 1].width - 0.5);
    expect(await underTransform(page)).toEqual([]);
  });

  test(`${os}: no control on a main tab or the money sheet sits under a transform`, async ({ page }) => {
    await openPhone(page, "funded", "light", "&safeTop=47&safeBottom=34", os);
    await settle(page);
    for (const name of ["activity", "contacts", "more", "home"] as const) {
      await tab(page, name);
      await settle(page);
      expect(await underTransform(page), name).toEqual([]);
    }
    await page.getByTestId("tab-money").tap();
    await expect(page.getByTestId("money-sheet")).toBeVisible();
    expect(await underTransform(page), "money sheet").toEqual([]);
  });
}
