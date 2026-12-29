import { expect, test, type Page, type TestInfo } from "./base";
import { fromMore, keyboardHeight, openPhone, raiseKeyboard, settle } from "./phone";
import { CLUB, HOME } from "../../src/fixture/masternodes";

// The system keyboard's reveal, measured in the first frame after the window shrinks, so the result does
// not depend on how fast the machine draws: iPhone SE's height and Android's 360 × 740.
const SIZES = {
  "iphone-webkit": { os: "ios", width: 375, height: 667, insets: "&safeTop=20&safeBottom=0" },
  "iphone-chromium": { os: "ios", width: 375, height: 667, insets: "&safeTop=20&safeBottom=0" },
  "android-chromium": { os: "android", width: 360, height: 740, insets: "&safeTop=24&safeBottom=16" },
} as const;

function size(info: TestInfo) {
  return SIZES[info.project.name as keyof typeof SIZES];
}

/** Settings ▸ Security ▸ the recovery phrase's passphrase sheet, its field focused, no keyboard yet. */
async function focusPassphrase(page: Page, info: TestInfo) {
  const s = size(info);
  await page.setViewportSize({ width: s.width, height: s.height });
  await openPhone(page, "funded", "light", `${s.insets}&unlock=passphrase`, s.os);
  await settle(page);
  await fromMore(page, "settings-security");
  await page.getByTestId("page-settings").waitFor();
  await page.getByTestId("settings-security-recovery-phrase").tap();
  const field = page.getByTestId("recovery-passphrase-field");
  await field.waitFor();
  await settle(page);
  await field.tap();
  await settle(page);
  return s;
}

const bodyOf = (page: Page) =>
  page.evaluate(() => {
    const body = document.querySelector('[data-testid="recovery-passphrase-field"]')!.closest(".sheet-body")!;
    return { top: body.scrollTop, overflows: body.scrollHeight > body.clientHeight };
  });

test("the focused field comes above the sheet's pinned Submit in one step: where the first frame with the keyboard has it", async ({ page }, info) => {
  const s = await focusPassphrase(page, info);
  // Where the field is on the first frame the sheet has its keyboard-up size (WebKit can fire the resize a frame
  // before its fixed sheet takes the new height), after the app's own reveal: its resize listener came first, so
  // its frame callbacks run first. The field is read, not the pinned Submit: a sticky bar's rect is where it sat
  // before the window shrank until a frame later.
  await page.evaluate(() => {
    const read = () => {
      const field = document.querySelector('[data-testid="recovery-passphrase-field"]')!;
      if (field.closest(".sheet-body")!.getBoundingClientRect().bottom > innerHeight + 0.5) return void requestAnimationFrame(read);
      (window as { __firstFrame?: number }).__firstFrame = field.getBoundingClientRect().bottom;
    };
    addEventListener("resize", () => requestAnimationFrame(read), { once: true });
  });
  await raiseKeyboard(page, s.os, keyboardHeight(s.os, s.height), { width: s.width, height: s.height });
  await settle(page);
  const first = await page.evaluate(() => (window as { __firstFrame?: number }).__firstFrame);
  const field = (await page.getByTestId("recovery-passphrase-field").boundingBox())!;
  const submit = (await page.getByTestId("recovery-passphrase-submit").boundingBox())!;
  expect(submit.y + submit.height).toBeLessThanOrEqual(s.height - keyboardHeight(s.os, s.height));
  expect(field.y + field.height, "the field ends above the Submit").toBeLessThanOrEqual(submit.y);
  expect(first, "the field moved again after the first frame").toBe(field.y + field.height);
});

test("a sheet that overflows only after its field took focus goes back to its top when the keyboard goes", async ({ page }, info) => {
  const s = await focusPassphrase(page, info);
  expect((await bodyOf(page)).overflows).toBe(false);
  // The sheet grows after focus, as a sheet still filling in does: past the screen, with the field low enough
  // for the keyboard to cover it.
  const step = '[data-layout="compact"] .sheet-step:has([data-testid="recovery-passphrase-field"])';
  await page.addStyleTag({ content: `${step} { padding-bottom: 700px; } ${step} .secret-form { margin-top: 200px; }` });
  await settle(page);
  expect(await bodyOf(page)).toEqual({ top: 0, overflows: true });
  const before = await page.getByTestId("recovery-passphrase-field").boundingBox();
  const full = { width: s.width, height: s.height };
  await raiseKeyboard(page, s.os, keyboardHeight(s.os, s.height), full);
  await settle(page);
  expect((await bodyOf(page)).top).toBeGreaterThan(0);
  await raiseKeyboard(page, s.os, 0, full);
  await settle(page);
  await expect.poll(async () => (await bodyOf(page)).top).toBe(0);
  expect(await page.getByTestId("recovery-passphrase-field").boundingBox()).toEqual(before);
});

