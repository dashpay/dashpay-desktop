import type { DexOrder } from "../../src/api/generated/types";
import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// A transaction's details name its swap with both amounts. On the narrowest phone, at every text size
// and in every language, they are whole: no ellipsis, inside the card, in reading order.
const SWAPS = [
  { direction: "sell", fromAmount: "0.2", toAmount: "0.000068", symbol: "BTC", status: "awaitingDeposit" },
  { direction: "sell", fromAmount: "1234.56789012", toAmount: "48211.123456", symbol: "USDC", status: "pending" },
  { direction: "buy", fromAmount: "48211.123456", toAmount: "1234.56789012", symbol: "USDC", status: "incomplete" },
] as const;

const LANGUAGES = ["en", "de", "es", "fr", "it", "pl", "pt-BR", "ru", "tr", "uk", "zh-Hans", "ja", "ko", "ar"];

async function openSwap(page: Page, swap: (typeof SWAPS)[number]) {
  await openPhone(page, "funded", "light", "&network=mainnet");
  await page.evaluate((s) => {
    const { world, emit } = window.__dwFixture!;
    const { summary, rows } = world.wallets[0];
    const txid = rows.find((r) => (s.direction === "sell" ? r.amount < 0 : r.amount > 0))!.txid;
    const order = {
      id: txid, provider: "near", assetId: s.symbol, chain: "ETH", expectedToAmount: s.toAmount, actualToAmount: null,
      toAddress: "0x0000000000000000000000000000000000000000", refundAddress: null, depositAddress: "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T", depositMemo: null,
      dashTxid: txid, outboundTxHash: null, explorerUrl: null, refundReason: null, createdAt: 0, expiresAt: null, updatedAt: 0,
      direction: s.direction, fromAmount: s.fromAmount, symbol: s.symbol, status: s.status,
    } satisfies DexOrder;
    world.swapOrders = { [summary.walletId]: [order] };
    emit({ kind: "historyChanged", network: world.launch.network.dirName, walletId: summary.walletId, txids: [] });
  }, swap);
  await page.getByTestId("tab-activity").tap();
  await page.locator("button.tx-row", { hasText: "→" }).first().tap();
  await page.getByTestId("tx-detail-swap").waitFor();
  await settle(page);
}

/** What keeps the row from being read: text cut or outside the card, a number split over two lines or
 * from its unit, a word under the button, or the amounts out of order (right-to-left languages). */
const problemsOf = (page: Page) =>
  page.getByTestId("tx-detail-swap").evaluate((row) => {
    const found = new Set<string>();
    const card = row.closest(".card-l1")!.getBoundingClientRect();
    const button = row.querySelector("button")!;
    const b = button.getBoundingClientRect();
    const walk = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
    const first: Record<string, DOMRect> = {};
    for (let n = walk.nextNode(); n; n = walk.nextNode()) {
      const range = document.createRange();
      for (const word of n.textContent!.matchAll(/\S+/g)) {
        range.setStart(n, word.index);
        range.setEnd(n, word.index + word[0].length);
        const rects = [...range.getClientRects()];
        const amounts = n.parentElement!.closest(".tx-detail-contact-name") !== null;
        if (amounts) first[word[0]] ??= rects[0];
        if (amounts && new Set(rects.map((r) => Math.round(r.top))).size > 1) found.add(`${word[0]} is split`);
        if (amounts && word[0] !== "→" && Math.abs(rects[0].top - n.parentElement!.getBoundingClientRect().top) > rects[0].height / 2) found.add(`${word[0]} is apart from its number`);
        for (const r of rects) {
          if (r.left < card.left - 0.5 || r.right > card.right + 0.5) found.add(`${word[0]} leaves the card`);
          if (!button.contains(n) && r.left < b.right - 0.5 && r.right > b.left + 0.5 && r.top < b.bottom - 0.5 && r.bottom > b.top + 0.5) found.add(`${word[0]} is under the button`);
        }
        for (let a = n.parentElement!; a !== row; a = a.parentElement!) {
          if (getComputedStyle(a).overflow !== "visible" && a.scrollWidth > a.clientWidth + 1) found.add(`${word[0]} is cut`);
        }
      }
    }
    for (const name of document.querySelectorAll<HTMLElement>('[data-testid="tx-detail-title"]')) {
      if (name.scrollWidth > name.clientWidth + 1) found.add("the heading is cut");
    }
    const [amount, arrow] = [Object.values(first)[0], first["→"]];
    if (amount.top > arrow.top + 2 || (Math.abs(amount.top - arrow.top) <= 2 && amount.left > arrow.left)) found.add("the amounts are out of order");
    return [...found];
  });

