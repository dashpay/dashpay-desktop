import { expect, test, type Page } from "@playwright/test";
import jsQR from "jsqr";
import qrcode from "qrcode-generator";
import { SHIPPED_LOCALES } from "../src/i18n/locales";
import { fixtureUrl, openTransfer, sendFromDash, type Theme } from "./helpers";
import { askToSign, KEY_LIMITS_SHEET, TOKEN_NOTE_SHEET } from "./signSheets";
import { STATES } from "./sweepStates";

// A low window on a computer: today's smallest (920 × 600), and the 700 × 450 a zoomed window keeps at least. An ordinary
// payment is in view whole as it is authorized, no text gets smaller and no button lower for it, a form step's buttons
// stay on screen, a button that approves never stands over what it approves, and a code to scan is whole.

// A WebKit just started takes most of 30 s to get to a review.
test.slow();

const LOW = { width: 700, height: 450 };
const SMALLEST = { width: 920, height: 600 };
const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const LANGUAGES = ["en", ...SHIPPED_LOCALES.map((l) => l.tag)];

async function pay(page: Page, from: "any" | "dash", lang: string, theme: Theme = "light") {
  await page.goto(fixtureUrl("funded", theme, `&lang=${lang}`));
  await page.getByTestId("hero").waitFor();
  await page.keyboard.press("Control+2");
  if (from === "dash") await sendFromDash(page);
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("pay-amount").fill("0.5");
  await page.getByTestId("pay-continue").click();
  if (from === "any") await page.getByTestId("pay-route-go").click();
}

const PARTS = {
  any: ["pay-route-confirm-to", "pay-route-confirm-amount", "pay-route-fee", "pay-route-total", "grant-sheet-field", "grant-sheet-cancel", "grant-sheet-submit"],
  dash: ["pay-confirm-amount", "pay-confirm-address", "pay-confirm-fee", "pay-confirm-total", "pay-confirm-passphrase", "pay-confirm-cancel", "pay-confirm-send"],
} as const;

/** Each part: whether all of it can be seen where it stands, and the sizes that must not shrink. */
const read = (page: Page, ids: readonly string[]) =>
  page.evaluate((all) => {
    const body = document.querySelector(".sheet-body")!;
    const view = body.getBoundingClientRect();
    return all.map((id) => {
      const el = body.querySelector(`[data-testid="${id}"]`);
      if (!el) return { id, seen: false, type: 0, height: 0, width: 0 };
      const r = el.getBoundingClientRect();
      const points = [[r.left + 2, r.top + 2], [r.right - 2, r.bottom - 2], [(r.left + r.right) / 2, (r.top + r.bottom) / 2]];
      const over = points.every(([x, y]) => {
        const hit = document.elementFromPoint(x, y);
        return hit !== null && (el.contains(hit) || hit.contains(el));
      });
      const press = el.matches("button, input");
      return { id, seen: over && r.top >= view.top - 0.5 && r.bottom <= Math.min(view.bottom, innerHeight) + 0.5, type: parseFloat(getComputedStyle(el).fontSize), height: press ? Math.round(r.height) : 0, width: el.matches("button") ? Math.round(r.width) : 0 };
    });
  }, ids);

