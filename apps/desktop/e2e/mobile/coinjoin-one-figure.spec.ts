import { expect, test, type Page } from "./base";
import { authorize, sendFromDash } from "../helpers";
import { LANGS } from "../languageFit";
import { fromMore, openPhone, settle, tab } from "./phone";

// Coins mixing left on the CoinJoin account have one name ("in CoinJoin"), one figure (payments/coinJoinMoney:
// free + held after a round), and one action ("Return to wallet", which frees them over the screen), the same
// wherever they are said: in Send's From card, in Send's From list, beside Transfer's From. A Mixed source with
// nothing to send is not listed. No number under "in CoinJoin" differs from another at the same moment.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const inCoinJoin = (text: string) => [...text.matchAll(/([\d.]+) in CoinJoin/g)].map((m) => m[1]);

async function send(page: Page) {
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
}

test("held after a round: Send and Transfer say the same figure in CoinJoin, each with Return to wallet", async ({ page }) => {
  await openPhone(page, "coinjoin-held");
  await page.getByTestId("hero").waitFor();
  await send(page);
  await sendFromDash(page);
  const fold = page.getByTestId("pay-from-fold");
  // Said once, beside its action (a row of From's card), not again under the figure.
  const row = page.getByTestId("pay-from-coinjoin-free");
  await expect(row).toContainText("in CoinJoin");
  await expect(row).toContainText("Return to wallet");
  const sendSays = inCoinJoin(await row.innerText());
  expect(sendSays).toHaveLength(1);
  expect(inCoinJoin(await fold.innerText())).toEqual([]);
  await expect(page.getByText(/not usable here/)).toHaveCount(0);
  // One card: From, the CoinJoin row and Options touch.
  const [a, b, c] = await Promise.all([fold.boundingBox(), row.boundingBox(), page.getByTestId("pay-options-fold").boundingBox()]);
  expect(Math.abs(b!.y - (a!.y + a!.height))).toBeLessThanOrEqual(1);
  expect(Math.abs(c!.y - (b!.y + b!.height))).toBeLessThanOrEqual(1);
  // The From list: the action at its foot.
  await fold.tap();
  await expect(page.getByTestId("pay-from-core")).toBeVisible();
  await expect(page.getByTestId("pay-from-sheet-coinjoin-free")).toBeVisible();
  await page.getByTestId("pay-from-fold-sheet").getByRole("button", { name: "Close" }).first().tap();
  await page.getByTestId("compact-back").tap();
  await page.getByTestId("shortcut-transfer").tap();
  const free = page.getByTestId("transfer-coinjoin-free");
  await expect(free).toContainText("in CoinJoin");
  expect(inCoinJoin(await free.innerText())).toEqual(sendSays);
  // Return to wallet frees them in place, over Transfer, which stays as it was under it.
  await free.tap();
  await expect(page.getByTestId("return-to-core-sheet")).toBeVisible();
  await expect(page.getByTestId("transfer-sheet")).toHaveCount(1);
});

test("Return to wallet on Send keeps what was typed: the coins are freed over the form", async ({ page }) => {
  await openPhone(page, "coinjoin-held");
  await page.getByTestId("hero").waitFor();
  await send(page);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-from-coinjoin-free").tap();
  const sheet = page.getByTestId("return-to-core-sheet");
  await expect(sheet).toBeVisible();
  await sheet.getByRole("button", { name: "Close" }).first().tap();
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await expect(page.getByTestId("pay-amount")).toHaveValue(/0[.,]1/);
});

test("paying a contact, Return to wallet runs over Send: its passphrase sends the return, not Send's review", async ({ page }) => {
  await openPhone(page, "coinjoin-held-dashpay", "light", "&unlock=passphrase");
  await tab(page, "contacts");
  await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
  await page.getByTestId("contact-pay").tap();
  await expect(page.getByTestId("page-pay")).toBeVisible();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-from-coinjoin-free").tap();
  await expect(page.getByTestId("return-to-core-sheet")).toHaveCount(1);
  await authorize(page, page.getByTestId("return-to-core-confirm"));
  await expect(page.getByTestId("return-to-core-body")).toHaveAttribute("data-outcome", "done");
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
  await page.getByTestId("return-to-core-close").tap();
  await expect(page.getByTestId("return-to-core-sheet")).toHaveCount(0);
  await expect(page.getByTestId("pay-amount")).toHaveValue(/0[.,]1/);
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0);
});

