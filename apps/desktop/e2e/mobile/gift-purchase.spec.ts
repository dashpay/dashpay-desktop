import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "./base";
import { LANGS } from "../languageFit";
import { stubMapTiles, THEMES, type Theme } from "../helpers";
import { comeBack, fromMore, horizontalOverflow, keyboardHeight, openGiftOnPhone, openPhone, raiseKeyboard, settle } from "./phone";

// A gift card's purchase on a phone: the sellers in one dropdown, the sign-in on the way, and a page on which no
// amount, seller or shortfall moves anything; and the search of Stores, whose list slides over the map.
// DW_PURCHASE_SHOTS=<dir> writes <dir>/<theme>/NN-name-<project>.png.

const OUT = process.env.DW_PURCHASE_SHOTS;

async function shot(page: Page, theme: Theme, name: string) {
  await settle(page);
  expect.soft(await horizontalOverflow(page), name).toEqual([]);
  if (!OUT) return;
  const dir = join(OUT, theme);
  mkdirSync(dir, { recursive: true });
  await page.screenshot({ path: join(dir, `${name}-${test.info().project.name}.png`) });
}

const os = () => (test.info().project.name.startsWith("android") ? "android" : "ios");

/** Hudson Market's card open to buy, every seller on and no account with any. */
async function openCard(page: Page, theme: Theme) {
  await stubMapTiles(page);
  await openPhone(page, "funded", theme, "&network=mainnet", os());
  await fromMore(page, "explore-spend");
  await page.getByTestId("explore-scope-all").tap();
  await openGiftOnPhone(page, "hudson market");
  await expect(page.getByTestId("gift-quote-submit")).toBeVisible();
}

/** Where everything on the purchase is, in the page: what it says may change, its place may not. */
const places = (page: Page) =>
  page.getByTestId("gift-purchase-pane").evaluate((pane) => {
    const top = pane.getBoundingClientRect().top;
    const parts = ".gift-detail-head, .gift-provider-trigger, [data-testid=gift-amount-mode], .gift-amount-input-wrap, .gift-presets, .gift-chips, .gift-several-slot, .gift-summary, .gift-summary-row, [data-testid=gift-merchant-places]";
    return [...pane.querySelectorAll(parts)].map((el) => {
      const r = el.getBoundingClientRect();
      return `${el.className.split(" ")[0]} ${Math.round(r.top - top)} ${Math.round(r.height)}`;
    });
  });

