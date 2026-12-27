import { expect, test, type Page } from "./base";
import { trackPageErrors } from "../helpers";
import { horizontalOverflow, openPhone, settle } from "./phone";
import { decodeQr } from "./qr";

// Receive on a phone: a code another phone reads (decoded here from a screenshot), a payment said once
// on the code and then a fresh address, the address that copies on a tap, kinds shown only when the
// wallet uses them, and requests as rows that open a sheet with Share and Remove.

async function phoneApis(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as { __clip: string; __shared: unknown[] };
    w.__clip = "";
    w.__shared = [];
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { readText: async () => w.__clip, writeText: async (t: string) => void (w.__clip = t) },
    });
    navigator.share = async (data) => void w.__shared.push(data);
  });
}

async function openReceive(page: Page, scenario = "fiat-testnet-dash-only", theme: "light" | "dark" = "light") {
  await phoneApis(page);
  await openPhone(page, scenario, theme);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-receive").tap();
  await page.getByTestId("receive-qr").waitFor();
}

const address = async (page: Page) => (await page.getByTestId("receive-address").textContent())!.replace(/\s/g, "");

for (const theme of ["light", "dark"] as const)
  test(`the code reads back as the address's payment link, Dash mark and all (${theme})`, async ({ page }) => {
    await openReceive(page, "fiat-testnet-dash-only", theme);
    await expect(page.locator('[data-testid="receive-qr"] .qr-mark')).toHaveCount(1);
    expect(await decodeQr(page, "receive-qr")).toBe(`dash:${await address(page)}`);
  });

test("a payment is said once, on the code, then a fresh address takes its place", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openReceive(page);
  const before = await address(page);
  await page.evaluate(`window.__dwFixture.receivePayment(150000000, undefined, ${JSON.stringify(before)}, "live")`);
  const moment = page.getByTestId("receive-moment");
  await expect(moment).toBeVisible();
  await expect(moment).toContainText("Payment received");
  await expect(moment).toContainText("1.50");
  await expect(page.getByTestId("receive-moment-fiat")).toBeVisible();
  // The shell's toast does not say it again over the page.
  await expect(page.locator(".toast")).toHaveCount(0);
  await expect(page.getByTestId("receive-watching")).toHaveCount(0);
  await expect(moment).toHaveCount(0, { timeout: 15_000 });
  expect(await address(page)).not.toBe(before);
  await expect(page.getByTestId("receive-watching")).toBeVisible();
  expect(await decodeQr(page, "receive-qr")).toBe(`dash:${await address(page)}`);
  expect(errors).toEqual([]);
});

test("an engine that still names the paid address: the phone asks for the next one itself", async ({ page }) => {
  await openReceive(page);
  const paid = await address(page);
  const calls = () => page.evaluate(`window.__dwFixture.calls.filter((c) => c === "next_receive_address").length`) as Promise<number>;
  // The payment, then an engine that keeps the paid address as its current one.
  await page.evaluate(`window.__dwFixture.receivePayment(150000000, undefined, ${JSON.stringify(paid)}, "live")`);
  await page.evaluate(() => {
    const f = (window as unknown as { __dwFixture: { world: { launch: { network: { dirName: string } }; wallets: { summary: { walletId: string }; receive: { firstUnused: number } }[] }; emit(e: unknown): void } }).__dwFixture;
    const w = f.world.wallets[0];
    w.receive.firstUnused -= 1;
    f.emit({ kind: "historyChanged", network: f.world.launch.network.dirName, walletId: w.summary.walletId, txids: [] });
  });
  await expect(page.getByTestId("receive-moment")).toBeVisible();
  expect(await calls()).toBe(0);
  await expect(page.getByTestId("receive-moment")).toHaveCount(0, { timeout: 15_000 });
  expect(await calls()).toBe(1);
  expect(await address(page)).not.toBe(paid);
  expect(await decodeQr(page, "receive-qr")).toBe(`dash:${await address(page)}`);
});

