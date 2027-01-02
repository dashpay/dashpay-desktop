import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page, type TestInfo } from "./base";
import { seriousAxeViolations } from "../axe";
import { fontsReady, THEMES, type Theme, sendFromDash } from "../helpers";
import { confirmPrompt, fromMore, horizontalOverflow, openActivity, openPhone, settle, tab } from "./phone";

// The phone screens side by side: fiat wherever a price shows (the `fiat` scenario is Mainnet with a
// fresh USD price; test networks have none), the Send amount's DASH ⇄ USD switch, the review, Transfer,
// a transaction's details, Welcome, the masternodes header, Notifications by day; then the checks
// every core screen is held to (axe in light and dark, the OS text size at 130 %, a large phone and
// the compact layout's widest). DW_POLISH_SHOTS=<dir> writes <dir>/<theme>/NN-name.png from one
// project (DW_SHOT_PROJECT, iphone-webkit by default).

const SHOTS = process.env.DW_POLISH_SHOTS;
const MAINNET_ADDRESS = "XNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

async function shot(page: Page, info: TestInfo, theme: Theme, name: string) {
  if (!SHOTS || info.project.name !== (process.env.DW_SHOT_PROJECT ?? "iphone-webkit")) return;
  await fontsReady(page);
  await settle(page);
  const dir = join(SHOTS, theme);
  mkdirSync(dir, { recursive: true });
  await page.screenshot({ path: join(dir, `${name}.png`), animations: "disabled", caret: "hide" });
}

async function key(page: Page, keys: string) {
  for (const k of keys) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
}

async function goSend(page: Page) {
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-amount").waitFor();
}

async function openSend(page: Page, scenario: string, theme: Theme) {
  await openPhone(page, scenario, theme);
  await goSend(page);
}

async function openReview(page: Page, theme: Theme) {
  await openSend(page, "fiat", theme);
  await page.getByTestId("pay-address").fill(MAINNET_ADDRESS);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").fill("0.25");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
}