for (const theme of THEMES) {
  test(`the sellers are one dropdown, and no amount, seller or shortfall moves the purchase (${theme})`, async ({ page }) => {
    await openCard(page, theme);
    const picker = page.getByTestId("gift-provider-picker");
    const buy = page.getByTestId("gift-quote-submit");
    // Signed in to nobody: the best saving, its sign-in said on it and on the button.
    await expect(picker).toHaveAttribute("data-provider", "ctx");
    await expect(picker).toContainText("Sign-in needed");
    await expect(buy).toHaveText("Sign in to CTX");
    await expect(buy).toBeEnabled();
    await page.getByTestId("gift-merchant-places").waitFor();
    await page.getByTestId("gift-mode-custom").tap();
    await shot(page, theme, "01-purchase");
    const at = await places(page);
    expect(at.length).toBeGreaterThan(8);

    for (const amount of ["2", "25", "7.5", "250", "9999", ""]) {
      await page.getByTestId("gift-custom-input").fill(amount);
      expect(await places(page), `typed ${amount || "nothing"}`).toEqual(at);
    }
    await page.getByTestId("gift-custom-input").fill("50");
    await expect(page.getByTestId("gift-summary")).toContainText("$47.50");

    await picker.tap();
    await shot(page, theme, "02-sellers");
    expect(await places(page), "the list open").toEqual(at);
    await expect(page.getByTestId("gift-offer-ctx")).toContainText("Sign-in needed");
    await expect(page.getByTestId("gift-offer-piggy")).toContainText("Sign in for its price");
    await expect(page.getByTestId("gift-offer-bitrefill")).not.toContainText("Sign-in needed");
    await page.getByTestId("gift-offer-bitrefill").tap();
    await expect(picker).toHaveAttribute("data-provider", "bitrefill");
    await expect(buy).toHaveText("Buy");
    expect(await places(page), "another seller").toEqual(at);
    await shot(page, theme, "03-another-seller");

    await picker.tap();
    await page.getByTestId("gift-offer-piggy").tap();
    await expect(buy).toHaveText("Sign in to PiggyCards");
    expect(await places(page), "a seller without a price").toEqual(at);

    // More than the wallet has.
    await picker.tap();
    await page.getByTestId("gift-offer-bitrefill").tap();
    await page.evaluate(() => {
      const f = window.__dwFixture!;
      const w = f.world.wallets[0];
      w.coins = w.coins.map((c) => ({ ...c, spendable: false }));
      f.world.rates.settings = { enabled: true, currency: "USD", disclosed: true };
      f.world.rates.cached = [{ code: "USD", price: "0.5", rateAt: Math.floor(Date.now() / 1000), source: "ctx" }];
      f.emit({ kind: "rates" });
      f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: null });
    });
    await expect(page.getByTestId("gift-insufficient")).toBeVisible();
    await expect(buy).toBeDisabled();
    expect(await places(page), "short of Dash").toEqual(at);
    await shot(page, theme, "04-short");
  });

  test(`the seller signed in to comes first, and gives way where it doesn't sell the amount (${theme})`, async ({ page }) => {
    await openCard(page, theme);
    await page.getByTestId("gift-quote-submit").tap();
    const step = page.getByTestId("gift-seller-step");
    await expect(step).toContainText("Sign in to CTX");
    await shot(page, theme, "05-sign-in");
    await step.getByRole("button", { name: "Close" }).first().tap();

    // Bitrefill asks a guest for the receipt's address on the way, over the page.
    const picker = page.getByTestId("gift-provider-picker");
    await page.getByTestId("gift-mode-fixed").tap();
    await page.getByTestId("gift-amount-5000").tap();
    await picker.tap();
    await page.getByTestId("gift-offer-bitrefill").tap();
    await page.getByTestId("gift-quote-submit").tap();
    await expect(page.getByTestId("bitrefill-guest-email-input")).toBeVisible();
    await shot(page, theme, "06-receipt");
    await step.getByRole("button", { name: "Close" }).first().tap();

    // An amount Bitrefill doesn't sell goes to the next best, and says so in the box.
    await page.getByTestId("gift-mode-custom").tap();
    await page.getByTestId("gift-custom-input").fill("7.50");
    await expect(picker).toHaveAttribute("data-provider", "ctx");
    await expect(page.getByTestId("gift-preferred-unavailable")).toHaveText("Bitrefill doesn’t sell this amount");
    await expect(page.getByTestId("gift-quote-submit")).toHaveText("Sign in to CTX");
    await shot(page, theme, "07-next-best");

    // Back at an amount it sells, the chosen seller is back.
    await page.getByTestId("gift-custom-input").fill("50");
    await expect(picker).toHaveAttribute("data-provider", "bitrefill");
    await expect(page.getByTestId("gift-preferred-unavailable")).toHaveCount(0);
  });

  test(`a search of Stores slides the list over the map, its matches above the keyboard (${theme})`, async ({ page }) => {
    await stubMapTiles(page);
    await openPhone(page, "funded", theme, "&network=mainnet", os());
    await fromMore(page, "explore-spend");
    await page.getByTestId("explore-location").tap();
    await page.getByTestId("explore-place-input").fill("New");
    await page.getByTestId("explore-place-results").getByRole("button", { name: "New York, New York" }).tap();
    await expect(page.getByTestId("explore-merchant-row").first()).toBeVisible();
    await expect(page.getByTestId("explore-my-cards")).toBeVisible();
    await shot(page, theme, "08-stores");
    const full = page.viewportSize()!;
    const search = page.getByTestId("explore-search");
    const bar = (await page.getByTestId("compact-topbar").boundingBox())!;
    const field = async () => (await search.boundingBox())!.y - bar.y - bar.height;
    const rest = await field();
    expect(rest).toBeGreaterThan(150);

    await search.tap();
    await raiseKeyboard(page, os(), keyboardHeight(os(), full.height), full);
    await expect.poll(field).toBeLessThan(60);
    await expect.poll(() => page.locator(".explore-sheet").evaluate((el) => el.getAnimations().length)).toBe(0);
    await expect(page.getByTestId("explore-my-cards")).toHaveCount(0);
    const up = await field();
    await search.fill("hudson");
    const row = page.getByTestId("explore-merchant-row");
    await expect(row).toHaveCount(3);
    await expect(row.first()).toBeInViewport({ ratio: 1 });
    await expect(page.locator(".tab-bar")).toBeHidden();
    expect(await field(), "typing moves nothing").toBe(up);
    await shot(page, theme, "09-searched");

    // The search key leaves the matches the whole screen; nothing jumps back.
    await search.press("Enter");
    await raiseKeyboard(page, os(), 0, full);
    await expect(search).not.toBeFocused();
    await page.waitForTimeout(500);
    expect(await field()).toBe(up);
    await expect(page.locator(".tab-bar")).toBeVisible();

    // Emptied and left, the map is back.
    await page.getByTestId("explore-search-clear").tap();
    await raiseKeyboard(page, os(), keyboardHeight(os(), full.height), full);
    await search.press("Enter");
    await raiseKeyboard(page, os(), 0, full);
    await expect.poll(field).toBe(rest);
    await expect(page.getByTestId("explore-my-cards")).toBeVisible();
  });
}

