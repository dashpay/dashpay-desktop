import { expect, test, type Page } from "./base";
import { onePlainCoin } from "./fixtureCoins";
import { fromMore, giftSignInOnPhone, openActivity, openGiftOnPhone, openPhone, settle, tab } from "./phone";
import { sendFromDash } from "../helpers";

// The figures rule on a phone (format/amount.ts `short`): a list or a row never prints more than
// four decimals, and never "0.00" for an amount that is not zero (A-07, B-21, C-12). Scanned over
// the fixture's worlds: Home's history and balances, Activity, a contact's activity.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

/** `row`: a transaction's figure, never zero; a balance may be. `exact`: a figure the rule prints
 * exactly (a payment's own amount and fee on its result): any decimals, still no hyphen-minus. */
type Figure = { where: string; text: string; row: boolean; exact?: boolean };

async function figures(page: Page, where: string): Promise<Figure[]> {
  const read = (sel: string) => page.locator(sel).evaluateAll((els) => els.filter((e) => e.getClientRects().length > 0).map((e) => e.textContent ?? ""));
  const rows = await read(".tx-row-amount");
  const balances = await read("[data-testid='hero-breakdown'] .amount-number");
  return [...rows.map((text) => ({ where, text, row: true })), ...balances.map((text) => ({ where, text, row: false }))];
}

/** The digits of a figure: isolates, word joiners, signs, separators and the bound dropped. */
const digits = (text: string) => text.replace(/[⁦-⁩⁠  \s+−<-]/g, "");

function check(list: Figure[]) {
  expect(list.length, "figures measured").toBeGreaterThan(0);
  for (const { where, text, row, exact } of list) {
    const d = digits(text);
    const decimals = d.includes(".") ? d.split(".")[1].replace(/\D.*$/, "").length : 0;
    if (!exact) expect(decimals, `${where}: "${text}"`).toBeLessThanOrEqual(4);
    expect(text, `${where}: a hyphen-minus`).not.toMatch(/^[⁦]?-/);
    if (row) expect(d, `${where}: "${text}" reads zero`).not.toMatch(/^0\.0+$/);
  }
}

for (const scenario of ["funded", "coinjoin-held", "shielded-bounded", "dashpay-registered", "catching-up-payment"])
  test(`${scenario}: Home and Activity figures are short`, async ({ page }) => {
    await openPhone(page, scenario, "light", "", os(test.info().project.name));
    await page.getByTestId("hero").waitFor();
    await settle(page);
    const home = await figures(page, `${scenario} Home`);
    await openActivity(page);
    await settle(page);
    check([...home, ...(await figures(page, `${scenario} Activity`))]);
  });

test("a contact's activity figures are short (C-12)", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "", os(test.info().project.name));
  await tab(page, "contacts");
  await page.getByTestId("contact-row").filter({ hasText: "Bob" }).first().tap();
  await page.locator("#contact-detail-name").waitFor();
  await settle(page);
  check(await figures(page, "contact"));
});

/** Every figure inside the lines `selectors` match (several may share a line): at most four decimals
 * for Dash, two for a currency, and a minus that is U+2212, never a hyphen. */
async function lineFigures(page: Page, where: string, selectors: string[]) {
  const texts = await page.locator(selectors.join(", ")).evaluateAll((els) => els.filter((e) => e.getClientRects().length > 0).map((e) => e.textContent ?? ""));
  expect(texts.length, `${where}: lines measured`).toBeGreaterThan(0);
  for (const text of texts) {
    for (const m of text.matchAll(/(\$|€|£)?\d[\d,]*\.(\d+)/g)) expect(m[2].length, `${where}: "${text}"`).toBeLessThanOrEqual(m[1] ? 2 : 4);
    expect(text, `${where}: a hyphen-minus before a figure`).not.toMatch(/(^|\s)-\s?[$€£\d]/);
  }
}

test("CoinJoin's figures are short: what it holds, what Mix may take, the progress", async ({ page }) => {
  await openPhone(page, "tools-coinjoin", "light", "&coinjoin=on", os(test.info().project.name));
  await tab(page, "more");
  await page.getByTestId("more-coinJoin").tap();
  await page.getByTestId("coinjoin-status").waitFor();
  await settle(page);
  // Mix's line states a cap ("up to"): it is exact, its own test is in spend-audit (B-24).
  await lineFigures(page, "CoinJoin", ['[data-testid="coinjoin-in-amount"]', ".coinjoin-status .coinjoin-progress-row", ".coinjoin-status .coinjoin-mixed"]);
});