for (const theme of THEMES) {
  test.describe(theme, () => {
    test("fiat: Home's balance and history rows show their value at the price", async ({ page }, info) => {
      await openPhone(page, "fiat", theme);
      await expect(page.getByTestId("hero-fiat")).toHaveText(/^\$[\d,]+\.\d\d$/);
      await expect(page.locator(".tx-row-fiat").first()).toHaveText(/^\$/);
      await shot(page, info, theme, "01-home-fiat");
      await openActivity(page);
      await expect(page.locator('[data-testid="tx-list"] .tx-row-fiat').first()).toBeVisible();
      await shot(page, info, theme, "02-activity-fiat");
    });

    test("fiat: a transaction shows its value when received and now", async ({ page }, info) => {
      await openPhone(page, "fiat", theme);
      await openActivity(page);
      await page.locator("[data-txid]").first().tap();
      await expect(page.getByTestId("tx-detail-fiat-then")).toContainText("when received");
      await expect(page.getByTestId("tx-detail-value-now-text")).toHaveText(/^\$/);
      await settle(page);
      // The value of the day leads the line under the amount, on a line of its own.
      const then = (await page.getByTestId("tx-detail-fiat-then").boundingBox())!;
      const state = (await page.getByTestId("tx-detail-status").boundingBox())!;
      expect(then.y + then.height / 2).toBeLessThan(state.y);
      await shot(page, info, theme, "03-tx-detail-fiat");
    });

    test("fiat: Send's amount switches to USD and back with the keypad up", async ({ page }, info) => {
      await openSend(page, "fiat", theme);
      await page.getByTestId("pay-address").fill(MAINNET_ADDRESS);
      await sendFromDash(page);
      await page.getByTestId("pay-amount").tap();
      await expect(page.getByTestId("amount-keypad")).toBeVisible();
      await page.getByTestId("pay-amount-toggle").tap();
      // The switch keeps the field, and so the keypad, in focus.
      await expect(page.getByTestId("amount-keypad")).toBeVisible();
      await expect(page.getByTestId("pay-amount-toggle")).toHaveAttribute("aria-pressed", "true");
      await key(page, "25");
      await expect(page.getByTestId("pay-amount")).toHaveValue("25");
      await expect(page.getByTestId("pay-amount-other")).toHaveText(/^0\.\d{2,4} DASH$/);
      // Its title has every duff of it, which the field and the review keep.
      const dash = (await page.getByTestId("pay-amount-other").locator("[title]").getAttribute("title"))!.replace(" DASH", "");
      await page.getByTestId("pay-fee-line").waitFor();
      await settle(page);
      await shot(page, info, theme, "04-send-usd");
      // From stays in view over the keypad.
      const from = (await page.getByTestId("pay-from-fold").boundingBox())!;
      const footer = (await page.locator(".pay-panel > .pay-footer").boundingBox())!;
      expect(from.y + from.height).toBeLessThanOrEqual(footer.y + 1);
      // Back to DASH: the same amount, in DASH.
      await page.getByTestId("pay-amount-toggle").tap();
      await expect(page.getByTestId("pay-amount")).toHaveValue(dash);
      await expect(page.getByTestId("amount-keypad")).toBeVisible();
      await page.getByTestId("pay-continue").tap();
      await expect(page.getByTestId("pay-confirm-amount")).toContainText(dash);
      await expect(page.getByTestId("pay-confirm-fiat")).toHaveText(/^\$25\.\d\d$/);
    });

    test("send: a picked address reads as its start and end; the field keeps it whole", async ({ page }, info) => {
      await openSend(page, "fiat", theme);
      await page.getByTestId("pay-address").fill(MAINNET_ADDRESS);
      await page.getByTestId("pay-amount").tap();
      await expect(page.locator(".pay-recipient-short")).toHaveText("XNPbcFfabt…Vs6gikbPf");
      await expect(page.getByTestId("pay-address")).toHaveValue(MAINNET_ADDRESS);
      await key(page, "0.25");
      await page.getByTestId("pay-fee-line").waitFor();
      await shot(page, info, theme, "05-send-keypad");
    });

    test("send: the review is one card, the recipient whole, Send ready-looking from the start (no countdown)", async ({ page }, info) => {
      await openReview(page, theme);
      const send = page.getByTestId("pay-confirm-send");
      // Its first moment takes no press (a carried click cannot send), but it shows no number and
      // never changes its words.
      await expect(send).not.toContainText(/\(\d\)/);
      await expect(page.getByTestId("pay-confirm-address")).toContainText(MAINNET_ADDRESS);
      await expect(page.getByTestId("pay-confirm-fee")).toBeVisible();
      await expect(page.getByTestId("pay-confirm-total")).toBeVisible();
      await expect(page.getByTestId("pay-confirm-fallback-fee").or(page.getByTestId("pay-confirm-facts"))).not.toHaveCount(0);
      await shot(page, info, theme, "06-review");
      await expect(send).toBeEnabled();
      await expect(send).not.toHaveAttribute("data-arming");
      // The fixture phone's wallet is device-protected: Send names the phone's prompt.
      await expect(send).toHaveText("Send with Face ID");
    });

    test("transfer: the ends are one card; the sheet's close is Cancel", async ({ page }, info) => {
      await openPhone(page, "funded", theme);
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-transfer").tap();
      await expect(page.getByTestId("transfer-sheet")).toBeVisible();
      await expect(page.getByTestId("transfer-cancel")).toBeHidden();
      await settle(page);
      const swap = (await page.getByTestId("transfer-swap").boundingBox())!;
      expect(swap.width).toBeGreaterThanOrEqual(36);
      await page.getByTestId("transfer-amount").tap();
      await key(page, "0.5");
      await shot(page, info, theme, "07-transfer");
      expect(await horizontalOverflow(page)).toEqual([]);
    });

    test("tx detail: Abandon only for a payment that spent this wallet's coins, under Details", async ({ page }, info) => {
      // Money in that is still pending: nothing to abandon on a phone.
      await openPhone(page, "funded", theme);
      await openActivity(page);
      await page.locator("[data-txid]").first().tap();
      await page.getByTestId("tx-detail-technical").tap();
      await expect(page.getByTestId("tx-detail-status")).toHaveText("Pending");
      await expect(page.getByTestId("tx-abandon")).toHaveCount(0);
      // An unconfirmed payment out: Abandon, inside Details.
      await openPhone(page, "abandon-settled-child", theme);
      await openActivity(page);
      await page.locator(`button.tx-row[data-txid="${"5c".repeat(32)}"]`).tap();
      const abandon = page.getByTestId("tx-abandon");
      await expect(abandon).toBeHidden();
      await page.getByTestId("tx-detail-technical").tap();
      await expect(abandon).toBeVisible();
      await expect(page.getByTestId("tx-detail-technical-sheet").getByTestId("tx-abandon")).toBeVisible();
      await settle(page);
      await page.getByTestId("tx-detail-technical-sheet").locator(".sheet-body").evaluate((el) => el.scrollTo(0, el.scrollHeight));
      await shot(page, info, theme, "08-tx-detail-actions");
      await abandon.tap();
      await expect(page.getByTestId("tx-abandon-confirm")).toBeVisible();
    });

    test("tx detail: an Abandon that has to wait says what to do, and leaves the payment as it is", async ({ page }) => {
      await openPhone(page, "abandon-rescan-first", theme);
      await openActivity(page);
      const row = page.locator(`button.tx-row[data-txid="${"5e".repeat(32)}"]`);
      const before = await row.innerText();
      await row.tap();
      await page.getByTestId("tx-detail-technical").tap();
      const details = page.getByTestId("tx-detail-technical-sheet");
      await details.getByTestId("tx-abandon").tap();
      await expect(details).toContainText("Abandon this transaction?");
      await details.getByTestId("tx-abandon-confirm").tap();
      const note = details.getByTestId("tx-action-note");
      await expect(note).toHaveText("Restart DashPay, run Rescan from the wallet's birth, then try Abandon again.");
      await expect(note).toBeInViewport({ ratio: 1 });
      expect(await horizontalOverflow(page)).toEqual([]);
      await expect(details.getByTestId("tx-abandon-confirm")).toBeEnabled();
      await details.getByRole("button", { name: "Close", exact: true }).tap();
      await expect(details).toHaveCount(0);
      await page.getByTestId("tx-detail").getByRole("button", { name: "Close", exact: true }).tap();
      await expect(page.getByTestId("tx-detail")).toHaveCount(0);
      expect(await row.innerText()).toBe(before);
      await row.tap();
      await page.getByTestId("tx-detail-technical").tap();
      await expect(page.getByTestId("tx-abandon")).toBeEnabled();
    });

    test("welcome: one brand mark; the network a quiet choice under Advanced options", async ({ page }, info) => {
      await openPhone(page, "no-wallet", theme);
      await page.getByTestId("onboarding-welcome").waitFor();
      // The wordmark gives way to the mark; a network other than Mainnet stays said (I4).
      await expect(page.locator(".onboarding-logo")).toBeHidden();
      await expect(page.getByTestId("onboarding-network-capsule")).toBeVisible();
      await settle(page);
      await expect(page.getByTestId("onboarding-network")).toBeHidden();
      // Advanced opens in a sheet: nothing on the step moves.
      const before = await page.getByTestId("onboarding-restore").boundingBox();
      await page.getByTestId("onboarding-advanced").tap();
      await expect(page.getByTestId("onboarding-network-mainnet")).toBeEnabled();
      expect(await page.getByTestId("onboarding-restore").boundingBox()).toEqual(before);
      await page.getByTestId("onboarding-advanced-sheet").locator(".sheet-close").tap();
      await expect(page.getByTestId("onboarding-advanced-sheet")).toHaveCount(0);
      await shot(page, info, theme, "09-welcome");
      await page.getByTestId("onboarding-create").tap();
      await page.getByTestId("onboarding-choosePassphrase").waitFor();
      await page.getByTestId("onboarding-use-passphrase").tap();
      await settle(page);
      const submit = (await page.getByTestId("onboarding-passphrase-submit").boundingBox())!;
      expect(submit.y + submit.height).toBeGreaterThan(page.viewportSize()!.height - 120);
      await shot(page, info, theme, "10-create-passphrase");
    });

    test("recovery phrase: one height from the PIN to Done, the words on a card of their own", async ({ page }, info) => {
      await openPhone(page, "funded", theme);
      await fromMore(page, "settings-wallets");
      // A phone opens it from the wallet's own row.
      await page.getByTestId("settings-wallet-list").locator('[data-testid$="-phrase"]').first().tap();
      await page.getByTestId("recovery-passphrase-pin-keys").waitFor();
      await settle(page);
      const asked = (await page.getByTestId("recovery-phrase").boundingBox())!;
      await shot(page, info, theme, "11-recovery-confirm");
      await confirmPrompt(page, "recovery-passphrase");
      await expect(page.getByTestId("recovery-words")).toBeVisible();
      await settle(page);
      // The taller step's height for both steps (stepped sheets keep one height), not the screen's.
      expect(await page.getByTestId("recovery-phrase").boundingBox()).toEqual(asked);
      await shot(page, info, theme, "12-recovery-words");
    });

    test("masternodes: the header is one row; Shared masternode is in More", async ({ page }, info) => {
      await openPhone(page, "mn-list", theme);
      await fromMore(page, "masternodes");
      await page.getByTestId("mn-set-up").waitFor();
      await settle(page);
      const setUp = (await page.getByTestId("mn-set-up").boundingBox())!;
      const more = (await page.getByTestId("mn-page-more").boundingBox())!;
      expect(Math.abs(setUp.y - more.y)).toBeLessThan(2);
      await expect(page.getByTestId("mn-shared")).toBeHidden();
      await shot(page, info, theme, "13-masternodes");
      await page.getByTestId("mn-page-more").tap();
      await expect(page.getByTestId("mn-page-more-shared")).toBeVisible();
    });

    test("notifications: what was seen is listed by day", async ({ page }, info) => {
      await openPhone(page, "dashpay-registered", theme);
      await page.getByTestId("compact-bell").tap();
      await page.getByTestId("page-notifications").waitFor();
      const days = page.getByTestId("notifications-earlier").locator(".bell-section");
      await days.first().waitFor();
      expect(await days.count()).toBeGreaterThan(1);
      await expect(days.first().locator(".bell-row-sub").first()).toHaveText(/^(?:\S+ · )?\d{1,2}:\d\d\s?[AP]M$/);
      await shot(page, info, theme, "14-notifications");
    });

    test("tools: Coin Selection's actions are one strip", async ({ page }, info) => {
      await openPhone(page, "funded", theme);
      await fromMore(page, "tools-coinSelection");
      await page.getByTestId("coin-table").first().waitFor();
      const boxes = await page.locator(".tool-chips > .dash-button:visible").evaluateAll((els) => els.map((e) => e.getBoundingClientRect()).map((r) => ({ top: Math.round(r.top), right: r.right })));
      expect(new Set(boxes.map((b) => b.top)).size).toBe(1);
      for (const b of boxes) expect(b.right).toBeLessThanOrEqual(page.viewportSize()!.width);
      expect(await horizontalOverflow(page)).toEqual([]);
      await shot(page, info, theme, "15-coin-selection");
    });

    test("marketplace and identities: grouped rows and strips of actions", async ({ page }, info) => {
      await openPhone(page, "dashpay-registered", theme);
      await fromMore(page, "marketplace");
      await page.locator(".marketplace-card").first().waitFor();
      await shot(page, info, theme, "16-marketplace");
      await openPhone(page, "dashpay-identities", theme);
      await fromMore(page, "settings-advanced");
      await page.getByTestId("identities-list").waitFor();
      await page.getByTestId("identities-page").scrollIntoViewIfNeeded();
      expect(await horizontalOverflow(page)).toEqual([]);
      await shot(page, info, theme, "17-identities");
    });
  });
}