// How far along the slide is when the keyboard comes is up to chance, so it comes several times, and the
// rule that holds the list is read too.
test("the keyboard coming while the list still slides leaves the list at the top", async ({ page }) => {
  test.skip(os() === "android", "WebKit's scroll anchoring");
  test.slow();
  await stubMapTiles(page);
  await openPhone(page, "funded", "light", "&network=mainnet", "ios");
  await fromMore(page, "explore-spend");
  await page.getByTestId("explore-location").tap();
  await page.getByTestId("explore-place-input").fill("New");
  await page.getByTestId("explore-place-results").getByRole("button", { name: "New York, New York" }).tap();
  await expect(page.getByTestId("explore-merchant-row").first()).toBeVisible();
  const full = page.viewportSize()!;
  const search = page.getByTestId("explore-search");
  const scroller = page.locator(".page").filter({ has: search });
  const slides = () => page.locator(".explore-sheet").evaluate((el) => el.getAnimations().length);
  let top = 0;
  for (let i = 0; i < 10; i++) {
    await search.tap();
    await page.waitForTimeout(i * 20);
    await raiseKeyboard(page, "ios", keyboardHeight("ios", full.height), full);
    await expect(scroller).toHaveCSS("overflow-anchor", "none");
    await expect.poll(slides).toBe(0);
    const at = await scroller.evaluate((el) => el.scrollTop);
    top ||= at;
    expect(at, `search ${i + 1}`).toBe(top);
    expect(at).toBeGreaterThan(150);
    await search.press("Enter");
    await raiseKeyboard(page, "ios", 0, full);
    await expect.poll(() => scroller.evaluate((el) => el.scrollTop)).toBe(0);
    await expect.poll(slides).toBe(0);
  }
});

test("the seller with an account is offered first though another saves more, and buys at once", async ({ page }) => {
  await openCard(page, "light");
  const picker = page.getByTestId("gift-provider-picker");
  await page.getByTestId("gift-mode-fixed").tap();
  await page.getByTestId("gift-amount-5000").tap();
  await picker.tap();
  await page.getByTestId("gift-offer-bitrefill").tap();
  await page.getByTestId("gift-quote-submit").tap();
  await page.getByTestId("bitrefill-inline-signin").tap();
  await expect(page.getByTestId("gift-seller-step")).toHaveCount(0);

  await page.getByTestId("compact-back").tap();
  await openGiftOnPhone(page, "hudson market");
  await expect(picker).toHaveAttribute("data-provider", "bitrefill");
  await page.getByTestId("gift-mode-fixed").tap();
  await page.getByTestId("gift-amount-5000").tap();
  await expect(picker).toHaveAttribute("data-provider", "bitrefill");
  await picker.tap();
  await expect(page.getByTestId("gift-offer-ctx")).toContainText("Save 5%");
  await page.getByTestId("gift-offer-bitrefill").tap();
  await page.getByTestId("gift-quote-submit").tap();
  await expect(page.getByTestId("gift-order-pane")).toContainText("Sold by Bitrefill");
});

