import { expect, test, type Page } from "@playwright/test";
import jsQR from "jsqr";
import qrcode from "qrcode-generator";
import { SHIPPED_LOCALES } from "../src/i18n/locales";
import { fixtureUrl, sendFromDash } from "./helpers";
import { STATES } from "./sweepStates";

// A low window on a computer: today's smallest (920 × 600), and the 700 × 450 a zoomed window keeps at least. An ordinary
// payment is in view whole as it is authorized, no text or button gets smaller for it, a sheet's last buttons stay on
// screen, and a code to scan is whole.

const LOW = { width: 700, height: 450 };
const SMALLEST = { width: 920, height: 600 };
const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const LANGUAGES = ["en", ...SHIPPED_LOCALES.map((l) => l.tag)];

async function pay(page: Page, from: "any" | "dash", lang: string) {
  await page.goto(fixtureUrl("funded", "light", `&lang=${lang}`));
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
      if (!el) return { id, seen: false, type: 0, height: 0 };
      const r = el.getBoundingClientRect();
      const points = [[r.left + 2, r.top + 2], [r.right - 2, r.bottom - 2], [(r.left + r.right) / 2, (r.top + r.bottom) / 2]];
      const over = points.every(([x, y]) => {
        const hit = document.elementFromPoint(x, y);
        return hit !== null && (el.contains(hit) || hit.contains(el));
      });
      const press = el.matches("button, input");
      return { id, seen: over && r.top >= view.top - 0.5 && r.bottom <= Math.min(view.bottom, innerHeight) + 0.5, type: parseFloat(getComputedStyle(el).fontSize), height: press ? Math.round(r.height) : 0 };
    });
  }, ids);

for (const from of ["any", "dash"] as const) {
  for (const lang of LANGUAGES)
    test(`an ordinary payment from ${from === "any" ? "any balance" : "the Dash wallet"} is in view whole at 700 × 450, ${lang}`, async ({ page }) => {
      await page.setViewportSize(LOW);
      await pay(page, from, lang);
      await expect.poll(async () => (await read(page, PARTS[from])).filter((p) => !p.seen).map((p) => p.id)).toEqual([]);
      const field = page.getByTestId(PARTS[from][4]);
      await expect(field).toBeFocused();
    });

  test(`a low window makes no text or button of the payment from ${from} smaller`, async ({ page }) => {
    const sizes: unknown[] = [];
    for (const size of [{ width: 1280, height: 820 }, SMALLEST, LOW]) {
      await page.setViewportSize(size);
      await pay(page, from, "en");
      await expect(page.getByTestId(PARTS[from][4])).toBeFocused();
      sizes.push((await read(page, PARTS[from])).map(({ id, type, height }) => ({ id, type, height })));
    }
    expect(sizes[1]).toEqual(sizes[0]);
    expect(sizes[2]).toEqual(sizes[0]);
  });
}

const ENDS: Record<string, string[]> = {
  "sheet-transfer": ["transfer-cancel", "transfer-continue"],
  "sheet-top-up": ["topup-cancel", "topup-next"],
  "sheet-edit-profile": ["edit-profile-cancel", "edit-profile-save"],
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

test("a field the keyboard reaches is not behind the buttons", async ({ page }) => {
  await page.setViewportSize(LOW);
  const { scenario, extra, go } = STATES["sheet-edit-profile"];
  await page.goto(fixtureUrl(scenario, "light", extra ?? ""));
  await page.getByTestId("toolbar").waitFor();
  await go(page);
  const actions = page.locator(".sheet-actions").filter({ has: page.getByTestId("edit-profile-save") });
  // Under the soft edge above the buttons nothing is hidden yet.
  const EDGE = 10;
  for (let i = 0; i < 8; i++) {
    await page.keyboard.press("Tab");
    await expect
      .poll(() =>
        actions.evaluate((foot) => {
          const at = document.activeElement!;
          return foot.contains(at) ? 0 : at.getBoundingClientRect().bottom - foot.getBoundingClientRect().top;
        }),
      )
      .toBeLessThanOrEqual(EDGE);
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