test("where Send's figure spends CoinJoin's denominations itself, it names no other figure for them", async ({ page }) => {
  await openPhone(page, "coinjoin-move");
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("shortcut-transfer").tap();
  await expect(page.getByTestId("transfer-coinjoin-free")).toContainText("in CoinJoin");
  const transferSays = inCoinJoin(await page.getByTestId("transfer-coinjoin-free").innerText());
  expect(transferSays).toHaveLength(1);
  await page.getByTestId("transfer-sheet").getByRole("button", { name: "Close" }).first().tap();
  await send(page);
  const sendSays = inCoinJoin(await page.getByTestId("pay-from").innerText());
  // Either the same figure, or none: never a second number under the same name.
  if (sendSays.length) expect(sendSays).toEqual(transferSays);
});

test("a wallet with nothing mixed lists no Mixed source: never \"Mixed 0.00\"", async ({ page }) => {
  await openPhone(page, "funded");
  await page.getByTestId("hero").waitFor();
  await send(page);
  await page.getByTestId("pay-from-fold").tap();
  await expect(page.getByTestId("pay-from-core")).toBeVisible();
  await expect(page.getByTestId("pay-from-mixed")).toHaveCount(0);
  await expect(page.getByTestId("pay-from-sheet-coinjoin-free")).toHaveCount(0);
});

// A translation of "Return to wallet" is up to twice as long: the action goes under the figure, which is never cut.
for (const scale of [1, 1.3])
  test(`the figure beside Return to wallet is whole in every language on a 360-wide phone at text size ${scale}`, async ({ page }, info) => {
    test.slow();
    await page.setViewportSize({ width: 360, height: 780 });
    await openPhone(page, "coinjoin-held", "light", `&coinjoin=on&textScale=${scale}`, info.project.name.startsWith("android") ? "android" : "ios");
    await page.getByTestId("hero").waitFor();
    const cut: string[] = [];
    const measure = async (where: string, figure: string, action: string) => {
      for (const lang of ["en", ...LANGS]) {
        await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
        await expect(page.locator("html")).toHaveAttribute("lang", lang);
        await settle(page);
        const said = await page.evaluate(
          ([f, a]) => {
            const visible = (selector: string) => [...document.querySelectorAll<HTMLElement>(selector)].find((el) => el.getClientRects().length > 0)!;
            const [figure, action] = [visible(f), visible(a)];
            const range = document.createRange();
            range.selectNodeContents(figure);
            const text = range.getBoundingClientRect();
            const row = figure.closest("button, section")!.getBoundingClientRect();
            const other = action.getBoundingClientRect();
            const past = Math.max(row.left - text.left, text.right - row.right, figure.scrollWidth - figure.clientWidth);
            const over = Math.min(text.right, other.right) - Math.max(text.left, other.left) > 1 && Math.min(text.bottom, other.bottom) - Math.max(text.top, other.top) > 1;
            return { past: Math.round(past), over, amount: /\d/.test(figure.textContent ?? ""), action: Math.round(Math.max(row.left - other.left, other.right - row.right)) };
          },
          [figure, action] as const,
        );
        if (said.past > 1 || said.over || said.action > 1 || !said.amount) cut.push(`${where} ${lang}: ${JSON.stringify(said)}`);
      }
      await page.evaluate(() => window.__dwFixture!.setLanguage("en"));
    };
    await fromMore(page, "coinJoin");
    await expect(page.getByTestId("coinjoin-in")).toBeVisible();
    await measure("CoinJoin", ".coinjoin-in-figure", '[data-testid="coinjoin-return-open"]');
    await tab(page, "home");
    await send(page);
    await sendFromDash(page);
    await expect(page.getByTestId("pay-from-coinjoin-free")).toBeVisible();
    await measure("Send", '[data-testid="pay-from-coinjoin-free"] .coinjoin-free-figure', '[data-testid="pay-from-coinjoin-free"] .coinjoin-free-label');
    await page.getByTestId("pay-from-fold").tap();
    await expect(page.getByTestId("pay-from-sheet-coinjoin-free")).toBeVisible();
    await measure("Send's From list", '[data-testid="pay-from-sheet-coinjoin-free"] .coinjoin-free-figure', '[data-testid="pay-from-sheet-coinjoin-free"] .coinjoin-free-label');
    await page.getByTestId("pay-from-fold-sheet").getByRole("button", { name: "Close" }).first().tap();
    await page.getByTestId("compact-back").tap();
    await page.getByTestId("shortcut-transfer").tap();
    await expect(page.getByTestId("transfer-coinjoin-free")).toBeVisible();
    await measure("Transfer", '[data-testid="transfer-coinjoin-free"] .coinjoin-free-figure', '[data-testid="transfer-coinjoin-free"] .coinjoin-free-label');
    expect(cut).toEqual([]);
  });