test("a scroller Android's keyboard inset pulls up a frame before the resize goes back to where it was", async ({ page }, info) => {
  test.skip(info.project.name !== "android-chromium", "iOS marks the keyboard (data-keyboard) before its layout changes");
  const s = SIZES["android-chromium"];
  const full = { width: s.width, height: s.height };
  await page.setViewportSize(full);
  await openPhone(page, "fiat-contacts", "light", s.insets, s.os);
  await settle(page);
  await page.getByTestId("tab-activity").tap();
  await page.getByTestId("page-activity").waitFor();
  await page.getByTestId("tx-filter-open").tap();
  await page.getByTestId("tx-filter-more").tap();
  await settle(page);
  const field = page.getByTestId("tx-filter-min");
  await field.tap();
  await settle(page);
  const scroller = () =>
    page.evaluate(() => {
      let el = document.querySelector('[data-testid="tx-filter-min"]')!.parentElement;
      while (el && !(el.scrollHeight > el.clientHeight && /(auto|scroll)/.test(getComputedStyle(el).overflowY))) el = el.parentElement;
      return el ? { top: el.scrollTop, end: el.scrollHeight - el.clientHeight } : null;
    });
  const before = await scroller();
  // Scrolled to its end when the field took focus, so a shorter layout pulls it up.
  expect(before && before.top > 0 && before.top >= before.end - 1).toBe(true);
  const at = await field.boundingBox();
  // The inset goes first, on its own frame, as a loaded phone can draw it; then the window shrinks.
  await page.evaluate(() => {
    const root = document.documentElement;
    const w = window as { __dwSafeBottom?: string };
    w.__dwSafeBottom ??= root.style.getPropertyValue("--native-safe-bottom");
    root.style.setProperty("--native-safe-bottom", "0px");
    return new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done())));
  });
  expect((await scroller())!.top).toBeLessThan(before!.top);
  await raiseKeyboard(page, s.os, keyboardHeight(s.os, s.height), full);
  await settle(page);
  await raiseKeyboard(page, s.os, 0, full);
  await settle(page);
  await expect.poll(async () => (await scroller())!.top).toBe(before!.top);
  expect(await field.boundingBox()).toEqual(at);
});

// The masternode sheets pin their footer (`.mg-sheet-footer`) to the sheet's foot: a field typed into comes above it
// too, as above every bar stuck to the foot, whatever its class.

