import { expect, test, type Page, type TestInfo } from "./base";
import { IDENTITY } from "../../src/fixture/dashpay";
import { TOKEN } from "../../src/fixture/tokens";
import { authorize, fixtureUrl, THEMES, trackPageErrors, type Theme } from "../helpers";
import { fromMore, horizontalOverflow, openPhone, settle } from "./phone";

// Profile ▸ Tokens on a phone, on the shared phone specs: the list a grouped card with Add token its
// last row; a token's sheet its balances, a Details row and its transfers on one left edge, the ids
// behind Details, each on one line with copy; a failed read one line and one Try again; Send on the
// amount row and its keypad; Cancel the header's × alone. `DW_SHOTS_DIR` writes each state.

const shots = process.env.DW_SHOTS_DIR;

async function shot(page: Page, info: TestInfo, theme: Theme, state: string) {
  if (!shots) return;
  await settle(page);
  await page.screenshot({ path: `${shots}/${info.project.name}-${theme}-${state}.png` });
}

async function openTokens(page: Page, scenario: string, theme: Theme) {
  const errors = trackPageErrors(page);
  await openPhone(page, scenario, theme);
  await fromMore(page, "profile");
  await page.getByTestId("profile-tokens-row").tap();
  return errors;
}

const SHIELDED_TO = "tdash1" + "q9".repeat(36);

/** The clipboard Paste reads holds `text`. */
async function clipboardHolds(page: Page, text: string) {
  await page.addInitScript((value) => {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText: async () => value, writeText: async () => {} } });
  }, text);
}

const row = (page: Page, token: string) => page.locator(`[data-testid=tokens-row][data-token="${token}"]`);
/** Where an element's text starts: its box's left edge past its padding. */
const left = (page: Page, selector: string) => page.locator(selector).first().evaluate((el) => el.getBoundingClientRect().left + parseFloat(getComputedStyle(el).paddingLeft));