for (const swap of SWAPS) for (const scale of [1, 1.15, 1.3, 1.5]) {
  const text = swap.direction === "sell"
    ? `${swap.fromAmount} DASH → ${swap.toAmount} ${swap.symbol}`
    : `${swap.fromAmount} ${swap.symbol} → ${swap.toAmount} DASH`;
  test(`a transaction's details show its swap's amounts whole, text ×${scale}: ${text}`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 740 });
    await openSwap(page, swap);
    await page.evaluate((s) => document.documentElement.style.setProperty("--compact-text-scale", String(s)), scale);
    await expect(page.getByTestId("tx-detail-swap")).toContainText(text);
    const wrong: string[] = [];
    for (const language of LANGUAGES) {
      await page.evaluate((l) => window.__dwFixture!.setLanguage(l), language);
      await expect(page.locator("html")).toHaveAttribute("lang", language);
      await settle(page);
      wrong.push(...(await problemsOf(page)).map((p) => `${language}: ${p}`));
    }
    expect(wrong).toEqual([]);
  });
}

test("View contact arrives beside the contact's name and moves nothing", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "dashpay-history-contacts");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("dashpay_contacts", undefined, true));
  await page.getByTestId("tab-activity").tap();
  await page.locator("button.tx-row", { hasText: "Coffee refund" }).tap();
  const row = page.getByTestId("tx-detail-contact");
  await expect(row).toContainText("Bob Builder");
  await settle(page);
  await expect(page.getByTestId("tx-detail-view-contact")).toHaveCount(0);
  const before = (await row.boundingBox())!.height;
  await release.evaluate((r) => r());
  const button = page.getByTestId("tx-detail-view-contact");
  await expect(button).toBeVisible();
  expect((await row.boundingBox())!.height).toBe(before);
  const [name, view] = [(await row.locator(".tx-detail-contact-names").boundingBox())!, (await button.boundingBox())!];
  expect(view.x).toBeGreaterThanOrEqual(name.x + name.width);
});

test("transaction inputs and outputs keep their values, copy buttons and amounts in separate boxes", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "funded", "light");
  await page.getByTestId("tab-activity").tap();
  await page.locator("button.tx-row").first().tap();
  await page.getByTestId("tx-detail-facts").waitFor();
  await page.getByTestId("tx-detail-technical").tap();
  await page.getByTestId("tx-detail-inputs").waitFor();

  const problems = async () => page.evaluate(() => {
    const overlap = (a: DOMRect, b: DOMRect) => a.left < b.right - 0.5 && a.right > b.left + 0.5 && a.top < b.bottom - 0.5 && a.bottom > b.top + 0.5;
    const found: string[] = [];
    for (const row of document.querySelectorAll<HTMLElement>(".io-row")) {
      const ref = row.querySelector<HTMLElement>(".io-ref")?.getBoundingClientRect();
      const address = row.querySelector<HTMLElement>(".io-address")?.getBoundingClientRect();
      const amount = row.querySelector<HTMLElement>(".amount")?.getBoundingClientRect();
      if (ref && address && overlap(ref, address)) found.push("reference overlaps address");
      if (ref && amount && overlap(ref, amount)) found.push("reference overlaps amount");
      if (address && amount && overlap(address, amount)) found.push("address overlaps amount");
      if (amount && row.querySelector<HTMLElement>(".amount")!.getClientRects().length !== 1) found.push("amount wraps");
      for (const value of row.querySelectorAll<HTMLElement>(".copy-value")) {
        const button = value.querySelector<HTMLElement>(".copy-button")?.getBoundingClientRect();
        const content = value.firstElementChild?.getBoundingClientRect();
        if (button && content && overlap(button, content)) found.push("copy button overlaps its value");
        if (button && content && button.left < content.right - 0.5) found.push("copy button is before its value");
      }
    }
    return found;
  });

  for (const scale of [1, 1.3, 1.5]) {
    await page.evaluate((s) => document.documentElement.style.setProperty("--compact-text-scale", String(s)), scale);
    for (const language of ["en", "de", "ru"]) {
      await page.evaluate((l) => window.__dwFixture!.setLanguage(l), language);
      await expect(page.locator("html")).toHaveAttribute("lang", language);
      await settle(page);
      expect(await problems()).toEqual([]);
    }
  }
});