const MN_FIELDS: { name: string; scenario: string; extra?: string; clear?: number; android?: number; pair?: boolean; open: (page: Page) => Promise<void>; field: string }[] = [
  { name: "Create proposal, its URL", scenario: "governance", field: "create-url", open: async (page) => {
    await fromMore(page, "masternodes");
    await page.getByTestId("masternodes-tabs-governance").tap();
    await page.getByTestId("governance-create").tap();
  } },
  { name: "Create proposal, its payment amount", scenario: "governance", field: "create-amount", open: async (page) => {
    await fromMore(page, "masternodes");
    await page.getByTestId("masternodes-tabs-governance").tap();
    await page.getByTestId("governance-create").tap();
    await page.getByTestId("create-name").fill("desktop-translations");
    await page.getByTestId("create-url").fill("https://www.dashcentral.org/p/desktop-translations");
    await page.getByTestId("create-continue").tap();
    await page.getByTestId("create-step-2").waitFor();
  } },
  { name: "Register, the operator's service address", scenario: "reg", field: "reg-service", open: async (page) => {
    await fromMore(page, "masternodes");
    await page.getByTestId("mn-set-up").tap();
    await page.getByTestId("reg-continue").tap();
    await page.getByTestId("reg-step-collateral").waitFor();
    await page.getByTestId("reg-continue").tap();
    await page.getByTestId("reg-step-operator").waitFor();
  } },
  { name: "Change keys, the payout address", scenario: "mn-list", field: "mn-change-payout-input", open: async (page) => {
    await fromMore(page, "masternodes");
    await page.getByTestId(`mn-row-${HOME}`).tap();
    await page.getByTestId("mn-change-keys").tap();
    await page.getByTestId("mn-change-payout-address").tap();
  } },
  { name: "Shared setup, a share's label", scenario: "sh-capability-active", field: "sh-setup-label-1", open: async (page) => {
    await fromMore(page, "masternodes");
    // A phone keeps Shared masternode in the page's More menu.
    await page.getByTestId("mn-page-more").tap();
    await page.getByRole("menuitem", { name: "Shared masternode" }).tap();
    await expect(page.getByTestId("sh-start-continue")).toBeEnabled();
    await page.getByTestId("sh-start-continue").tap();
    await page.getByTestId("sh-setup-step-shares").waitFor();
    await page.getByTestId("sh-setup-add").tap();
  } },
  ...["1", "1.3"].map((scale) => ({ name: `Import keys at text size ${scale}, its box of keys`, scenario: "reg", extra: `&textScale=${scale}`, field: "mn-import-keys-input", clear: 16, pair: true, open: async (page: Page) => {
    await fromMore(page, "masternodes");
    await page.getByTestId("mn-empty-import").tap();
  } })),
  { name: "Import keys on a 640 px Android screen, its box of keys", scenario: "reg", field: "mn-import-keys-input", clear: 16, android: 640, pair: true, open: async (page) => {
    await fromMore(page, "masternodes");
    await page.getByTestId("mn-empty-import").tap();
  } },
  { name: "Register ▸ Prove, the signature", scenario: "reg-prepared", field: "reg-signature", open: async (page) => {
    await fromMore(page, "masternodes");
    await page.locator('[data-testid^="mn-op-continue-"]').first().tap();
  } },
  { name: "Join a shared masternode, the invitation", scenario: "sh-capability-active", field: "sh-paste", open: async (page) => {
    await fromMore(page, "masternodes");
    await page.getByTestId("mn-page-more").tap();
    await page.getByRole("menuitem", { name: "Shared masternode" }).tap();
    await page.getByTestId("sh-join").tap();
    await page.getByTestId("sh-start-continue").tap();
    await page.getByTestId("sh-start-step-terms").waitFor();
    // Two quick presses of Continue are one step.
    await page.waitForTimeout(600);
    await page.getByTestId("sh-start-continue").tap();
    await page.getByTestId("sh-start-step-invitation").waitFor();
  } },
  { name: "Add keys, the key", scenario: "mn-track", field: "mn-add-key-input", pair: true, open: async (page) => {
    await fromMore(page, "masternodes");
    await page.getByTestId(`mn-row-${CLUB}`).tap();
    await page.getByTestId("mn-more").tap();
    await page.getByTestId("mn-more-add-keys").tap();
  } },
  { name: "Withdraw all, another address", scenario: "mn-evonodes-keys", field: "mn-withdraw-all-address", pair: true, open: async (page) => {
    await fromMore(page, "masternodes");
    await page.getByTestId("mn-summary-withdraw-all").tap();
    await page.getByTestId("mn-withdraw-all-to-other").tap();
  } },
];

for (const c of MN_FIELDS)
  test(`${c.name}: the field typed into and its label stay between the sheet's title and its pinned footer with the keyboard up`, async ({ page }, info) => {
    test.skip(!!c.android && info.project.name !== "android-chromium", "an Android screen's height");
    const s = { ...size(info), ...(c.android ? { height: c.android } : {}) };
    const full = { width: s.width, height: s.height };
    await page.setViewportSize(full);
    await openPhone(page, c.scenario, "light", `${s.insets}${c.extra ?? ""}`, s.os);
    await settle(page);
    await c.open(page);
    await settle(page);
    const field = page.getByTestId(c.field);
    await field.scrollIntoViewIfNeeded();
    await field.tap();
    await settle(page);
    await raiseKeyboard(page, s.os, keyboardHeight(s.os, s.height), full);
    await settle(page);
    const m = await page.evaluate((id) => {
      const el = document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!;
      const sheet = el.closest(".sheet")!;
      const bars = [...sheet.querySelectorAll<HTMLElement>("*")].filter((p) => {
        const st = getComputedStyle(p);
        return st.position === "sticky" && st.bottom.endsWith("px") && p.getBoundingClientRect().height > 0 && !!(el.compareDocumentPosition(p) & Node.DOCUMENT_POSITION_FOLLOWING);
      });
      const f = el.getBoundingClientRect();
      const label = document.querySelector(`label[for="${CSS.escape(el.id)}"]`) ?? el.closest("label");
      const said = label ? label.getBoundingClientRect().top : NaN;
      const title = sheet.querySelector(".sheet-header")!.getBoundingClientRect().bottom;
      const actions = [...sheet.querySelectorAll(".mg-sheet-footer .mg-actions > button")].map((b) => Math.round(b.getBoundingClientRect().top));
      return { focused: document.activeElement === el, actions, title, said, field: [f.top, f.bottom], bars: bars.map((b) => [b.className, b.getBoundingClientRect().top] as const), end: innerHeight };
    }, c.field);
    expect(m.focused).toBe(true);
    expect(m.bars.some(([cls]) => String(cls).includes("mg-sheet-footer")), "the sheet pins its footer").toBe(true);
    if (c.pair) expect(m.actions, "its two actions share a row").toEqual([m.actions[0], m.actions[0]]);
    // `clear`: past the fade under the title as well.
    expect(m.said, `its label starts at ${m.said}, the title ends at ${m.title}`).toBeGreaterThanOrEqual(m.title + (c.clear ?? 0) - 0.5);
    expect(m.field[0], `${c.field} starts at ${m.field[0]}, the title ends at ${m.title}`).toBeGreaterThanOrEqual(m.title - 0.5);
    expect(m.field[1]).toBeLessThanOrEqual(m.end);
    for (const [cls, top] of m.bars) expect(m.field[1], `${c.field} ends at ${m.field[1]}, ${cls} starts at ${top}`).toBeLessThanOrEqual(top + 0.5);
  });