// The owner's call (wave 4): a phone shows prices by default and never asks; Testnet shows
// Mainnet's price for display (fiat/consent.tsx `showsByDefault`, rates `pricedNetwork`).
test("a phone turns prices on without asking: Testnet's Send offers the fiat switch", async ({ page }) => {
  await openPhone(page, "funded");
  await page.getByTestId("hero").waitFor();
  await expect(page.getByTestId("rates-consent-card")).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.world.rates.settings)).toMatchObject({ enabled: true, disclosed: true });
  await openSend(page, "funded", "light");
  await expect(page.getByTestId("pay-amount-toggle")).toBeVisible();
});

test("profile: Share hands the link to the OS share sheet", async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __shared: unknown[] };
    w.__shared = [];
    navigator.share = async (data) => void w.__shared.push(data);
  });
  await openPhone(page, "dashpay-registered");
  await fromMore(page, "profile");
  await page.getByTestId("my-code-share").tap();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __shared: { text?: string }[] }).__shared.length)).toBe(1);
  await expect(page.getByTestId("profile-share-sheet")).toHaveCount(0);
});

// ------------------------------------------------------------------ the checks every core screen meets

type Screen = { name: string; scenario?: string; go: (p: Page) => Promise<void> };

const CORE: Screen[] = [
  { name: "welcome", scenario: "no-wallet", go: async (p) => void (await p.getByTestId("onboarding-welcome").waitFor()) },
  { name: "home", scenario: "fiat", go: async (p) => void (await p.getByTestId("hero").waitFor()) },
  { name: "activity", scenario: "fiat", go: openActivity },
  {
    name: "tx-detail",
    scenario: "fiat",
    go: async (p) => {
      await openActivity(p);
      await p.locator("[data-txid]").first().tap();
      await p.getByTestId("tx-detail-facts").waitFor();
    },
  },
  { name: "send", scenario: "fiat", go: goSend },
  {
    name: "receive",
    go: async (p) => {
      await p.getByTestId("shortcut-receive").tap();
      await p.getByTestId("receive-qr").waitFor();
    },
  },
  {
    name: "contacts",
    scenario: "dashpay-registered",
    go: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contact-row").first().waitFor();
    },
  },
  {
    name: "more",
    go: async (p) => {
      await tab(p, "more");
      await p.getByTestId("page-more").waitFor();
    },
  },
  {
    name: "settings-security",
    go: async (p) => {
      await fromMore(p, "settings-security");
      await p.getByTestId("page-settings").waitFor();
    },
  },
  {
    name: "lock",
    go: async (p) => {
      await fromMore(p, "lock");
      await p.getByTestId("lock-screen").waitFor();
    },
  },
];