for (const theme of THEMES) {
  test(`tokens ${theme}: the list is one grouped card, Add token its last row, no chip`, async ({ page }, info) => {
    const errors = await openTokens(page, "dashpay-tokens", theme);
    const group = page.getByTestId("tokens-group");
    await expect(group.getByTestId("tokens-row")).toHaveCount(3);
    await expect(group.getByTestId("tokens-add")).toBeVisible();
    await expect(row(page, TOKEN.loyalty)).not.toContainText("Added");
    await expect(page.locator(".identity-badge")).toHaveCount(0);
    await settle(page);
    const card = (await group.boundingBox())!;
    const add = (await page.getByTestId("tokens-add").boundingBox())!;
    expect(Math.abs(add.y + add.height - (card.y + card.height))).toBeLessThanOrEqual(1);
    expect(Math.abs(add.width - card.width)).toBeLessThanOrEqual(1);
    expect(await horizontalOverflow(page)).toEqual([]);
    await shot(page, info, theme, "tokens-list");

    await row(page, TOKEN.gem).tap();
    const sheet = page.getByTestId("token-sheet");
    await expect(sheet.getByTestId("token-shielded-balance")).toContainText("765.25");
    await expect(sheet.getByTestId("token-id")).toHaveCount(0);
    await expect(sheet.getByTestId("token-contract")).toHaveCount(0);
    await expect(sheet.getByTestId("token-decimals")).toHaveCount(0);
    await expect(sheet.getByTestId("token-close")).toBeHidden();
    await expect(sheet.getByTestId("tokens-transfer")).toHaveCount(3);
    await settle(page);
    const edge = await left(page, "[data-testid=token-sheet] .tokens-facts .ph-item-title");
    expect(Math.abs((await left(page, "[data-testid=token-sheet] .tokens-history-title")) - edge)).toBeLessThanOrEqual(1);
    expect(Math.abs((await left(page, "[data-testid=token-sheet] .tokens-transfer .profile-row-title")) - edge)).toBeLessThanOrEqual(1);
    expect(Math.abs((await left(page, "[data-testid=token-details] .details-sheet-row-label")) - edge)).toBeLessThanOrEqual(1);
    const who = sheet.getByTestId("tokens-transfer").first().locator(".address-line");
    const line = await who.evaluate((el) => parseFloat(getComputedStyle(el).lineHeight));
    expect((await who.boundingBox())!.height).toBeLessThan(line * 1.5);
    await shot(page, info, theme, "token-sheet");

    await sheet.getByTestId("token-details").tap();
    const details = page.getByTestId("token-details-sheet");
    await expect(details).toBeVisible();
    await settle(page);
    for (const id of ["token-identity-id", "token-id", "token-contract"]) {
      const value = details.getByTestId(id).locator(".address-line");
      await expect(value).toBeVisible();
      const height = (await value.boundingBox())!.height;
      expect(height, id).toBeLessThan(line * 1.5);
      await expect(details.getByTestId(id).getByRole("button", { name: /copy/i })).toBeVisible();
    }
    await expect(details.getByTestId("token-decimals")).toHaveText(/8/);
    await expect(details.getByTestId("token-listed")).toContainText("Default token");
    expect(await horizontalOverflow(page)).toEqual([]);
    await shot(page, info, theme, "token-details");
    expect(errors).toEqual([]);
  });

  test(`tokens ${theme}: a failed read is one line and one Try again the sheet's width`, async ({ page }, info) => {
    const errors = await openTokens(page, "dashpay-tokens-error", theme);
    const error = page.getByTestId("tokens-error");
    await expect(error.getByRole("alert")).toHaveText("Couldn't load tokens.");
    await expect(page.getByTestId("profile-tokens").getByRole("button")).toHaveCount(1);
    await expect(page.getByTestId("tokens-add")).toHaveCount(0);
    await settle(page);
    const retry = (await page.getByTestId("tokens-retry").boundingBox())!;
    expect(Math.abs(retry.width - (await error.boundingBox())!.width)).toBeLessThanOrEqual(1);
    await shot(page, info, theme, "tokens-error");
    expect(errors).toEqual([]);
  });

  for (const [scenario, listed] of [["dashpay-tokens", 3], ["dashpay-registered", 0]] as const) {
    test(`tokens ${theme}: a failed refresh with ${listed} listed keeps the list, says so with Try again, and Add still works`, async ({ page }) => {
      await page.clock.install();
      const errors = await openTokens(page, scenario, theme);
      await expect(page.getByTestId("tokens-row")).toHaveCount(listed);
      await page.evaluate(() => (window.__dwFixture!.world.tokens!.failBalances = true));
      await page.clock.runFor(31_000);
      await expect(page.getByTestId("profile-tokens")).toHaveAttribute("data-state", "error");
      await expect(page.getByTestId("tokens-error").getByRole("alert")).toHaveText("Couldn't load tokens.");
      await expect(page.getByTestId("tokens-row")).toHaveCount(listed);
      await expect(page.getByTestId("tokens-empty")).toHaveCount(listed === 0 ? 1 : 0);
      await expect(page.getByTestId("tokens-add")).toBeEnabled();
      await page.getByTestId("tokens-add").tap();
      await expect(page.getByTestId("token-add-sheet")).toBeVisible();
      await page.getByTestId("token-add-sheet-header").locator(".sheet-close").tap();
      await expect(page.getByTestId("token-add-sheet")).toHaveCount(0);

      await page.evaluate(() => (window.__dwFixture!.world.tokens!.failBalances = false));
      await page.getByTestId("tokens-retry").tap();
      await expect(page.getByTestId("tokens-error")).toHaveCount(0);
      await expect(page.getByTestId("profile-tokens")).toHaveAttribute("data-state", listed === 0 ? "empty" : "ready");
      await expect(page.getByTestId("tokens-row")).toHaveCount(listed);
      expect(errors).toEqual([]);
    });
  }

  test(`tokens ${theme}: send takes the recipient with Paste and the amount on the keypad; add has no hint`, async ({ page }, info) => {
    await clipboardHolds(page, SHIELDED_TO);
    const errors = await openTokens(page, "dashpay-tokens", theme);
    await row(page, TOKEN.gem).tap();
    await page.getByTestId("token-send").tap();
    const sheet = page.getByTestId("token-send-sheet");
    await expect(sheet.getByTestId("token-send-source")).toContainText("Shielded");
    await expect(sheet.locator("input[type=radio]")).toHaveCount(0);
    await expect(sheet.locator(".field-hint")).toHaveCount(0);
    await expect(sheet.getByTestId("token-send-paste")).toBeVisible();
    await expect(sheet.locator(".ph-amount-row").getByTestId("token-send-amount")).toBeVisible();
    await expect(sheet.getByRole("button", { name: "Cancel" })).toBeHidden();
    await shot(page, info, theme, "token-send");

    // A recipient being typed keeps its field: a valid start of an ID is not the whole ID.
    const recipient = page.getByTestId("token-send-recipient");
    await recipient.fill(SHIELDED_TO);
    await expect(recipient).toBeFocused();
    await expect(page.getByTestId("amount-keypad")).toHaveCount(0);
    await recipient.fill("");
    await sheet.getByTestId("token-send-paste").tap();
    await expect(recipient).toHaveValue(SHIELDED_TO);
    await expect(page.getByTestId("amount-keypad")).toBeVisible();
    // Paste is Send's in-field tool; out of focus, the pasted address is one line with its middle elided.
    const control = sheet.locator(".pay-recipient-control");
    const paste = sheet.getByTestId("token-send-paste");
    await expect(control.locator(".pay-recipient-tools .pay-recipient-tool.paste-button")).toHaveCount(1);
    const [box, tool] = [(await control.boundingBox())!, (await paste.boundingBox())!];
    expect(tool.x >= box.x && tool.x + tool.width <= box.x + box.width && tool.y >= box.y && tool.y + tool.height <= box.y + box.height).toBe(true);
    await expect(control.locator(".tokens-field-shown .address-line")).toBeVisible();
    await expect(control.locator(".address-line-head")).toHaveAttribute("data-cut", /…$/);
    for (const key of ["1", "0", "0"]) await page.getByTestId(`amount-key-${key}`).tap();
    await expect(page.getByTestId("token-send-amount")).toHaveValue("100");
    await expect(page.getByTestId("token-send-problem")).toHaveText("");
    await expect(page.getByTestId("token-send-review")).toBeEnabled();
    await shot(page, info, theme, "token-send-keypad");

    await page.getByTestId("token-send-source").tap();
    await page.getByTestId("token-send-source-sheet").getByRole("radio", { name: "Identity" }).tap();
    await expect(page.getByTestId("token-send-recipient")).toHaveAttribute("placeholder", "Identity ID");
    await page.getByTestId("token-send-recipient").fill(IDENTITY.bob);
    await page.getByTestId("token-send-review").tap();
    await expect(page.getByTestId("token-send-review-step")).toBeVisible();
    await page.getByTestId("token-send-sheet-header").locator(".sheet-close").tap();
    await page.getByTestId("token-sheet-header").locator(".sheet-close").tap();

    await page.getByTestId("tokens-add").tap();
    const add = page.getByTestId("token-add-sheet");
    await expect(add.locator(".field-hint")).toHaveCount(0);
    await expect(add.getByTestId("token-add-input")).toHaveAttribute("placeholder", "Token ID");
    await expect(add.getByTestId("token-add-cancel")).toBeHidden();
    await expect(add.locator(".pay-recipient-control .pay-recipient-tools").getByTestId("token-add-paste")).toBeVisible();
    await shot(page, info, theme, "token-add");
    expect(errors).toEqual([]);
  });
}