async function payFromDashWallet(page: Page) {
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-core").tap();
  await expect(page.getByTestId("pay-from-fold-sheet")).toHaveCount(0);
}

async function swapSell(page: Page) {
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-swap").tap();
  await page.getByTestId("dex-start-sell").tap();
  await page.getByTestId("dex-sell-external-available").waitFor();
  await payFromDashWallet(page);
  await settle(page);
}

test("Swap's sell caption is short and rounds down: 0.99999810 reads 0.9999, never 1.00", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet", os(test.info().project.name));
  await onePlainCoin(page, 99_999_810);
  await swapSell(page);
  await lineFigures(page, "Swap", ['[data-testid="dex-sell-external-available"]']);
  await expect(page.getByTestId("dex-sell-external-available")).toContainText("0.9999 DASH");
});

test("Swap's sell caption follows Settings ▸ Decimal places", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet", os(test.info().project.name));
  await onePlainCoin(page, 99_999_810);
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-decimals-row").tap();
  await page.getByTestId("settings-decimals-6").tap();
  await swapSell(page);
  await expect(page.getByTestId("dex-sell-external-available")).toContainText("0.999998 DASH");
});

test("Send to another chain: From is short and rounds down: 0.99999810 reads 0.9999", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet", os(test.info().project.name));
  await onePlainCoin(page, 99_999_810);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("0x00000000000000000000000000000000000000ab");
  await page.getByTestId("amount-keypad").waitFor();
  await settle(page);
  await payFromDashWallet(page);
  await expect(page.getByTestId("pay-from-value")).toContainText("0.9999 DASH");
  await lineFigures(page, "Send to another chain", ['[data-testid="pay-from-value"]']);
});

test("a gift card purchase's saving reads with a real minus, its figures to the cent", async ({ page }) => {
  await openPhone(page, "funded", "light", "&network=mainnet", os(test.info().project.name));
  await fromMore(page, "settings-advanced");
  await page.getByTestId("settings-gift-cards-piggycards").check();
  await page.getByTestId("compact-back").tap();
  await fromMore(page, "explore-spend");
  await giftSignInOnPhone(page);
  await openGiftOnPhone(page, "hudson market");
  await page.getByTestId("gift-amount-2500").tap();
  await page.getByTestId("gift-summary").waitFor();
  await lineFigures(page, "gift purchase", ['[data-testid="gift-summary"] dd']);
  await expect(page.getByTestId("gift-summary")).toContainText("−$");
});

test("My profile's credit balance: short on its row, the whole amount in its sheet (C-18)", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "", os(test.info().project.name));
  await page.evaluate(() => {
    window.__dwFixture!.world.dashpay.identities[0].balance = "184512345678";
  });
  await fromMore(page, "profile");
  const row = page.getByTestId("profile-balance-row");
  await expect(row).toContainText(/1\.8[45]/);
  check([{ where: "profile row", text: (await row.locator("bdi").first().textContent()) ?? "", row: false }]);
  await row.tap();
  await expect(page.getByTestId("profile-balance-row-sheet").getByTestId("profile-credits-figure")).toContainText("1.84512345 tDASH");
});

// A review the user confirms states the figure that is submitted: its rows are exact, never the short form a
// list uses (funds review 77c4f2d28: the proposal review read "12.35" for 12.34567891 per payment).
test("a proposal's review states its payments exactly", async ({ page }) => {
  await openPhone(page, "governance", "light", "", os(test.info().project.name));
  await fromMore(page, "masternodes");
  await page.getByTestId("masternodes-tabs-governance").tap();
  await page.getByTestId("governance-create").tap();
  await page.getByTestId("create-name").fill("desktop-translations");
  await page.getByTestId("create-url").fill("https://www.dashcentral.org/p/desktop-translations");
  await page.getByTestId("create-continue").tap();
  await expect(page.getByTestId("create-step-2")).toBeVisible();
  await page.getByTestId("create-count").tap();
  await page.getByTestId("create-count-3").tap();
  await page.getByTestId("create-amount").fill("12.34567891");
  await page.getByTestId("create-continue").tap();
  const payments = page.getByTestId("create-review-payments");
  await expect(payments).toBeVisible();
  // Each payment and their sum, every duff: 12.34567891 × 3 = 37.03703673.
  await expect(payments).toContainText("12.34567891");
  await expect(payments).toContainText("37.03703673");
});

