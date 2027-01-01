import { expect, test, type Locator, type Page } from "@playwright/test";
import { fixtureUrl, sendFromDash } from "./helpers";
import { PAYEE } from "./wallet";

// Pay's Confirm payment sheet covers the Pay page, its sticky footer included (#1923): on a laptop
// window the whole sheet, its button row and the passphrase field show, and a click on Send reaches
// Send. The shell is inert behind a sheet, so a press passes through the footer even where the footer
// paints over the sheet: what shows is checked by pixels, with the footer and without it.

const WINDOWS = [
  { width: 1280, height: 800 },
  { width: 1280, height: 720 },
] as const;

const PROMPTS = [
  { prompt: "with the passphrase prompt", scenario: "funded", passphrase: true },
  { prompt: "without the passphrase prompt", scenario: "unencrypted", passphrase: false },
] as const;

const FOOTER = ".pay-panel > .pay-footer";

async function openConfirm(page: Page, scenario: string) {
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.5");
  await page.getByTestId("pay-fee-line").waitFor();
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-send")).toBeEnabled();
  await expect(page.locator(FOOTER)).toBeVisible();
}

/** The window's pixels over `target`'s box, `insetX` in from each side (clear of rounded corners),
 * then whether they change when `layer` is hidden. */
async function changesWithout(page: Page, target: Locator, layer: string, insetX = 0): Promise<boolean> {
  const box = (await target.boundingBox())!;
  const clip = { x: Math.floor(box.x + insetX), y: Math.floor(box.y), width: Math.ceil(box.width - 2 * insetX), height: Math.ceil(box.height) };
  const shot = () => page.screenshot({ clip, animations: "disabled", caret: "hide" });
  const shown = await shot();
  await page.locator(layer).evaluate((el: HTMLElement) => (el.style.visibility = "hidden"));
  const hidden = await shot();
  await page.locator(layer).evaluate((el: HTMLElement) => (el.style.visibility = ""));
  return !shown.equals(hidden);
}

/** Scrolls `target` into the sheet's view, then where it is laid out (inside the window and inside
 * the sheet body that scrolls it), what a press at its centre reaches, and whether the Pay footer
 * paints over any of it. */
async function shown(page: Page, target: Locator) {
  await target.scrollIntoViewIfNeeded();
  const at = await target.evaluate((el) => {
    const box = el.getBoundingClientRect();
    const body = el.closest(".sheet-body")!.getBoundingClientRect();
    const x = box.left + box.width / 2;
    const y = box.top + box.height / 2;
    const hit = document.elementFromPoint(x, y);
    return {
      inWindow: box.top >= 0 && box.left >= 0 && box.bottom <= window.innerHeight && box.right <= window.innerWidth,
      inBody: box.top >= body.top && box.bottom <= body.bottom,
      centreHit: hit === null ? "nothing" : el.contains(hit) ? "self" : (hit.getAttribute("class") ?? hit.tagName),
      centre: { x, y },
    };
  });
  return { ...at, underFooter: await changesWithout(page, target, FOOTER) };
}

const IN_FULL = { inWindow: true, inBody: true, centreHit: "self", underFooter: false };

for (const size of WINDOWS) {
  test.describe(`${size.width}×${size.height}`, () => {
    test.use({ viewport: size });

    for (const { prompt, scenario, passphrase } of PROMPTS) {
      test(`Confirm payment ${prompt} shows its whole button row above the Pay footer, and Send takes a click`, async ({ page }) => {
        await openConfirm(page, scenario);
        const field = page.getByTestId("pay-confirm-passphrase");
        await expect(field).toHaveCount(passphrase ? 1 : 0);
        if (passphrase) {
          expect(await shown(page, field), "the passphrase field").toMatchObject(IN_FULL);
          await field.fill("demo");
        }
        for (const id of ["pay-confirm-cancel", "pay-confirm-details"]) {
          expect(await shown(page, page.getByTestId(id)), id).toMatchObject(IN_FULL);
        }
        const send = await shown(page, page.getByTestId("pay-confirm-send"));
        expect(send, "Send").toMatchObject(IN_FULL);
        expect(await changesWithout(page, page.getByTestId("pay-confirm"), FOOTER, 32), "the footer paints over the sheet").toBe(false);

        await page.mouse.click(send.centre.x, send.centre.y);
        await expect(page.getByTestId("pay-result-sent")).toBeVisible();
      });
    }

    test("the scrim dims the Pay footer like the rest of the page", async ({ page }) => {
      await openConfirm(page, "funded");
      expect(await changesWithout(page, page.locator(FOOTER), ".sheet-scrim", 32)).toBe(true);
    });
  });
}