test("a payment while another screen shows still comes as a toast", async ({ page }) => {
  await openReceive(page);
  const to = await address(page);
  await page.getByTestId("compact-back").tap();
  await page.evaluate(`window.__dwFixture.receivePayment(150000000, undefined, ${JSON.stringify(to)}, "live")`);
  await expect(page.locator(".toast")).toContainText("Received 1.50");
});

test("the address copies on a tap and says so in place", async ({ page }) => {
  await openReceive(page);
  const shown = await address(page);
  const button = page.getByTestId("receive-copy-address");
  const share = page.getByTestId("receive-share");
  await settle(page);
  const gap = async () => (await share.boundingBox())!.y - (await button.boundingBox())!.y;
  const before = { height: (await button.boundingBox())!.height, gap: await gap() };
  await button.tap();
  // Said in place: the check on the line, and the live line beside it for a screen reader.
  await expect(button.getByTestId("copied")).toBeVisible();
  await expect(page.getByTestId("receive-copy-address-status")).toHaveText("Copied");
  expect(await page.evaluate(() => (window as unknown as { __clip: string }).__clip)).toBe(shown);
  // The answer replaces the hint: nothing under it moves.
  expect({ height: (await button.boundingBox())!.height, gap: await gap() }).toEqual(before);
});

test("Share is the one primary and sends the payment link", async ({ page }) => {
  await openReceive(page);
  await expect(page.getByTestId("receive-copy-uri")).toHaveCount(0);
  await page.getByTestId("receive-share").tap();
  const shared = await page.evaluate(() => (window as unknown as { __shared: { text: string }[] }).__shared);
  expect(shared.map((s) => s.text)).toEqual([`dash:${await address(page)}`]);
  expect(await horizontalOverflow(page)).toEqual([]);
});

test("A wallet that never used Shielded can still receive to it", async ({ page }) => {
  await openReceive(page);
  await expect(page.getByTestId("shielded-receive-open")).toBeEnabled();
  await page.getByTestId("shielded-receive-open").tap();
  await expect(page.getByTestId("shielded-receive-qr")).toBeVisible();
  // A Shielded address takes a payment request as every pool's does.
  await expect(page.getByTestId("request-fold")).toBeVisible();
});

test("New address shows another address at once", async ({ page }) => {
  await openReceive(page);
  const before = await address(page);
  await page.getByTestId("receive-new-address").tap();
  await expect.poll(() => address(page)).not.toBe(before);
});

test("New address on Shielded shows another address at once", async ({ page }) => {
  await openReceive(page);
  await page.getByTestId("shielded-receive-open").tap();
  const shown = page.getByTestId("shielded-receive-address-text");
  await expect(shown).toBeVisible();
  const before = (await shown.textContent())!;
  await page.getByTestId("shielded-receive-new-address").tap();
  await expect(shown).not.toHaveText(before);
  expect(await horizontalOverflow(page)).toEqual([]);
});

test("a request is a row that opens its code, Share and Remove; both state its amount to the duff", async ({ page }) => {
  await openReceive(page);
  await page.getByTestId("request-fold").tap();
  await page.getByTestId("request-amount").tap();
  for (const k of "0.12345678") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("request-create").tap();
  await expect(page.getByTestId("request-ask")).toContainText("0.12345678");
  await expect(page.getByTestId("request-share")).toBeVisible();
  await page.goBack();
  const row = page.locator('[data-testid^="request-show-"]');
  await expect(row).toHaveCount(1);
  await expect(row).toContainText("0.12345678");
  await row.tap();
  const remove = page.locator('[data-testid^="request-remove-"]');
  await remove.tap();
  await expect(page.getByTestId("request-sheet")).toHaveCount(0);
  await expect(row).toHaveCount(0);
  await expect(page.getByTestId("requests")).toBeHidden();
});

test("Send: setting a recipient moves nothing above the keypad; a tap right after lands on From", async ({ page }) => {
  await phoneApis(page);
  await openPhone(page, "fiat-testnet-dashpay");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").waitFor();
  await settle(page);
  const from = page.getByTestId("pay-from-fold");
  const amount = page.getByTestId("pay-amount");
  const at = async () => ({ from: (await from.boundingBox())!.y, amount: (await amount.boundingBox())!.y });
  const before = await at();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  // At once, while the keypad docks, and once it is up: the same place.
  expect(await at()).toEqual(before);
  await from.tap();
  await expect(page.getByTestId("pay-from-fold-sheet")).toBeVisible();
  await page.goBack();
  await expect(page.getByTestId("pay-from-fold-sheet")).toHaveCount(0);
  await amount.tap();
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  await settle(page);
  expect(await at()).toEqual(before);
});