// axe can't read a colour over the hero's gradient.
for (const theme of THEMES)
  test(`a Welcome that only restores has its line in the title's colour (${theme})`, async ({ page }) => {
    await openPhone(page, "no-wallet", theme, "&restored=yes");
    const color = (el: Element) => getComputedStyle(el).color;
    const line = await page.getByTestId("onboarding-welcome-text").evaluate(color);
    expect(line).toBe(await page.locator("[data-testid=onboarding-welcome] .onboarding-title").evaluate(color));
  });

for (const screen of CORE) {
  test(`a11y: ${screen.name} has no serious axe violation, light or dark`, async ({ page }) => {
    test.slow();
    for (const theme of THEMES) {
      await openPhone(page, screen.scenario ?? "funded", theme);
      await screen.go(page);
      // A page that has just arrived is still fading in: its colours are read once it has settled.
      await settle(page);
      expect(await seriousAxeViolations(page), theme).toEqual([]);
    }
  });

  test(`text size: ${screen.name} at 130 % has no overflow`, async ({ page }) => {
    await openPhone(page, screen.scenario ?? "funded", "light", "&textScale=1.3");
    await screen.go(page);
    expect(await page.locator("html").evaluate((el) => parseFloat(getComputedStyle(el).fontSize))).toBeCloseTo(20.8, 1);
    expect(await horizontalOverflow(page)).toEqual([]);
  });
}