test("a seller that answers late never takes the place of the one on screen", async ({ page }) => {
  await stubMapTiles(page);
  await openPhone(page, "funded", "light", "&network=mainnet", os());
  const late = await page.evaluateHandle(() => window.__dwFixture!.hold("ctx_gift_card_account", undefined, true));
  await fromMore(page, "explore-spend");
  await page.getByTestId("explore-scope-all").tap();
  await openGiftOnPhone(page, "hudson market");
  const picker = page.getByTestId("gift-provider-picker");
  await page.getByTestId("gift-mode-fixed").tap();
  await page.getByTestId("gift-amount-5000").tap();
  await expect(picker).toHaveAttribute("data-provider", "bitrefill");
  await page.getByTestId("gift-quote-submit").tap();
  await page.getByTestId("bitrefill-guest-email-input").fill("guest@example.invalid");
  await late.evaluate((release) => release());
  await expect(page.locator('[data-testid="gift-offer-ctx"]')).toHaveCount(0);
  await expect(picker).toHaveAttribute("data-provider", "bitrefill");
  await page.getByTestId("bitrefill-guest-buy").tap();
  await expect(page.getByTestId("gift-order-pane")).toContainText("Sold by Bitrefill");
});

test("a seller whose account answers late does not take the place of the one on screen before an amount either", async ({ page }) => {
  await stubMapTiles(page);
  await openPhone(page, "funded", "light", "&network=mainnet", os());
  const late = await page.evaluateHandle(() => {
    window.__dwFixture!.world.ctxGiftCards = { account: { kind: "signedIn", email: "ctx@example.invalid" }, pendingEmail: null, orders: [], nextOrderId: 1 };
    return window.__dwFixture!.hold("ctx_gift_card_account", undefined, true);
  });
  await fromMore(page, "explore-spend");
  await page.getByTestId("explore-scope-all").tap();
  await openGiftOnPhone(page, "hudson market");
  const picker = page.getByTestId("gift-provider-picker");
  await expect(picker).toHaveAttribute("data-provider", "bitrefill");
  const box = await picker.boundingBox();
  await late.evaluate((release) => release());
  await picker.tap();
  await expect(page.getByTestId("gift-offer-ctx")).toBeEnabled();
  await expect(page.getByTestId("gift-offer-ctx")).not.toContainText("Sign-in needed");
  await page.keyboard.press("Escape");
  await expect(picker).toHaveAttribute("data-provider", "bitrefill");
  expect(await picker.boundingBox()).toEqual(box);
  // An amount is a new choice: the seller with an account comes first.
  await page.getByTestId("gift-mode-fixed").tap();
  await page.getByTestId("gift-amount-5000").tap();
  await expect(picker).toHaveAttribute("data-provider", "ctx");
});