test("on a 360-wide phone at text size 1.3 the swap covers no balance's name and Max no amount, in any language", async ({ page }, info) => {
  test.slow();
  await page.setViewportSize({ width: 360, height: 780 });
  await openPhone(page, "coinjoin-held", "light", "&coinjoin=on&textScale=1.3", info.project.name.startsWith("android") ? "android" : "ios");
  await page.getByTestId("hero").waitFor();
  const covered: string[] = [];
  const each = async (check: () => Promise<string | null>) => {
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await settle(page);
      const said = await check();
      if (said) covered.push(`${lang}: ${said}`);
    }
    await page.evaluate(() => window.__dwFixture!.setLanguage("en"));
  };
  await fromMore(page, "coinJoin");
  await expect(page.getByTestId("mix-amount-max")).toBeVisible();
  await each(() =>
    page.evaluate(() => {
      const max = document.querySelector('[data-testid="mix-amount-max"]')!.getBoundingClientRect();
      const drawn = [...document.querySelectorAll(".transfer-amount-row .amount-display *")].filter((el) => el.children.length === 0 && getComputedStyle(el).visibility !== "hidden").map((el) => el.getBoundingClientRect()).filter((r) => r.width > 1 && r.height > 1);
      const rtl = document.documentElement.dir === "rtl";
      const gap = Math.min(...drawn.map((r) => (rtl ? r.left - max.right : max.left - r.right)));
      return gap >= 0 ? null : `Max over the amount by ${(-gap).toFixed(1)} px`;
    }),
  );
  await tab(page, "home");
  await page.getByTestId("shortcut-transfer").tap();
  await expect(page.getByTestId("transfer-coinjoin-free")).toBeVisible();
  await each(() =>
    page.evaluate(() => {
      const swap = document.querySelector(".transfer-swap")!.getBoundingClientRect();
      const [x, y, radius] = [swap.left + swap.width / 2, swap.top + swap.height / 2, swap.width / 2];
      for (const name of document.querySelectorAll('.transfer-end:is([data-testid="transfer-from"], [data-testid="transfer-to"]) > .transfer-end-pool')) {
        const range = document.createRange();
        range.selectNodeContents(name);
        const box = range.getBoundingClientRect();
        // The letters, without the line's room over and under them.
        const letters = { left: box.left, right: box.right, top: box.top + box.height * 0.22, bottom: box.bottom - box.height * 0.22 };
        const apart = Math.hypot(x - Math.min(Math.max(x, letters.left), letters.right), y - Math.min(Math.max(y, letters.top), letters.bottom)) - radius;
        if (apart < 0) return `the swap over “${name.textContent}” by ${(-apart).toFixed(1)} px`;
      }
      return null;
    }),
  );
  expect(covered).toEqual([]);
});