test("text size: Home's type grows with the OS setting", async ({ page }) => {
  const rowSize = () => page.locator(".tx-row-title, .tx-row-text").first().evaluate((el) => parseFloat(getComputedStyle(el).fontSize));
  await openPhone(page, "fiat", "light");
  const base = await rowSize();
  await openPhone(page, "fiat", "light", "&textScale=1.3");
  const large = await rowSize();
  expect(large / base).toBeCloseTo(1.3, 1);
});

/** What breaks in the history rows on screen: a time or an amount on two lines, a title cut short
 * while it has one line, the text running under the amount. */
function brokenRows(page: Page) {
  return page.evaluate(() =>
    [...document.querySelectorAll<HTMLElement>(".tx-row")]
      .filter((row) => row.getBoundingClientRect().height > 0)
      .flatMap((row) => {
        const out: string[] = [];
        const line = (el: Element) => parseFloat(getComputedStyle(el).lineHeight);
        const lines = (el: Element) => Math.round(el.getBoundingClientRect().height / line(el));
        const time = row.querySelector(".tx-row-time");
        if (time && lines(time) > 1) out.push(`time on ${lines(time)} lines: ${time.textContent}`);
        const amount = row.querySelector(".tx-row-amount");
        if (amount && lines(amount) > 1) out.push(`amount on ${lines(amount)} lines: ${amount.textContent}`);
        const title = row.querySelector<HTMLElement>(".tx-row-title");
        if (title && lines(title) < 2 && (title.scrollWidth > title.clientWidth + 1 || title.scrollHeight > title.clientHeight + 1)) out.push(`title cut on one line: ${title.textContent}`);
        const text = row.querySelector(".tx-row-text")?.getBoundingClientRect();
        const trailing = row.querySelector(".tx-row-trailing")?.getBoundingClientRect();
        if (text && trailing && trailing.width > 0 && text.right > trailing.left + 0.5) out.push(`text runs under the amount: ${title?.textContent}`);
        return out;
      }),
  );
}

