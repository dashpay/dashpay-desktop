import { expect, test, type Page } from "@playwright/test";
import { SHIPPED_LOCALES } from "../src/i18n/locales";
import { fixtureUrl } from "./helpers";
import { PAYEE } from "./wallet";

// The payment review in the smallest window, and in the lowest one zooming leaves (#3409): whatever its length, the passphrase, Cancel and Send are whole in view with
// Total above them, from the first frame on and in one place, whether the payment policy is read before the sheet has
// settled or long after. Left to the browser, the field's focus scrolled WebKit's review to one of two places, one of
// them with both buttons below the window's edge.

// A WebKit just started takes most of 30 s to get to a review.
test.slow();

const IDS = ["pay-confirm-total", "pay-confirm-passphrase", "pay-confirm-cancel", "pay-confirm-send"];
type Frame = { top: number; places: Record<string, [number, number] | null>; hidden: string[] };

/** From now on, every frame that shows the review: how far it is scrolled, where Total, the field and the buttons are,
 * and which of them are not whole on screen with nothing over them. */
const record = (page: Page) =>
  page.evaluate((ids) => {
    const w = window as unknown as { __review: Frame[]; __read: () => void };
    w.__review = [];
    w.__read = () => {
      const body = document.querySelector('[data-testid="pay-confirm"] .sheet-body');
      if (body) {
        const view = body.getBoundingClientRect();
        const places: Frame["places"] = {};
        const hidden: string[] = [];
        for (const id of ids) {
          const el = document.querySelector(`[data-testid="${id}"]`);
          const r = el?.getBoundingClientRect();
          places[id] = r && r.height > 0 ? [Math.round(r.top), Math.round(r.bottom)] : null;
          if (!el || !r || r.height === 0) continue;
          const over = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
          if (r.top < view.top - 0.5 || r.bottom > Math.min(view.bottom, innerHeight) + 0.5 || !over || !el.contains(over)) hidden.push(id);
        }
        w.__review.push({ top: Math.round(body.scrollTop), places, hidden });
      }
    };
    const frame = () => (w.__read(), requestAnimationFrame(frame));
    requestAnimationFrame(frame);
  }, IDS);
/** The frames so far, and last the sheet as it stands now: a busy WebKit may draw no frame for seconds. */
const frames = (page: Page) =>
  page.evaluate(() => {
    const w = window as unknown as { __review: Frame[]; __read: () => void };
    w.__read();
    return w.__review;
  });

/** Total, the field and both buttons are there, and whole on screen. */
const expectWhole = (f: Frame, what = "") => {
  expect(IDS.filter((id) => !f.places[id]), `${what}: there`).toEqual([]);
  expect(f.hidden, `${what}: whole on screen`).toEqual([]);
};

/** The foot closes the sheet, so nothing shows under it, and where the review ends it stands as far under the facts as the
 * form's parts from each other. */
const foot = (page: Page) =>
  page.evaluate(() => {
    const el = document.querySelector<HTMLElement>(".pinned-foot")!;
    const body = el.closest(".sheet-body")!.getBoundingClientRect();
    const above = el.previousElementSibling!.getBoundingClientRect();
    const box = el.getBoundingClientRect();
    const first = el.querySelector("label, p, .loading-state, .dash-button")!.getBoundingClientRect();
    return { under: Math.round(body.bottom - box.bottom), sides: [Math.round(box.left - body.left), Math.round(body.right - box.right)], gap: Math.round(first.top - above.bottom), formGap: parseFloat(getComputedStyle(el.parentElement!).rowGap) };
  });