// The longest balance a token can hold, at 8 decimals and at Platform's most (16): every digit shows,
// at text size 1, 1.3 and the app's largest, 1.5.
const MOST = "18446744073709551615";
const FIGURES = [
  [8, "184,467,440,737.09551615"],
  [16, "1,844.6744073709551615"],
] as const;
for (const [decimals, shown] of FIGURES)
for (const scale of ["1", "1.3", "1.5"]) {
  test(`a token's longest balance at ${decimals} decimals shows whole at text size ${scale}`, async ({ page }, info) => {
    const errors = trackPageErrors(page);
    await openPhone(page, "dashpay-tokens", "light", `&textScale=${scale}`, info.project.name.startsWith("android") ? "android" : "ios");
    await page.evaluate(({ most, gem, decimals }) => {
      const t = window.__dwFixture!.world.tokens!;
      t.known[gem] = { ...t.known[gem], decimals };
      for (const identity of Object.keys(t.balances)) t.balances[identity][gem] = most;
      for (const walletId of Object.keys(t.shielded)) {
        t.shielded[walletId][gem] = most;
        t.reserved[walletId] = { ...t.reserved[walletId], [gem]: most };
      }
    }, { most: MOST, gem: TOKEN.gem, decimals });
    await fromMore(page, "profile");
    await page.getByTestId("profile-tokens-row").tap();
    await row(page, TOKEN.gem).tap();
    const sheet = page.getByTestId("token-sheet");
    await settle(page);
    const ids = ["token-shielded-balance", "token-reserved", "token-balance", "token-details"];
    for (const [i, id] of ids.entries()) {
      const fact = sheet.getByTestId(id);
      if (id !== "token-details") await expect(fact, id).toContainText(shown);
      // Every character of the figure is inside its row; the next row starts below it, and a tap on the
      // next row's label reaches that label, not this figure; the run holding the decimal point is on one
      // line (the last group stays with the decimals, or a short whole part with its point), and no
      // first line holds a lone group ("1,").
      const fit = await fact.evaluate((el, next) => {
        const after = next ? document.querySelector(`[data-testid="${next}"]`) : null;
        (after ?? el).scrollIntoView({ block: "center" });
        const row = el.getBoundingClientRect();
        const figure = el.querySelector("bdi");
        const box = figure?.getBoundingClientRect() ?? row;
        const label = after?.querySelector(".ph-item-title, .details-sheet-row-label");
        const at = label?.getBoundingClientRect();
        const hit = at ? document.elementFromPoint(at.left + at.width / 2, at.top + at.height / 2) : null;
        const decimals = figure ? [...figure.childNodes].find((n) => n.nodeType === Node.TEXT_NODE && n.textContent!.includes(".")) : null;
        let decimalsOnOneLine = true;
        if (decimals) {
          const range = document.createRange();
          range.selectNodeContents(decimals);
          decimalsOnOneLine = new Set([...range.getClientRects()].map((r) => Math.round(r.top))).size === 1;
        }
        const text = document.createRange();
        if (figure) text.selectNodeContents(figure);
        const glyphs = figure ? [...text.getClientRects()] : [];
        return {
          whole: !figure || figure.scrollWidth <= figure.clientWidth + 1,
          inside:
            box.left >= row.left - 1 && box.right <= row.right + 1 && box.top >= row.top - 1 && box.bottom <= row.bottom + 1 &&
            glyphs.every((g) => g.left >= box.left - 1 && g.right <= box.right + 1 && g.bottom <= row.bottom + 1),
          nextBelow: !after || after.getBoundingClientRect().top >= row.bottom - 1,
          nextLabelHit: !label || (!!hit && label.contains(hit)),
          decimalsOnOneLine,
          loneGroup: !!figure?.querySelector("br") && /^\d{1,3},$/.test(figure.firstChild?.textContent ?? ""),
        };
      }, ids[i + 1] ?? null);
      expect(fit, id).toEqual({ whole: true, inside: true, nextBelow: true, nextLabelHit: true, decimalsOnOneLine: true, loneGroup: false });
    }
    expect(await horizontalOverflow(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

// A Paste whose clipboard read answers after Review opened changes nothing: Review, the fee quote and
// the transfer all carry the recipient Review showed, whatever the late answer holds.
const LATE = [
  { name: "another valid Shielded address", source: "shielded", typed: SHIELDED_TO, late: "tdash1" + "x7".repeat(36) },
  { name: "text that is no address", source: "shielded", typed: SHIELDED_TO, late: "hello world" },
  { name: "the wallet's own identity", source: "identity", typed: IDENTITY.bob, late: IDENTITY.alice },
] as const;
for (const c of LATE)
  test(`a late Paste of ${c.name} after Review opens changes neither Review nor what is quoted and sent`, async ({ page }, info) => {
    await page.addInitScript(() => {
      const w = window as unknown as { __paste: (text: string) => void };
      Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText: () => new Promise<string>((resolve) => (w.__paste = resolve)), writeText: async () => {} } });
    });
    const errors = trackPageErrors(page);
    await openPhone(page, "dashpay-tokens", "light", "", info.project.name.startsWith("android") ? "android" : "ios");
    await page.evaluate(() => {
      const w = window as unknown as { __TAURI_INTERNALS__: { invoke: (cmd: string, args: unknown, opts: unknown) => Promise<unknown> }; __ipc: { cmd: string; args: unknown }[] };
      w.__ipc = [];
      const invoke = w.__TAURI_INTERNALS__.invoke;
      w.__TAURI_INTERNALS__.invoke = (cmd, args, opts) => {
        w.__ipc.push({ cmd, args: JSON.parse(JSON.stringify(args ?? null)) });
        return invoke(cmd, args, opts);
      };
    });
    await fromMore(page, "profile");
    await page.getByTestId("profile-tokens-row").tap();
    await row(page, TOKEN.gem).tap();
    await page.getByTestId("token-send").tap();
    if (c.source === "identity") {
      await page.getByTestId("token-send-source").tap();
      await page.getByTestId("token-send-source-sheet").getByRole("radio", { name: "Identity" }).tap();
    }
    await page.getByTestId("token-send-recipient").fill(c.typed);
    await page.getByTestId("token-send-amount").tap();
    for (const key of ["1", "0", "0"]) await page.getByTestId(`amount-key-${key}`).tap();
    await page.getByTestId("token-send-paste").tap();
    await page.getByTestId("token-send-review").tap();
    const review = page.getByTestId("token-send-review-step");
    const recipient = review.getByTestId("token-send-recipient-review");
    await expect(recipient).toContainText(c.typed);
    if (c.source === "identity") await expect(review.getByTestId("token-send-identity-review")).toContainText(IDENTITY.alice);
    await page.evaluate((text) => (window as unknown as { __paste: (t: string) => void }).__paste(text), c.late);
    if (c.source === "shielded") await expect(page.getByTestId("token-send-fee")).toContainText("tDASH");
    await page.waitForTimeout(300);
    await expect(recipient).toContainText(c.typed);
    await expect(recipient).not.toContainText(c.late);
    if (c.source === "identity") await expect(review.getByTestId("token-send-identity-review")).toContainText(IDENTITY.alice);
    await authorize(page, page.getByTestId("token-send-confirm"));
    await expect(page.getByTestId("token-send-success")).toBeVisible();
    const calls = await page.evaluate(() => (window as unknown as { __ipc: { cmd: string; args: unknown }[] }).__ipc.filter((x) => /^(shielded_token_quote|token_transfer)$/.test(x.cmd)));
    expect(calls.map((x) => x.cmd)).toEqual(c.source === "shielded" ? ["shielded_token_quote", "token_transfer"] : ["token_transfer"]);
    for (const x of calls) expect(JSON.stringify(x.args).match(/"recipient":"([^"]*)"/)?.[1], x.cmd).toBe(c.typed);
    expect(errors).toEqual([]);
  });

// A watch list as long as the engine allows, with more than one identity: on the wallet's tokens
// sheet (from Send and from Receive) the identity picker keeps its height and takes a tap; a token
// with the longest transfer history keeps its history's title.
async function crowd(page: Page) {
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    const dp = f.world.dashpay!;
    const main = dp.identities[0];
    for (let i = 0; i < 2; i++) dp.identities.push({ ...main, identity: main.identity.slice(0, -2) + "Z" + "ABCDEFGH"[i], isMain: false, mainName: null, names: [] });
    const t = f.world.tokens!;
    const wallet = Object.keys(t.shielded)[0] ?? Object.keys(t.added)[0];
    const alphabet = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    t.added[wallet] = [...(t.added[wallet] ?? []), ...Array.from({ length: 50 }, (_, i) => "Wat" + alphabet[i] + "chTokenFixture111111111111111111111111")];
    for (const [key, list] of Object.entries(t.history)) if (list.length) t.history[key] = Array.from({ length: 50 }, (_, i) => ({ ...list[i % list.length], id: `${list[i % list.length].id}-${i}` }));
  });
}