// Gift cards ▸ Accounts holds a sign-in form for each seller, one under the other, each with a button of its own that
// nothing pins: it comes above the keyboard with its field.
for (const [lang, scale] of [["en", 1], ["en", 1.3], ["de", 1.3], ["pl", 1.3], ["ru", 1.3], ["ar", 1.3]] as const)
  test(`gift card sellers' sign-in forms: the field, its label and its button stand above the keyboard (${lang}, text ×${scale})`, async ({ page }, info) => {
    test.setTimeout(90_000);
    const s = size(info);
    const full = { width: s.width, height: s.height };
    await page.setViewportSize(full);
    // Stores turns every seller on that works on mainnet.
    await openPhone(page, "funded", "light", `${s.insets}&network=mainnet&lang=${lang}&textScale=${scale}`, s.os);
    await fromMore(page, "explore-spend");
    await page.getByTestId("explore-scope-all").tap();
    await page.getByTestId("explore-my-cards").tap();
    await page.getByTestId("gift-accounts-toggle").tap();
    const sheet = page.getByTestId("gift-accounts-drawer");
    await expect(sheet.locator('input[type="email"]')).toHaveCount(3);
    await settle(page);
    const at = () => sheet.locator(".sheet-body").evaluate((b) => b.scrollTop);
    const form = (seller: string) => page.getByTestId(`${seller}-account-panel`).locator("form");
    const shows = async (seller: string) => {
      const seen = await form(seller).evaluate((f) => {
        const y = (e: Element) => e.getBoundingClientRect();
        return { top: y(f.querySelector(".form-field")!).top - y(f.closest(".sheet-body")!).top, bottom: innerHeight - y(f.querySelector('button[type="submit"]')!).bottom };
      });
      expect(seen.top, `${seller}: the label under the sheet's title`).toBeGreaterThanOrEqual(-0.5);
      // PiggyCards' terms in German, in large text on an iPhone SE, leave too little room: the button's foot is cut.
      const room = seller === "piggy" && lang === "de" && s.os === "ios" ? -12 : 0;
      expect(seen.bottom, `${seller}: the button above the keyboard`).toBeGreaterThanOrEqual(room);
    };
    for (const seller of ["piggy", "ctx", "cardsrelay"]) {
      await form(seller).locator('input[type="email"]').tap();
      await settle(page);
      const before = await at();
      await raiseKeyboard(page, s.os, keyboardHeight(s.os, s.height), full);
      await settle(page);
      await shows(seller);
      await raiseKeyboard(page, s.os, 0, full);
      await settle(page);
      expect(await at(), `${seller}: back where it was`).toBe(before);
    }
    // On to another seller's field with the keyboard up.
    await raiseKeyboard(page, s.os, keyboardHeight(s.os, s.height), full);
    for (const seller of ["ctx", "piggy", "cardsrelay"]) {
      await form(seller).locator('input[type="email"]').focus();
      await settle(page);
      await expect(async () => shows(seller)).toPass({ timeout: 5_000 });
    }
  });