test("the closed list says why the seller changed in full, and as tall before as after, in every language", async ({ page }) => {
  test.slow();
  await page.setViewportSize({ width: 360, height: 640 });
  await stubMapTiles(page);
  await openPhone(page, "funded", "light", "&network=mainnet&textScale=1.3", os());
  await fromMore(page, "explore-spend");
  await page.getByTestId("explore-scope-all").tap();
  await openGiftOnPhone(page, "hudson market");
  const picker = page.getByTestId("gift-provider-picker");
  const typed = page.getByTestId("gift-custom-input");
  await page.getByTestId("gift-mode-custom").tap();
  await picker.tap();
  await page.getByTestId("gift-offer-bitrefill").tap();
  /** How tall the closed list is, and what of its second line does not show whole. */
  const line = () =>
    picker.evaluate((el) => {
      const box = el.getBoundingClientRect();
      const said = el.querySelector(".gift-provider-line > :first-child")!;
      const range = document.createRange();
      range.selectNodeContents(said);
      const cut = [...range.getClientRects()].filter((r) => r.top < box.top || r.bottom > box.bottom || r.left < box.left || r.right > box.right).length;
      const held = el.querySelector(".gift-provider-line")!;
      return { text: said.textContent, height: box.height, cut: cut + Number(held.scrollWidth > held.clientWidth) + Number(held.scrollHeight > held.clientHeight) };
    });
  for (const lang of LANGS) {
    await page.evaluate((lang) => window.__dwFixture!.setLanguage(lang), lang);
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    await typed.fill("");
    const before = await line();
    await typed.fill("50");
    await expect(picker).toHaveAttribute("data-provider", "bitrefill");
    const premium = await line();
    await typed.fill("7.5");
    await expect(page.getByTestId("gift-preferred-unavailable")).toBeVisible();
    const reason = await line();
    expect.soft(reason.text, lang).toContain("Bitrefill");
    expect.soft([before.cut, premium.cut, reason.cut], `${lang}: cut`).toEqual([0, 0, 0]);
    expect.soft([premium.height, reason.height], `${lang}: height`).toEqual([before.height, before.height]);
  }
});

test("the seller just signed in to stays chosen while its prices load, and nothing is bought meanwhile", async ({ page }) => {
  await openCard(page, "light");
  const picker = page.getByTestId("gift-provider-picker");
  const buy = page.getByTestId("gift-quote-submit");
  await page.getByTestId("gift-mode-fixed").tap();
  await page.getByTestId("gift-amount-5000").tap();
  await picker.tap();
  await page.getByTestId("gift-offer-piggy").tap();
  await buy.tap();
  const step = page.getByTestId("gift-seller-step");
  await step.getByLabel("Email", { exact: true }).fill("fixture@example.invalid");
  await step.getByLabel("I accept the PiggyCards terms and conditions").check();
  await step.getByRole("button", { name: "Send email code" }).tap();
  await step.getByLabel("Email code", { exact: true }).fill("123456");
  const [brands, products] = await Promise.all([
    page.evaluateHandle(() => window.__dwFixture!.hold("gift_card_brands", undefined, true)),
    page.evaluateHandle(() => window.__dwFixture!.hold("gift_card_products", undefined, true)),
  ]);
  await step.getByRole("button", { name: "Verify email" }).tap();
  await expect(step).toHaveCount(0);
  for (const release of [brands, products]) {
    await expect(picker).toHaveAttribute("data-provider", "piggy");
    await expect(picker).toContainText("Checking price…");
    await expect(buy).toBeDisabled();
    await release.evaluate((go) => go());
  }
  await expect(picker).toHaveAttribute("data-provider", "piggy");
  await expect(page.getByTestId("gift-summary")).toContainText("Save 3.5%");
  await expect(buy).toHaveText("Buy");
  await expect(buy).toBeEnabled();
});

/** What the buyer chose on the purchase: none of it may change unasked. */
const choices = (page: Page) =>
  page.getByTestId("gift-purchase-pane").evaluate((pane) => {
    const find = (testId: string) => pane.querySelector(`[data-testid="${testId}"]`);
    return {
      seller: find("gift-provider-picker")?.getAttribute("data-provider"),
      fixed: find("gift-mode-fixed")?.getAttribute("aria-pressed"),
      typed: (find("gift-custom-input") as HTMLInputElement | null)?.value,
      picked: [...pane.querySelectorAll(".gift-chip-btn.is-selected")].map((el) => el.textContent),
      cards: find("gift-quantity-value")?.textContent ?? "1",
    };
  });

const PRICES = { ctx: "ctx_gift_card_merchant", piggy: "gift_card_products", bitrefill: "bitrefill_gift_card_merchant" } as const;