async function pickerTappable(page: Page) {
  const picker = page.getByTestId("wallet-tokens-identity");
  await expect(picker).toBeVisible();
  await settle(page);
  const box = (await picker.boundingBox())!;
  expect(box.height).toBeGreaterThanOrEqual(44);
  expect(box.height).toBeGreaterThanOrEqual((await picker.evaluate((el) => el.scrollHeight)) - 1);
  const hit = await picker.evaluate((el) => {
    const r = el.getBoundingClientRect();
    const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return !!at && el.contains(at);
  });
  expect(hit).toBe(true);
  await picker.tap();
  await expect(page.getByTestId("wallet-tokens-identity-sheet")).toBeVisible();
}

for (const scale of ["1", "1.3"])
  test(`at text size ${scale} a long watch list leaves the identity picker whole and tappable from Send, and Receive offers none; a long history keeps its title`, async ({ page }, info) => {
    test.slow(); // Three starts of the app, over lists of fifty.
    const errors = trackPageErrors(page);
    const os = info.project.name.startsWith("android") ? "android" : "ios";
    const extra = `&textScale=${scale}`;
    await openPhone(page, "dashpay-tokens", "light", extra, os);
    await crowd(page);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    // Tokens is one of Send's options on a phone (B2-26).
    await page.getByTestId("pay-options-fold").tap();
    await page.getByTestId("pay-options-tokens").tap();
    await expect(page.getByTestId("tokens-row")).toHaveCount(53);
    await pickerTappable(page);
    await page.getByTestId("wallet-tokens-identity-sheet-header").locator(".sheet-close").tap();
    // The list stands on the sheet's gutter, the picker's own.
    const [picker, list] = [(await page.getByTestId("wallet-tokens-identity").boundingBox())!, (await page.getByTestId("tokens-group").boundingBox())!];
    expect(Math.abs(list.x - picker.x)).toBeLessThanOrEqual(1);
    expect(Math.abs(list.width - picker.width)).toBeLessThanOrEqual(1);

    await openPhone(page, "dashpay-tokens", "light", extra, os);
    await crowd(page);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "receive" }));
    const open = page.getByTestId("shielded-receive-open");
    if (!(await open.isVisible())) await page.getByTestId("receive-kind-more").tap();
    await open.tap();
    // A phone's Receive ▸ Shielded says nothing about tokens (B2-03): the picker is Send's.
    await expect(page.getByTestId("shielded-receive-address-text")).toBeVisible();
    await expect(page.getByTestId("page-receive")).not.toContainText(/token/i);

    await openPhone(page, "dashpay-tokens", "light", extra, os);
    await crowd(page);
    await fromMore(page, "profile");
    await page.getByTestId("profile-tokens-row").tap();
    await row(page, TOKEN.gem).tap();
    await expect(page.getByTestId("tokens-transfer")).toHaveCount(50);
    const sheet = page.getByTestId("token-sheet");
    for (const part of [".tokens-facts", ".tokens-history-title", ".tokens-history"]) {
      const el = sheet.locator(part);
      await el.scrollIntoViewIfNeeded();
      const fit = await el.evaluate((e) => ({ box: e.getBoundingClientRect().height, content: e.scrollHeight }));
      expect(fit.box, part).toBeGreaterThanOrEqual(fit.content - 1);
      expect(fit.box, part).toBeGreaterThan(10);
    }
    expect(errors).toEqual([]);
  });