test("a vote's sheet states the proposal's payment exactly", async ({ page }) => {
  await openPhone(page, "governance", "light", "", os(test.info().project.name));
  // 1500.12345678 per payment: a short form would read 1500.12.
  await page.evaluate(() => {
    const p = window.__dwFixture!.world.governance.proposals.find((x) => x.row.name === "dash-incubator-nov")!;
    p.row.paymentAmount = 150_012_345_678;
  });
  await fromMore(page, "masternodes");
  await page.getByTestId("masternodes-tabs-governance").tap();
  await page.getByTestId("proposal-row-dash-incubator-nov").tap();
  await page.getByTestId("proposal-vote").tap();
  const vote = page.getByTestId("vote-sheet");
  await expect(vote.locator(".mg-vote-amount")).toContainText("1500.12345678");
});

test("Repair's question about a possibly sent move states its coins and fee exactly", async ({ page }) => {
  await openPhone(page, "coinjoin-move", "light", "", os(test.info().project.name));
  await page.evaluate(() => void (window.__dwFixture!.world.coinjoin.drainUnknown = "stuck"));
  await fromMore(page, "tools-repair");
  await page.getByTestId("repair-resolve-shield/0/funding").tap();
  const sheet = page.getByTestId("repair-confirm");
  // 0.300003 of mixed coins and a 0.00000488 fee: a short form would read 0.30 and <0.0001.
  await expect(sheet).toContainText("0.300003");
  await expect(sheet).toContainText("0.00000488");
  await expect(page.getByTestId("repair-confirm-ok")).toContainText("0.00000488");
});

// Every review a phone confirms money on states its figures exactly: no row may read as a bound ("<0.0001"),
// and where the amount typed is a row of its own, it reads whole. One loop over the reviews the fixture opens.
// Not here yet (no cheap opener in the phone fixture): Move mixed, Return to Core, an identity's withdrawal,
// the vote and the proposal (these two have their own tests above).
const TYPED = "0.12345678";
const keyIn = async (page: Page, text: string) => {
  for (const k of text) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
};
const transferTo = (from: string | null, to: string | null, amount: string, go: string) => async (page: Page) => {
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-from").waitFor();
  for (const [end, pool] of [["from", from], ["to", to]] as const) {
    if (!pool) continue;
    await page.getByTestId(`transfer-${end}`).tap();
    await page.getByTestId(`transfer-picker-${pool}`).tap();
  }
  await keyIn(page, amount);
  await expect(page.getByTestId("transfer-continue")).toBeEnabled();
  await page.getByTestId("transfer-continue").tap();
  await expect(page.getByTestId(go)).toBeEnabled();
};
const topUpFrom = (source: "core" | "shielded" | "platform") => async (page: Page) => {
  await fromMore(page, "profile");
  await page.getByTestId("profile-balance-row").tap();
  await page.getByTestId("profile-top-up").tap();
  if (source !== "core") await page.getByTestId(`topup-source-${source}`).tap();
  await page.getByTestId("topup-next").tap();
  await expect(page.getByTestId("topup-pay")).toBeEnabled();
};
type Review = { name: string; scenario?: string; scope: string; typed?: string; open: (page: Page) => Promise<void> };
const REVIEWS: Review[] = [
  { name: "Dash → Shielded", scope: "transfer-sheet", open: transferTo(null, null, TYPED, "shielded-go") },
  { name: "Dash → Platform", scope: "transfer-sheet", open: transferTo(null, "platform", TYPED, "platform-fund-go") },
  { name: "Shielded → Dash", scope: "transfer-sheet", typed: TYPED, open: transferTo("shielded", "core", TYPED, "shielded-go") },
  { name: "Shielded → Platform", scope: "transfer-sheet", typed: TYPED, open: transferTo("shielded", "platform", TYPED, "shielded-go") },
  { name: "Platform → Shielded", scope: "transfer-sheet", typed: TYPED, open: transferTo("platform", "shielded", TYPED, "platform-shield-go") },
  { name: "Withdraw (Platform → Dash)", scope: "transfer-sheet", open: transferTo("platform", "core", "", "platform-move-go") },
  {
    name: "Send to an address",
    scope: "pay-confirm",
    typed: TYPED,
    open: async (page) => {
      await page.getByTestId("shortcut-send").tap();
      await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
      await page.getByTestId("compact-title").tap();
      await sendFromDash(page);
      await page.getByTestId("pay-amount").tap().catch(() => undefined);
      await keyIn(page, TYPED);
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      await page.getByTestId("pay-confirm-address").waitFor();
    },
  },
  {
    name: "Accept and pay",
    scenario: "dashpay-registered",
    scope: "pay-confirm",
    typed: TYPED,
    open: async (page) => {
      await page.getByTestId("shortcut-send").tap();
      await page.getByTestId("pay-address").tap();
      await page.getByTestId("pay-picker-row").filter({ has: page.locator(".contact-row-name", { hasText: "Grace Hopper" }) }).first().tap();
      await sendFromDash(page);
      await page.getByTestId("pay-amount").tap().catch(() => undefined);
      await keyIn(page, TYPED);
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      await page.getByTestId("pay-confirm-accept").waitFor();
    },
  },
  { name: "Top Up from Dash", scenario: "dashpay-registered", scope: "topup-body", open: topUpFrom("core") },
  { name: "Top Up from Shielded", scenario: "dashpay-registered", scope: "topup-body", open: topUpFrom("shielded") },
  { name: "Top Up from Platform", scenario: "dashpay-registered", scope: "topup-body", open: topUpFrom("platform") },
  {
    name: "Top Up while accepting a contact",
    scenario: "dashpay-low-credits",
    scope: "topup-body",
    open: async (page) => {
      await page.getByTestId("tab-contacts").tap();
      await page.getByTestId("contact-row").filter({ hasText: "heidi" }).first().tap();
      await page.getByTestId("contact-accept").tap();
      await page.getByTestId("grant-sheet-biometric").tap();
      await expect(page.getByTestId("topup-body")).toHaveAttribute("data-step", "confirm");
    },
  },
  {
    name: "Repair: a possibly sent move into Shielded",
    scenario: "coinjoin-move",
    scope: "repair-confirm",
    open: async (page) => {
      await page.evaluate(() => void (window.__dwFixture!.world.coinjoin.drainUnknown = "stuck"));
      await fromMore(page, "tools-repair");
      await page.getByTestId("repair-resolve-shield/0/funding").tap();
      await page.getByTestId("repair-confirm").waitFor();
    },
  },
];