/** Every read of the seller's prices waits until the returned answer is given, then fails or is right. */
async function nextPrices(page: Page, seller: keyof typeof PRICES, fails: boolean) {
  const held = await page.evaluateHandle(({ command, fails }) => {
    const f = window.__dwFixture!;
    f.fail(command, fails ? "none" : null);
    const asked = () => f.calls.filter((c) => c === command).length;
    return { before: asked(), asked, release: f.hold(command, undefined, true) };
  }, { command: PRICES[seller], fails });
  return async () => {
    await expect.poll(() => held.evaluate((h) => h.asked() - h.before), "the prices are read").toBeGreaterThan(0);
    await page.waitForTimeout(100);
    return () => held.evaluate((h) => h.release());
  };
}

async function signInToCtx(page: Page) {
  const step = page.getByTestId("gift-seller-step");
  await page.getByTestId("gift-quote-submit").tap();
  await step.getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await step.getByRole("button", { name: "Send login code" }).tap();
  await step.getByLabel("Verification code", { exact: true }).fill("123456");
  return async () => {
    await step.getByRole("button", { name: "Verify" }).tap();
    await expect(step).toHaveCount(0);
  };
}

async function signInToPiggy(page: Page) {
  const step = page.getByTestId("gift-seller-step");
  await page.getByTestId("gift-provider-picker").tap();
  await page.getByTestId("gift-offer-piggy").tap();
  await page.getByTestId("gift-quote-submit").tap();
  await step.getByLabel("Email", { exact: true }).fill("fixture@example.invalid");
  await step.getByLabel("I accept the PiggyCards terms and conditions").check();
  await step.getByRole("button", { name: "Send email code" }).tap();
  await step.getByLabel("Email code", { exact: true }).fill("123456");
  return async () => {
    await step.getByRole("button", { name: "Verify email" }).tap();
    await expect(step).toHaveCount(0);
  };
}

/** Each way the prices of the seller chosen are read again: how it is set up, then what has them read. */
const READS: { name: string; seller: keyof typeof PRICES; total: string; ready: (page: Page) => Promise<() => Promise<void>> }[] = [
  {
    name: "CTX's, after the sign-in to it, for an amount nobody else sells",
    seller: "ctx",
    total: "$35.15",
    ready: async (page) => {
      await page.getByTestId("gift-mode-custom").tap();
      await page.getByTestId("gift-custom-input").fill("37");
      return signInToCtx(page);
    },
  },
  {
    name: "CTX's, after the sign-in to it, for an amount Bitrefill sells too",
    seller: "ctx",
    total: "$47.50",
    ready: async (page) => {
      await page.getByTestId("gift-mode-custom").tap();
      await page.getByTestId("gift-custom-input").fill("50");
      return signInToCtx(page);
    },
  },
  {
    name: "CTX's, back in the app",
    seller: "ctx",
    total: "$35.15",
    ready: async (page) => {
      await page.getByTestId("gift-mode-custom").tap();
      await page.getByTestId("gift-custom-input").fill("37");
      await (await signInToCtx(page))();
      await expect(page.getByTestId("gift-quote-submit")).toBeEnabled();
      return () => comeBack(page);
    },
  },
  {
    name: "PiggyCards', after the sign-in to it",
    seller: "piggy",
    total: "$48.25",
    ready: async (page) => {
      await page.getByTestId("gift-mode-fixed").tap();
      await page.getByTestId("gift-amount-5000").tap();
      return signInToPiggy(page);
    },
  },
  {
    name: "PiggyCards', back in the app with three cards chosen",
    seller: "piggy",
    total: "$72.39",
    ready: async (page) => {
      await page.getByTestId("gift-mode-fixed").tap();
      await page.getByTestId("gift-amount-5000").tap();
      await (await signInToPiggy(page))();
      await page.getByTestId("gift-amount-2500").tap();
      for (let i = 0; i < 2; i += 1) await page.getByTestId("gift-quantity-more").tap();
      await expect(page.getByTestId("gift-summary")).toContainText("3 × $25.00");
      return () => comeBack(page);
    },
  },
  {
    name: "Bitrefill's, back in the app",
    seller: "bitrefill",
    total: "$10.50",
    ready: async (page) => {
      await page.getByTestId("gift-mode-fixed").tap();
      await page.getByTestId("gift-amount-1000").tap();
      await page.getByTestId("gift-provider-picker").tap();
      await page.getByTestId("gift-offer-bitrefill").tap();
      return () => comeBack(page);
    },
  },
];