// A phone-sized window with no app keypad (a narrow desktop window): the amount is the ordinary field. The
// phone projects' user agent would make it a phone, keypad and all: this one is a desktop browser's.
test.describe("a narrow desktop window", () => {
  test.use({ userAgent: "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36" });
  test("in a compact window without the app's keypad the amount field shows what is typed", async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("dashpay-tokens", "light"));
    await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
    await fromMore(page, "profile");
    await page.getByTestId("profile-tokens-row").click();
    await row(page, TOKEN.gem).click();
    await page.getByTestId("token-send").click();
    const amount = page.getByTestId("token-send-amount");
    await amount.fill("100");
    await expect(amount).toHaveValue("100");
    const box = (await amount.boundingBox())!;
    expect(box.height).toBeGreaterThanOrEqual(30);
    expect(box.width).toBeGreaterThanOrEqual(60);
    expect(await amount.evaluate((el) => el.scrollWidth <= el.clientWidth + 1 && getComputedStyle(el).color !== "rgba(0, 0, 0, 0)" && getComputedStyle(el).fontSize !== "0px")).toBe(true);
    await expect(page.getByTestId("amount-keypad")).toHaveCount(0);
    expect(errors).toEqual([]);
  });
});

test("phone Back from token Review returns to the filled Send form instead of closing Send (#2447)", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page, "dashpay-tokens", "light");
  await fromMore(page, "profile");
  await page.getByTestId("profile-tokens-row").tap();
  await row(page, TOKEN.gem).tap();
  await page.getByTestId("token-send").tap();
  await page.getByTestId("token-send-source").tap();
  await page.getByTestId("token-send-source-sheet").getByRole("radio", { name: "Identity" }).tap();
  await page.getByTestId("token-send-recipient").fill(IDENTITY.bob);
  await page.getByTestId("token-send-amount").fill("2.5");
  await page.getByTestId("token-send-review").tap();
  await expect(page.getByTestId("token-send-review-step")).toBeVisible();
  // System Back returns from Review to the filled form instead of closing Send.
  await page.goBack();
  await expect(page.getByTestId("token-send-review-step")).toHaveCount(0);
  await expect(page.getByTestId("token-send-recipient")).toHaveValue(IDENTITY.bob);
  await expect(page.getByTestId("token-send-amount")).toHaveValue("2.5");
  expect(errors).toEqual([]);
});