for (const r of REVIEWS)
  test(`the ${r.name} review states every figure exactly`, async ({ page }) => {
    await openPhone(page, r.scenario ?? "funded", "light", "", os(test.info().project.name));
    await r.open(page);
    await settle(page);
    const scope = page.getByTestId(r.scope);
    const text = (await scope.innerText()).replace(/[⁦-⁩⁠]/g, "");
    expect(text, `${r.name}: a figure reads as a bound`).not.toMatch(/<\s?\$?\s?\d/);
    if (r.typed) expect(text, `${r.name}: the amount typed`).toContain(r.typed);
  });

/** The figures under `root` matching `sel`, as shown. */
async function read(page: Page, sel: string, where: string, extra: Partial<Figure> = {}): Promise<Figure[]> {
  const texts = await page.locator(sel).evaluateAll((els) => els.filter((e) => e.getClientRects().length > 0).map((e) => e.textContent ?? ""));
  return texts.map((text) => ({ where, text, row: true, ...extra }));
}

test("Receive's requests state their amount to the duff, in the list and in the request's sheet", async ({ page }) => {
  await page.addInitScript(() => void (navigator.share = async () => undefined));
  await openPhone(page, "fiat-testnet-dash-only", "light", "", os(test.info().project.name));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-receive").tap();
  await page.getByTestId("receive-qr").waitFor();
  await page.getByTestId("request-fold").tap();
  await page.getByTestId("request-amount").tap();
  for (const k of "0.12345678") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await expect(page.getByTestId("request-create")).toBeEnabled();
  await page.getByTestId("request-create").tap();
  await page.getByTestId("request-qr").waitFor();
  await settle(page);
  const ask = await read(page, "[data-testid='request-ask'] .amount-number", "request sheet", { exact: true });
  await page.getByTestId("request-sheet").getByRole("button", { name: "Close" }).tap();
  await page.getByTestId("requests-rows").waitFor();
  await settle(page);
  check([...ask, ...(await read(page, "[data-testid='requests-rows'] .request-row-amount .amount-number", "requests", { exact: true }))]);
});

test("Send's result: its own amount and fee exactly, no hyphen-minus, never a zero", async ({ page }) => {
  await openPhone(page, "fiat-testnet-dashpay", "light", "", os(test.info().project.name));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-confirm-send")).toBeEnabled({ timeout: 15_000 });
  await page.getByTestId("pay-confirm-send").tap();
  await page.getByTestId("pay-result").waitFor();
  await settle(page);
  check(await read(page, "[data-testid='pay-result'] .result-amount .amount-number", "sent", { exact: true }));
});