for (const { name, seller, total, ready } of READS) {
  test(`prices that come late or fail change nothing chosen: ${name}`, async ({ page }) => {
    await openCard(page, "light");
    const buy = page.getByTestId("gift-quote-submit");
    const read = await ready(page);
    const before = await choices(page);
    expect(before.seller).toBe(seller);
    const same = async (when: string) => expect(await choices(page), when).toEqual(before);

    const first = await nextPrices(page, seller, true);
    await read();
    const fail = await first();
    await same("while they are read");
    await fail();
    await expect(buy).toHaveText("Try again");
    await same("once they failed");
    const at = await places(page);

    for (const fails of [true, false]) {
      const next = await nextPrices(page, seller, fails);
      await buy.tap();
      const answer = await next();
      await same("while they are asked again");
      await expect(buy).toBeDisabled();
      expect(await places(page), "nothing moves").toEqual(at);
      await answer();
      if (!fails) break;
      await expect(buy).toHaveText("Try again");
      await same("once they failed again");
    }
    await expect(buy).toHaveText("Buy");
    await expect(buy).toBeEnabled();
    await same("once they are right");
    await expect(page.getByTestId("gift-summary")).toContainText(total);
  });
}

for (const mode of ["fixed", "custom"] as const) {
  test(`a seller picked in the list marks no amount under it (${mode})`, async ({ page }) => {
    await openCard(page, "light");
    const picker = page.getByTestId("gift-provider-picker");
    /** How each amount looks, and which is chosen. */
    const amounts = () =>
      page.getByTestId("gift-purchase-pane").evaluate((pane) =>
        [...pane.querySelectorAll(".gift-chip-btn, .gift-preset-btn")].map((el) => {
          const { backgroundColor, borderTopColor, boxShadow, color } = getComputedStyle(el);
          return { amount: el.textContent, chosen: el.classList.contains("is-selected"), pressed: el.getAttribute("aria-pressed"), look: [backgroundColor, borderTopColor, boxShadow, color].join(" | ") };
        }),
      );
    await page.getByTestId(`gift-mode-${mode}`).tap();
    if (mode === "fixed") await page.getByTestId("gift-amount-1000").tap();
    else await page.getByTestId("gift-custom-input").fill("10");
    await picker.tap();
    await page.keyboard.press("Escape");
    await page.waitForTimeout(300);
    const before = await amounts();
    expect(before.filter((a) => a.chosen).map((a) => a.amount)).toEqual(["$10"]);
    expect(new Set(before.map((a) => a.look)).size, "the one chosen looks different, the others alike").toBe(2);
    if (mode === "fixed") expect(before.map((a) => a.pressed)).toEqual(before.map((a) => String(a.chosen)));

    await picker.tap();
    await settle(page);
    const over = await page.getByTestId("gift-purchase-pane").evaluate((pane) => {
      for (const el of pane.querySelectorAll(":is(.gift-chip-btn, .gift-preset-btn):not(.is-selected)")) {
        const { left, top, width, height } = el.getBoundingClientRect();
        const [x, y] = [left + width / 2, top + height / 2];
        const seller = document.elementFromPoint(x, y)?.closest('[data-testid^="gift-offer-"]')?.getAttribute("data-testid")?.slice("gift-offer-".length);
        if (seller) return { x, y, seller };
      }
      return null;
    });
    expect(over, "a seller lies over an amount not chosen").not.toBeNull();
    await page.touchscreen.tap(over!.x, over!.y);
    await expect(picker).toHaveAttribute("aria-expanded", "false");
    await expect(picker).toHaveAttribute("data-provider", over!.seller);
    // WebKit draws a tap's hover up to a second later.
    await page.waitForTimeout(2_000);
    expect(await amounts()).toEqual(before);
  });
}