test("token Review shows the source and sending identity (#2439)", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page, "dashpay-tokens", "light");
  await fromMore(page, "profile");
  await page.getByTestId("profile-tokens-row").tap();
  await row(page, TOKEN.gem).tap();
  await page.getByTestId("token-send").tap();
  await page.getByTestId("token-send-source").tap();
  await page.getByTestId("token-send-source-sheet").getByRole("radio", { name: "Identity" }).tap();
  await page.getByTestId("token-send-recipient").fill(IDENTITY.bob);
  await page.getByTestId("token-send-amount").fill("2.5");
  await page.getByTestId("token-send-review").tap();
  const review = page.getByTestId("token-send-review-step");
  await expect(review.getByTestId("token-send-source-review")).toContainText("Identity");
  await expect(review.getByTestId("token-send-identity-review")).toContainText(IDENTITY.alice);
  expect(errors).toEqual([]);
});

test("token transfers at text size 1.5 keep the counterparty ID readable when amounts have 16 decimals (#2453)", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openPhone(page, "dashpay-tokens", "light", "&textScale=1.5");
  await page.evaluate((gem) => {
    const t = (window as unknown as { __dwFixture: { world: { tokens: { known: Record<string, { decimals: number }>; history: Record<string, { kept: boolean; transfers: { id: string; direction: string; amount: string; counterparty: string; publicNote: string | null; createdAtMs: number | null }[] }> } } } }).__dwFixture.world.tokens;
    t.known[gem] = { ...t.known[gem], decimals: 16 };
    t.history[gem] = {
      kept: true,
      transfers: [
        { id: "t-long", direction: "sent", amount: "25000000000", counterparty: "8G7mN9pQ2rS4tU6vW8xY1zA3bC5dE7fG9hJ2CXV2DYiN", publicNote: null, createdAtMs: 1_760_000_000_000 },
      ],
    };
  }, TOKEN.gem);
  await fromMore(page, "profile");
  await page.getByTestId("profile-tokens-row").tap();
  await row(page, TOKEN.gem).tap();
  const transfer = page.getByTestId("tokens-transfer").first();
  await expect(transfer).toBeVisible();
  const fit = await transfer.evaluate((el) => {
    const rowBox = el.getBoundingClientRect();
    const addr = el.querySelector(".address-line")?.getBoundingClientRect();
    return { rowW: rowBox.width, addrW: addr?.width ?? 0 };
  });
  expect(fit.addrW).toBeGreaterThan(fit.rowW * 0.6);
  expect(errors).toEqual([]);
});