for (const from of ["any", "dash"] as const) {
  // Dark draws lines around its cards.
  for (const [lang, theme] of [...LANGUAGES.map((lang) => [lang, "light"] as const), ["en", "dark"] as const])
    test(`an ordinary payment from ${from === "any" ? "any balance" : "the Dash wallet"} is in view whole at 700 × 450, ${lang} ${theme}`, async ({ page }) => {
      await page.setViewportSize(LOW);
      await pay(page, from, lang, theme);
      await expect.poll(async () => (await read(page, PARTS[from])).filter((p) => !p.seen).map((p) => p.id)).toEqual([]);
      const field = page.getByTestId(PARTS[from][4]);
      await expect(field).toBeFocused();
      // Nothing to scroll: the fade that says so would cover the amount or the address.
      const body = page.locator(".sheet-body").last();
      expect(await body.evaluate((b) => b.scrollHeight - b.clientHeight)).toBeLessThanOrEqual(0);
      // With some pixels to spare, for a system that draws its text a little higher.
      await page.setViewportSize({ width: LOW.width, height: LOW.height - 5 });
      await expect.poll(() => body.evaluate((b) => b.scrollHeight - b.clientHeight)).toBeLessThanOrEqual(0);
      await expect(page.locator(".sheet-body[data-above]")).toHaveCount(0);
    });

  test(`the payment from ${from} is in view whole at every height between`, async ({ page }) => {
    await page.setViewportSize(LOW);
    await pay(page, from, "en", "dark");
    await expect(page.getByTestId(PARTS[from][4])).toBeFocused();
    const body = page.locator(".sheet-body").last();
    const short: string[] = [];
    for (const width of [700, 920])
      for (let height = 450; height <= 820; height += 10) {
        await page.setViewportSize({ width, height });
        const over = await body.evaluate((b) => new Promise<number>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done(b.scrollHeight - b.clientHeight)))));
        if (over > 0) short.push(`${width} × ${height}: ${over} px`);
      }
    expect(short).toEqual([]);
  });

  test(`a low window makes no text of the payment from ${from} smaller and no button lower, and today's smallest none narrower`, async ({ page }) => {
    const sizes: { id: string; type: number; height: number; width: number }[][] = [];
    for (const size of [{ width: 1280, height: 820 }, SMALLEST, LOW]) {
      await page.setViewportSize(size);
      await pay(page, from, "en");
      await expect(page.getByTestId(PARTS[from][4])).toBeFocused();
      sizes.push((await read(page, PARTS[from])).map(({ id, type, height, width }) => ({ id, type, height, width })));
    }
    expect(sizes[1]).toEqual(sizes[0]);
    // The passphrase step's two buttons stand side by side in the lowest window, as every sheet's do.
    const noWidth = (parts: (typeof sizes)[number]) => parts.map(({ id, type, height }) => ({ id, type, height }));
    expect(noWidth(sizes[2])).toEqual(noWidth(sizes[0]));
    for (const { id, width } of sizes[2].filter((part) => part.width > 0)) expect(width, id).toBeGreaterThanOrEqual(190);
  });
}

const ENDS: Record<string, string[]> = {
  "sheet-transfer": ["transfer-cancel", "transfer-continue"],
  "sheet-top-up": ["topup-cancel", "topup-next"],
  "sheet-withdraw": ["withdraw-cancel", "withdraw-next"],
  "sheet-governance-vote": ["vote-cancel", "vote-send"],
};
for (const [state, ids] of Object.entries(ENDS))
  for (const size of [SMALLEST, LOW])
    test(`${state}: its buttons stay in view at ${size.width} × ${size.height}, also scrolled`, async ({ page }) => {
      await page.setViewportSize(size);
      const { scenario, extra, go } = STATES[state];
      await page.goto(fixtureUrl(scenario, "light", extra ?? ""));
      await page.getByTestId("toolbar").waitFor();
      await go(page);
      const hidden = async () => (await read(page, ids)).filter((p) => !p.seen).map((p) => p.id);
      await expect.poll(hidden).toEqual([]);
      const body = page.locator(".sheet-body").last();
      await body.evaluate((b) => void (b.scrollTop = b.scrollHeight));
      await expect.poll(hidden).toEqual([]);
    });

const APPROVALS: Record<string, { button: string; go: (page: Page) => Promise<void> }> = {
  "an app's request with a warning about a key": {
    button: "sign-approve",
    go: async (page) => {
      await page.goto(fixtureUrl("dashpay-registered", "light"));
      await page.getByTestId("hero").waitFor();
      await askToSign(page, KEY_LIMITS_SHEET);
    },
  },
  "an app's request with a long note": {
    button: "sign-approve",
    go: async (page) => {
      await page.goto(fixtureUrl("dashpay-registered", "light"));
      await page.getByTestId("hero").waitFor();
      await askToSign(page, TOKEN_NOTE_SHEET);
    },
  },
  "a withdrawal": {
    button: "withdraw-go",
    go: async (page) => {
      const { scenario, go } = STATES["sheet-withdraw"];
      await page.goto(fixtureUrl(scenario, "light", "&lang=de"));
      await page.getByTestId("toolbar").waitFor();
      await go(page);
      await page.getByTestId("withdraw-next").click();
      await expect(page.getByTestId("withdraw-quote")).toBeVisible();
    },
  },
};
for (const [name, { button, go }] of Object.entries(APPROVALS))
  for (const size of [SMALLEST, LOW])
    test(`${name}: what approves it scrolls with it at ${size.width} × ${size.height}, never over it`, async ({ page }) => {
      await page.setViewportSize(size);
      await go(page);
      const moved = await page.getByTestId(button).evaluate((b) => {
        const body = b.closest(".sheet-body")!;
        body.scrollTop = 0;
        const top = b.getBoundingClientRect().top;
        body.scrollTop = body.scrollHeight;
        return { scrolled: body.scrollTop, by: top - b.getBoundingClientRect().top };
      });
      expect(moved.by).toBeCloseTo(moved.scrolled, 0);
      if (button === "sign-approve" || size === LOW) expect(moved.scrolled, "longer than its window").toBeGreaterThan(button === "sign-approve" ? 50 : 10);
    });