/** Whether what scrolls behind the foot shows through it. */
const paint = (page: Page) =>
  page.locator(".pinned-foot").evaluate((el) => {
    const { backgroundColor: c, boxShadow } = getComputedStyle(el);
    if (c === "rgba(0, 0, 0, 0)" && boxShadow === "none") return "clear";
    return /^rgb\(/.test(c) && boxShadow !== "none" ? "solid" : `${c} ${boxShadow}`;
  });

/** A merchant's payment request, the longest review, opened from its link. */
async function request(page: Page) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill(`dash:${PAYEE}?amount=9&r=https://shop.example/pr/1042`);
  await page.getByTestId("open-uri-open").click();
  await page.getByTestId("pay-request").waitFor();
  return page.getByTestId("pay-request-review");
}

/** Three people paid at once. */
async function many(page: Page) {
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(PAYEE);
  await page.getByTestId("pay-amount").fill("0.5");
  for (const [i, to] of ["yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV", "yeRZBWYfeNE4yVUHV4ZLs83Ppn9aMRH57A"].entries()) {
    await page.getByTestId("pay-add-recipient").click();
    await page.getByTestId(`pay-more-${i + 2}-address`).fill(to);
    await page.getByTestId(`pay-more-${i + 2}-amount`).fill("1");
  }
  await page.getByTestId("pay-fee-line").waitFor();
  return page.getByTestId("pay-continue");
}

for (const height of [600, 450]) for (const [name, open] of [["a merchant's request", request], ["three people paid", many]] as const)
  for (const rule of ["at once", "after the sheet has settled"] as const)
    test(`${name}, ${height} high, the policy read ${rule}: the passphrase and the buttons stand in view, and never move`, async ({ page }) => {
      await page.setViewportSize({ width: 920, height });
      await page.goto(fixtureUrl("funded", "light"));
      await page.getByTestId("toolbar").waitFor();
      const review = await open(page);
      if (rule !== "at once") await page.evaluate(() => void ((window as unknown as { __release: () => void }).__release = window.__dwFixture!.hold("payment_authentication" as never)));
      await record(page);
      await review.click();
      if (rule !== "at once") {
        await page.getByTestId("pay-confirm-policy").waitFor();
        await page.waitForTimeout(700);
        await page.evaluate(() => (window as unknown as { __release: () => void }).__release());
      }
      await expect(page.getByTestId("pay-confirm-passphrase")).toBeFocused();
      // WebKit scrolls to a focused field some time later.
      await page.waitForTimeout(1500);
      const seen = await frames(page);
      const size = await page.locator('[data-testid="pay-confirm"] .sheet-body').evaluate((b) => b.scrollHeight - b.clientHeight);
      if (height === 450) expect(size, "the review is longer than its window").toBeGreaterThan(20);
      expect([...new Set(seen.flatMap((f) => f.hidden))], "in some frame not whole on screen").toEqual([]);
      const withField = seen.filter((f) => f.places["pay-confirm-passphrase"]);
      expect(new Set(withField.map((f) => JSON.stringify(f.places))).size, `one place: ${JSON.stringify([...new Set(withField.map((f) => f.top))])}`).toBe(1);
      expect(withField[0].top, "at its end").toBe(Math.round(size));
      const at = await foot(page);
      expect(at, "the foot closes the sheet, the form's gap under the facts").toEqual({ under: 0, sides: [0, 0], gap: at.formGap, formGap: at.formGap });
    });

// The languages with the longest words, and the one written from the right.
for (const { tag } of SHIPPED_LOCALES.filter((l) => ["de", "ru", "pl", "ar"].includes(l.tag)))
  test(`in ${tag}, the passphrase, the buttons and Total stand in view, with room for the facts`, async ({ page }) => {
    await page.setViewportSize({ width: 920, height: 600 });
    await page.goto(fixtureUrl("funded", "light", `&lang=${tag}`));
    await page.getByTestId("toolbar").waitFor();
    await (await request(page)).click();
    await expect(page.getByTestId("pay-confirm-passphrase")).toBeFocused();
    await page.waitForTimeout(1200);
    await record(page);
    expectWhole((await frames(page)).at(-1)!);
    const { room, cut } = await page.locator(".pinned-foot").evaluate((el) => ({
      room: el.getBoundingClientRect().top - el.closest(".sheet-body")!.getBoundingClientRect().top,
      cut: [...el.querySelectorAll<HTMLElement>(".dash-button, label, p")].filter((e) => e.scrollWidth > e.clientWidth + 1 && !e.classList.contains("sr-only")).map((e) => e.textContent),
    }));
    expect(room, "px of the facts above the foot").toBeGreaterThan(150);
    expect(cut, "words past their box").toEqual([]);
  });