for (const size of [
  { name: "320 wide", width: 320, height: 640 },
  { name: "390 wide", width: 390, height: 844 },
])
  for (const scenario of ["fiat", "dashpay-history-contacts", "coinjoin-mixing"])
    test(`text size: ${scenario} history rows at the largest text, ${size.name}, keep times and amounts on one line and titles whole until a second line`, async ({ page }) => {
      await page.setViewportSize(size);
      for (const theme of THEMES) {
        await openPhone(page, scenario, theme, `&textScale=1.5${scenario === "coinjoin-mixing" ? "&coinjoin=on" : ""}`);
        await settle(page);
        await page.locator(".tx-row").first().waitFor();
        expect(await brokenRows(page), `${theme} Home`).toEqual([]);
        await openActivity(page);
        await settle(page);
        expect(await brokenRows(page), `${theme} Activity`).toEqual([]);
      }
    });

test("touch: a row a finger left (after a tap, a scroll or a pinch) does not stay highlighted", async ({ page }) => {
  expect(await page.evaluate(() => matchMedia("(hover: none)").matches)).toBe(true);
  await openPhone(page, "fiat");
  await settle(page);
  const look = (selector: string) =>
    page
      .locator(selector)
      .first()
      .evaluate((el) => new Promise<string>((done) => requestAnimationFrame(() => void Promise.all(el.getAnimations().map((a) => a.finished)).then(() => done(getComputedStyle(el).backgroundColor)))));
  for (const selector of [".page-overview .tx-row", ".page-overview .shortcut-item", ".page-overview .breakdown-cell"]) {
    const before = await look(selector);
    await page.locator(selector).first().hover();
    expect(await look(selector), selector).toBe(before);
    await page.mouse.move(0, 0);
  }
  await openActivity(page);
  const before = await look(".tx-row");
  await page.locator(".tx-row").first().hover();
  expect(await look(".tx-row"), "Activity .tx-row").toBe(before);
});