test("a window made lower hides neither the field in use nor a problem behind the buttons", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 820 });
  const { scenario, extra, go } = STATES["sheet-top-up"];
  await page.goto(fixtureUrl(scenario, "light", extra ?? ""));
  await page.getByTestId("toolbar").waitFor();
  await go(page);
  await page.getByTestId("topup-other").click();
  const field = page.getByTestId("topup-other-field");
  await field.click();
  await field.fill("0.07");
  for (const size of [SMALLEST, LOW]) {
    await page.setViewportSize(size);
    await expect.poll(async () => (await read(page, ["topup-other-field"]))[0].seen).toBe(true);
  }
  await page.setViewportSize({ width: 920, height: 820 });
  await field.fill("9000");
  const problem = page.locator(".topup-form > .form-problem");
  await expect(problem).not.toHaveText("");
  await page.getByTestId("topup-cancel").focus();
  await page.setViewportSize(LOW);
  const actions = page.locator(".sheet-actions.is-staying");
  await expect
    .poll(async () => {
      const [line, row] = [(await problem.boundingBox())!, (await actions.boundingBox())!];
      return row.y - (line.y + line.height);
    })
    .toBeGreaterThanOrEqual(0);
});

test("a problem that comes up in a form is not behind its buttons", async ({ page }) => {
  await page.setViewportSize(LOW);
  await page.goto(fixtureUrl("funded", "light"));
  await openTransfer(page, "coreToShielded");
  await page.getByTestId("transfer-amount").fill("9000");
  const line = page.getByTestId("transfer-fee");
  await expect(line).toHaveClass(/form-problem/);
  const actions = page.locator(".sheet-actions.is-staying");
  await expect.poll(async () => (await actions.boundingBox())!.y + 10 - ((await line.boundingBox())!.y + (await line.boundingBox())!.height)).toBeGreaterThanOrEqual(0);
});

for (const size of [SMALLEST, LOW])
  test(`the field for another amount is whole as it opens at ${size.width} × ${size.height}`, async ({ page }) => {
    await page.setViewportSize(size);
    const { scenario, extra, go } = STATES["sheet-top-up"];
    await page.goto(fixtureUrl(scenario, "light", extra ?? ""));
    await page.getByTestId("toolbar").waitFor();
    await go(page);
    await page.getByTestId("topup-other").click();
    await expect.poll(async () => (await read(page, ["topup-other-field", "topup-cancel", "topup-next"])).filter((p) => !p.seen).map((p) => p.id)).toEqual([]);
    await page.getByTestId("topup-other-field").fill("0.07");
    expect((await read(page, ["topup-other-field"]))[0].seen).toBe(true);
  });

test("a field the keyboard reaches is not behind the buttons", async ({ page }) => {
  await page.setViewportSize(LOW);
  const { scenario, extra, go } = STATES["sheet-top-up"];
  await page.goto(fixtureUrl(scenario, "light", extra ?? ""));
  await page.getByTestId("toolbar").waitFor();
  await go(page);
  const actions = page.locator(".sheet-actions").filter({ has: page.getByTestId("topup-next") });
  for (let i = 0; i < 8; i++) {
    await page.keyboard.press("Tab");
    await expect
      .poll(() =>
        actions.evaluate((foot) => {
          const at = document.activeElement!;
          return foot.contains(at) ? 0 : at.getBoundingClientRect().bottom - foot.getBoundingClientRect().top;
        }),
      )
      .toBeLessThanOrEqual(0);
  }
});