test("Send: the picked recipient is a row with its kind; its clear button is a round ✕ named for screen readers only", async ({ page }) => {
  await phoneApis(page);
  await openPhone(page, "fiat-testnet-dashpay");
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  const clear = page.getByTestId("pay-recipient-clear");
  await expect(clear).toHaveAccessibleName(/Clear recipient/);
  await expect(clear).toHaveText("");
  const box = (await clear.boundingBox())!;
  expect(Math.round(box.width)).toBe(Math.round(box.height));
  expect(Math.round(box.width)).toBeGreaterThanOrEqual(44);
  await expect(page.getByTestId("pay-recipient-kind")).toHaveText("Dash address");
  await clear.tap();
  await expect(page.getByTestId("pay-recipient-chip")).toHaveCount(0);
});

/** The elided address line against whole characters of its own face: `whole` is n characters' box
 * (one `nch` box, so one rounding to layout units, never n), `next` one character more, `advance`
 * the face's true advance from the text metrics. */
async function addressLineFit(page: Page) {
  const line = page.locator(".page-receive .address-line").first();
  await line.waitFor();
  return line.evaluate((el) => {
    const box = (chars: number) => {
      const probe = document.createElement("span");
      probe.style.cssText = `position:absolute;visibility:hidden;width:${chars}ch`;
      el.appendChild(probe);
      const w = probe.getBoundingClientRect().width;
      probe.remove();
      return w;
    };
    const width = el.getBoundingClientRect().width;
    const n = Math.floor((width + 0.05) / box(1));
    const ctx = document.createElement("canvas").getContext("2d")!;
    ctx.font = getComputedStyle(el).font;
    const head = el.firstElementChild as HTMLElement;
    return { width, n, whole: box(n), next: box(n + 1), advance: ctx.measureText("0").width, half: 0.5 / devicePixelRatio, elided: head.scrollWidth > head.clientWidth };
  });
}

/** Flush: the line is n whole characters and the hair the rule adds for rounding (0.5 px), within
 * half a device pixel, and never a character more. */
function expectFlush(fit: Awaited<ReturnType<typeof addressLineFit>>) {
  expect(fit.elided).toBe(true);
  expect(fit.n).toBeGreaterThan(10);
  expect(fit.width - fit.whole, `${fit.width} against ${fit.n}ch = ${fit.whole}`).toBeGreaterThanOrEqual(-fit.half);
  expect(fit.width - fit.whole, `${fit.width} against ${fit.n}ch = ${fit.whole}`).toBeLessThanOrEqual(0.5 + fit.half);
  expect(fit.width).toBeLessThan(fit.next);
}

test("An elided address ends flush against its tail: the line is a whole number of characters wide", async ({ page }) => {
  await openReceive(page, "fiat-testnet");
  await page.getByTestId("platform-receive-toggle").tap();
  expectFlush(await addressLineFit(page));
});

test("the address line is flush in a face whose character is no whole number of layout units", async ({ page }) => {
  await openReceive(page, "fiat-testnet");
  await page.getByTestId("platform-receive-toggle").tap();
  // Liberation Mono's 0.6 em advance is 7.95 px at 13.25 px: 0.88 of a 1/64 px over a layout unit, so a 1ch box
  // falls short by more each character, as DejaVu Sans Mono's 7.83 px at 13 px does.
  await page.addStyleTag({ content: '.page-receive .address-line { font-family: "Liberation Mono", "DejaVu Sans Mono", monospace !important; font-size: 13.25px !important; }' });
  const fit = await addressLineFit(page);
  expect(Math.abs(fit.advance * 64 - Math.round(fit.advance * 64)), `advance ${fit.advance} px`).toBeGreaterThan(0.01);
  expectFlush(fit);
});