test("with every price failed the seller signed in to stays, whatever amount is typed and whoever answers first", async ({ page }) => {
  await openCard(page, "light");
  const picker = page.getByTestId("gift-provider-picker");
  const typed = page.getByTestId("gift-custom-input");
  const buy = page.getByTestId("gift-quote-submit");
  await page.getByTestId("gift-mode-custom").tap();
  await typed.fill("37");
  await (await signInToCtx(page))();
  await expect(buy).toBeEnabled();
  await page.evaluate(() => {
    for (const c of ["ctx_gift_card_merchant", "bitrefill_gift_card_merchant", "cardsrelay_gift_card_merchant"] as const) window.__dwFixture!.fail(c, "none");
  });
  await comeBack(page);
  await expect(buy).toHaveText("Try again");
  const at = await places(page);
  for (const amount of ["", "3", "37", "3", "50"]) {
    await typed.fill(amount);
    await expect(picker, `at ${amount}`).toHaveAttribute("data-provider", "ctx");
    expect(await places(page), `at ${amount}`).toEqual(at);
  }
  await expect(buy).toHaveText("Try again");

  await typed.fill("3");
  await page.evaluate(() => window.__dwFixture!.fail("bitrefill_gift_card_merchant", null));
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "bitrefill_gift_card_merchant").length);
  const before = await reads();
  await comeBack(page);
  await expect.poll(reads).toBeGreaterThan(before);
  await page.waitForTimeout(300);
  await expect(picker).toHaveAttribute("data-provider", "ctx");
  await typed.fill("50");
  await expect(picker).toHaveAttribute("data-provider", "ctx");
  await expect(buy).toHaveText("Try again");

  const ctx = await nextPrices(page, "ctx", false);
  await comeBack(page);
  const answer = await ctx();
  await picker.tap();
  await expect(page.getByTestId("gift-offer-bitrefill")).toContainText("$52.50");
  await page.keyboard.press("Escape");
  await expect(picker).toHaveAttribute("data-provider", "ctx");
  await expect(buy).toBeDisabled();
  await answer();
  await expect(buy).toHaveText("Buy");
  await expect(picker).toHaveAttribute("data-provider", "ctx");
  await expect(page.getByTestId("gift-summary")).toContainText("$47.50");
});

test("a seller whose prices fail after its sign-in stays chosen, says so and is asked again", async ({ page }) => {
  await openCard(page, "light");
  const picker = page.getByTestId("gift-provider-picker");
  const buy = page.getByTestId("gift-quote-submit");
  await page.getByTestId("gift-mode-custom").tap();
  await page.getByTestId("gift-custom-input").fill("50");
  await buy.tap();
  const step = page.getByTestId("gift-seller-step");
  await step.getByLabel("Email", { exact: true }).fill("ctx@example.invalid");
  await step.getByRole("button", { name: "Send login code" }).tap();
  await step.getByLabel("Verification code", { exact: true }).fill("123456");
  await page.evaluate(() => window.__dwFixture!.fail("ctx_gift_card_merchant", "none"));
  await step.getByRole("button", { name: "Verify" }).tap();
  await expect(step).toHaveCount(0);
  await expect(buy).toHaveText("Try again");
  await expect(picker).toHaveAttribute("data-provider", "ctx");
  await expect(picker).toContainText("Price unavailable");
  await expect(page.getByTestId("gift-custom-input")).toHaveValue("50");
  await expect(page.getByTestId("gift-notice")).toHaveText("CTX could not complete this request. Try again.");

  await page.evaluate(() => window.__dwFixture!.fail("ctx_gift_card_merchant", null));
  await buy.tap();
  await expect(buy).toHaveText("Buy");
  await expect(buy).toBeEnabled();
  await expect(picker).toHaveAttribute("data-provider", "ctx");
  await expect(page.getByTestId("gift-summary")).toContainText("$47.50");
});