test("the facts scroll behind the buttons, and a scroll of the user's stays", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 600 });
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("toolbar").waitFor();
  await (await request(page)).click();
  await expect(page.getByTestId("pay-confirm-passphrase")).toBeFocused();
  const body = page.locator('[data-testid="pay-confirm"] .sheet-body');
  const send = await page.getByTestId("pay-confirm-send").boundingBox();
  // Who is paid is scrolled out above: what is cut there fades out, so it does not look like the beginning.
  const fades = () => body.evaluate((b) => getComputedStyle(b).maskImage !== "none");
  expect(await fades(), "more above").toBe(true);
  // Drawn again, and longer, after the scroll and before the browser tells of it.
  const top = await body.evaluate(async (b) => {
    const field = b.querySelector<HTMLInputElement>('input[type="password"]')!;
    const facts = b.querySelector<HTMLElement>(".detail-list")!;
    b.scrollTop = 0;
    facts.style.paddingBottom = "24px";
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(field, "d");
    field.dispatchEvent(new InputEvent("input", { bubbles: true }));
    await new Promise((r) => setTimeout(r, 300));
    const at = b.scrollTop;
    b.scrollTop = b.scrollHeight;
    return at;
  });
  expect(top, "the user's scroll wins").toBe(0);
  await expect.poll(() => paint(page)).toBe("clear");
  await body.hover();
  await page.mouse.wheel(0, -2000);
  await expect.poll(() => body.evaluate((b) => b.scrollTop)).toBe(0);
  await expect.poll(fades, "the beginning").toBe(false);
  // The request's expiry counts down: the review is drawn again every second.
  await page.waitForTimeout(2200);
  expect(await body.evaluate((b) => b.scrollTop), "where the user left it").toBe(0);
  await expect(page.getByTestId("pay-confirm-amount")).toBeInViewport({ ratio: 1 });
  expect(await page.getByTestId("pay-confirm-send").boundingBox(), "Send keeps its place").toEqual(send);
  const over = await page.getByTestId("pay-confirm-send").evaluate((b) => { const r = b.getBoundingClientRect(); return b.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)); });
  expect(over, "nothing over Send").toBe(true);
  expect(await foot(page), "nothing shows under the foot").toMatchObject({ under: 0, sides: [0, 0] });
  expect(await paint(page), "the facts do not show through the foot").toBe("solid");
  await page.mouse.wheel(0, 2000);
  await expect.poll(() => paint(page), "nothing is behind the foot").toBe("clear");
});

test("back at the end in the same instant a line comes, the review shows that line", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 600 });
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("toolbar").waitFor();
  await (await request(page)).click();
  await expect(page.getByTestId("pay-confirm-passphrase")).toBeFocused();
  await expect.poll(() => paint(page)).toBe("clear");
  const body = page.locator('[data-testid="pay-confirm"] .sheet-body');
  await body.hover();
  await page.mouse.wheel(0, -2000);
  await expect.poll(() => paint(page)).toBe("solid");
  // Drawn again, and longer, after the scroll and before the browser tells of it.
  const left = await body.evaluate(async (b) => {
    const field = b.querySelector<HTMLInputElement>('input[type="password"]')!;
    b.scrollTop = b.scrollHeight;
    b.querySelector<HTMLElement>(".detail-list")!.style.paddingBottom = "48px";
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(field, "d");
    field.dispatchEvent(new InputEvent("input", { bubbles: true }));
    await new Promise((r) => setTimeout(r, 300));
    return b.scrollHeight - b.clientHeight - b.scrollTop;
  });
  expect(left, "px behind the buttons").toBeLessThanOrEqual(1);
  expect(await paint(page)).toBe("clear");
});