/** The fixture draws a pattern that stands for a code; this draws the real one, as dw-uri does: level L. */
async function realCodes(page: Page) {
  await page.exposeFunction("__matrix", (text: string) => {
    const code = qrcode(0, "L");
    code.addData(text, "Byte");
    code.make();
    const size = code.getModuleCount();
    return { size, modules: Array.from({ length: size * size }, (_, i) => code.isDark(Math.floor(i / size), i % size)) };
  });
  await page.evaluate(() => {
    const w = window as unknown as { __matrix: (text: string) => Promise<unknown>; __TAURI_INTERNALS__: { invoke: (c: string, a?: { text?: string }, o?: unknown) => Promise<unknown> } };
    const ipc = w.__TAURI_INTERNALS__;
    const invoke = ipc.invoke.bind(ipc);
    ipc.invoke = (c, a, o) => (c === "qr_matrix" ? w.__matrix(a!.text!) : invoke(c, a, o));
  });
}

/** What a camera reads from the screen's own pixels at 1×, each seen as 4 × 4 of the camera's. */
async function scan(page: Page, testId: string): Promise<string | null> {
  const png = (await page.getByTestId(testId).screenshot()).toString("base64");
  const { grey, side } = await page.evaluate(async (b64) => {
    const img = new Image();
    img.src = `data:image/png;base64,${b64}`;
    await img.decode();
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = img.naturalWidth * 4;
    const ctx = canvas.getContext("2d")!;
    ctx.imageSmoothingEnabled = false;
    ctx.scale(4, 4);
    ctx.drawImage(img, 0, 0);
    const { data } = ctx.getImageData(0, 0, canvas.width, canvas.width);
    let bytes = "";
    for (let i = 0; i < data.length; i += 4) bytes += String.fromCharCode(data[i + 1]);
    return { grey: btoa(bytes), side: canvas.width };
  }, png);
  const rgba = new Uint8ClampedArray(side * side * 4);
  Buffer.from(grey, "base64").forEach((v, i) => rgba.fill(v, i * 4, i * 4 + 3).fill(255, i * 4 + 3, i * 4 + 4));
  return jsQR(rgba, side, side)?.data ?? null;
}

for (const pool of ["dash", "shielded", "platform"] as const)
  test(`Receive's ${pool} code is whole and scans at 700 × 450`, async ({ page }) => {
    await page.setViewportSize(LOW);
    await page.goto(fixtureUrl("funded", "light"));
    await page.getByTestId("hero").waitFor();
    await realCodes(page);
    await page.keyboard.press("Control+3");
    if (pool !== "dash") await page.getByTestId(pool === "platform" ? "platform-receive-toggle" : "shielded-receive-open").click();
    const id = pool === "dash" ? "receive-qr" : `${pool}-receive-qr`;
    const code = page.getByTestId(id);
    await code.waitFor();
    const bar = (await page.getByTestId("status-bar").boundingBox())!;
    const box = (await code.boundingBox())!;
    expect(box.y + box.height).toBeLessThanOrEqual(bar.y);
    expect(box.width).toBeGreaterThanOrEqual(176);
    expect(await scan(page, id)).toMatch(pool === "dash" ? /^dash:y\w{33}$/ : /^(dash:)?tdash1\w+$/);
  });

test("a payment request with an amount, a label and the longest message scans at 700 × 450", async ({ page }) => {
  await page.setViewportSize(LOW);
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await realCodes(page);
  await page.keyboard.press("Control+3");
  await page.getByTestId("request-label").fill("Rent");
  await page.getByTestId("request-amount").fill("1234.56789012");
  await page.getByTestId("request-message").fill("x".repeat(160));
  await page.getByTestId("request-create").click();
  await page.getByTestId("request-qr").scrollIntoViewIfNeeded();
  expect(await scan(page, "request-qr")).toMatch(/^dash:y\w{33}\?amount=1234\.56789012&label=Rent&message=x{160}/);
});

test("a longer review still opens at its end, and shows that there is more above", async ({ page }) => {
  await page.setViewportSize(LOW);
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("hero").waitFor();
  await page.keyboard.press("Control+2");
  await sendFromDash(page);
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("pay-amount").fill("0.00001");
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("pay-confirm-fee-warning")).toBeVisible();
  await expect(page.locator(".sheet-body[data-above]")).toHaveCount(1);
  const ids = ["pay-confirm-fee-warning", "pay-confirm-total", ...PARTS.dash.slice(4)];
  await expect.poll(async () => (await read(page, ids)).filter((p) => !p.seen).map((p) => p.id)).toEqual([]);
  await expect(page.getByTestId("pay-confirm-passphrase")).toBeFocused();
});