test("tab bar: no label is ever cut; at the largest text on a narrow phone every tab shows its glyph alone, still named", async ({ page }) => {
  const look = () =>
    page.getByTestId("tab-bar").evaluate((bar) => ({
      off: bar.getAttribute("data-labels") === "off",
      cut: [...bar.querySelectorAll<HTMLElement>(".tab-bar-label")]
        .filter((l) => {
          l.style.maxWidth = "none";
          const whole = l.getBoundingClientRect().width;
          l.style.maxWidth = "";
          return l.checkVisibility({ visibilityProperty: true }) && whole > l.parentElement!.getBoundingClientRect().width;
        })
        .map((l) => l.textContent),
    }));
  await openPhone(page, "dashpay-history-contacts");
  await settle(page);
  expect(await look()).toEqual({ off: false, cut: [] });
  await page.setViewportSize({ width: 320, height: 640 });
  await openPhone(page, "dashpay-history-contacts", "light", "&textScale=1.5");
  await settle(page);
  expect((await look()).cut).toEqual([]);
  await page.setViewportSize({ width: 300, height: 640 });
  await expect.poll(look).toEqual({ off: true, cut: [] });
  await expect(page.locator(".tab-bar-label").first()).toBeHidden();
  for (const name of ["Home", "Activity", "DashPay", "More"]) await expect(page.getByTestId("tab-bar").getByRole("button", { name, exact: true })).toBeVisible();
  const heights = await page.locator(".tab-bar-item").evaluateAll((items) => items.map((i) => Math.round(i.getBoundingClientRect().height)));
  expect(new Set(heights).size).toBe(1);
});

test("a phone app has one scale: no double-tap or pinch zoom", async ({ page }) => {
  await openPhone(page, "funded");
  const meta = await page.locator('meta[name="viewport"]').getAttribute("content");
  expect(meta).toMatch(/maximum-scale=1\b/);
  expect(meta).toMatch(/user-scalable=no/);
  expect(await page.locator("html").evaluate((el) => getComputedStyle(el).touchAction)).toBe("manipulation");
});

for (const size of [
  { width: 430, height: 932 },
  { width: 690, height: 1000 },
]) {
  test(`wide phones: core screens at ${size.width}×${size.height} keep a readable column`, async ({ page }) => {
    await page.setViewportSize(size);
    for (const screen of CORE.filter((s) => ["home", "activity", "send", "contacts", "settings-security"].includes(s.name))) {
      await openPhone(page, screen.scenario ?? "funded", "light");
      await screen.go(page);
      expect(await horizontalOverflow(page), screen.name).toEqual([]);
      const column = await page.locator(".app-page > main .page-column").first().boundingBox();
      if (column) expect(column.width, screen.name).toBeLessThanOrEqual(601);
    }
  });
}

test("focus: a sheet takes the focus and gives it back to what opened it", async ({ page }) => {
  await openPhone(page, "funded");
  await openActivity(page);
  const row = page.locator("[data-txid]").first();
  await row.focus();
  await page.keyboard.press("Enter");
  await page.getByTestId("tx-detail-facts").waitFor();
  await expect.poll(() => page.evaluate(() => !!document.activeElement?.closest('[data-testid="tx-detail"]'))).toBe(true);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("tx-detail")).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => document.activeElement?.closest("[data-txid]") !== null)).toBe(true);
});

test("reduced motion: sheets do not animate", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openReview(page, "light");
  await expect(page.getByTestId("pay-confirm-send")).toBeVisible();
  const moving = await page.evaluate(() => document.getAnimations().filter((a) => a.playState === "running").map((a) => (a as CSSAnimation).animationName ?? ""));
  expect(moving.filter((n) => n.startsWith("compact-sheet") || n.startsWith("polish-"))).toEqual([]);
});