test("a window made smaller and larger again under an open review keeps its buttons and Total in view", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 1000 });
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("toolbar").waitFor();
  await (await many(page)).click();
  await expect(page.getByTestId("pay-confirm-passphrase")).toBeFocused();
  const body = page.locator('[data-testid="pay-confirm"] .sheet-body');
  const room = () => body.evaluate((b) => [b.scrollHeight - b.clientHeight, b.scrollHeight - b.clientHeight - b.scrollTop].map(Math.round));
  expect((await room())[0], "it fits a large window").toBe(0);
  const inView = async (what: string) => {
    await record(page);
    expectWhole((await frames(page)).at(-1)!, what);
  };
  await page.setViewportSize({ width: 920, height: 450 });
  await expect.poll(async () => (await room())[0], "too long for the small one").toBeGreaterThan(20);
  await expect.poll(async () => (await room())[1], "at its end").toBe(0);
  await inView("in the small window");
  expect(await paint(page)).toBe("clear");
  // Scrolled up by the user, then all of it fits: nothing is behind the foot any more.
  await body.hover();
  await page.mouse.wheel(0, -2000);
  await expect.poll(() => paint(page)).toBe("solid");
  await page.setViewportSize({ width: 1280, height: 1000 });
  await expect.poll(() => paint(page), "all of it fits again").toBe("clear");
  await inView("in the large window");
  await page.setViewportSize({ width: 920, height: 450 });
  await expect.poll(async () => { const [size, left] = await room(); return size > 20 && left === 0; }, "at its end again").toBe(true);
  // Narrower than the app lets a window be: the phone's layout, with nothing of the window's left on it.
  await expect(page.locator(".sheet-body[data-above]")).toHaveCount(1);
  await page.setViewportSize({ width: 600, height: 600 });
  await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
  await expect(page.locator(".pinned-foot, .sheet-body[data-above]")).toHaveCount(0);
});

test("Details takes the focus in view, never behind the buttons", async ({ page }, info) => {
  await page.setViewportSize({ width: 920, height: 600 });
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("toolbar").waitFor();
  await (await request(page)).click();
  await expect(page.getByTestId("pay-confirm-passphrase")).toBeFocused();
  await page.waitForTimeout(1200);
  await page.locator('[data-testid="pay-confirm"] .sheet-body').evaluate((b) => void (b.scrollTop = 0));
  await expect.poll(() => paint(page)).toBe("solid");
  await page.keyboard.press(info.project.name === "webkit" ? "Alt+Shift+Tab" : "Shift+Tab");
  const details = page.getByTestId("pay-confirm-details");
  await expect(details).toBeFocused();
  await expect.poll(async () => { const [d, f] = [await details.boundingBox(), await page.locator(".pinned-foot").boundingBox()]; return d!.y + d!.height <= f!.y + 1; }, "above the buttons").toBe(true);
});

test("Details opens over the review and closes again: the passphrase and the buttons keep their place, in view", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 600 });
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("toolbar").waitFor();
  await (await request(page)).click();
  await expect(page.getByTestId("pay-confirm-passphrase")).toBeFocused();
  await page.waitForTimeout(1200);
  await record(page);
  const places = async () => (await frames(page)).at(-1)!;
  const before = await places();
  expectWhole(before);
  await page.getByTestId("pay-confirm-details").click();
  const sheet = page.getByTestId("pay-confirm-details-sheet");
  await expect(sheet).toBeVisible();
  await page.waitForTimeout(600);
  expect((await places()).places, "under Details").toEqual(before.places);
  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
  await page.waitForTimeout(600);
  const after = await places();
  expectWhole(after, "Details closed");
  expect(after.places).toEqual(before.places);
});
