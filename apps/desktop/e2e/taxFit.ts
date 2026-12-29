import { expect, type Locator, type Page } from "@playwright/test";
import { en } from "../src/i18n/en";
import { TRANSLATED } from "../src/i18n/testing";

// The tax category labels in every language (e2e/mobile/tax-labels-fit.spec.ts, e2e/tax-labels-fit-window.spec.ts):
// each label's text, read from its Range, in as many lines as English draws it and inside every box that clips it.

export type TaxClass = "income" | "expense" | "transferIn" | "transferOut" | "internal";
export const CLASSES: readonly TaxClass[] = ["income", "expense", "transferIn", "transferOut", "internal"];
export const LANGS: readonly string[] = ["en", ...TRANSLATED.map((l) => l.tag)];

export function taxLabel(lang: string, c: TaxClass): string {
  const own = TRANSLATED.find((l) => l.tag === lang)?.overrides[`activity.tax.${c}`];
  return String(own ?? en.activity.tax[c]);
}

/** The categories by their label's length in `lang`, longest first. */
export const byLength = (lang: string): TaxClass[] => [...CLASSES].sort((a, b) => [...taxLabel(lang, b)].length - [...taxLabel(lang, a)].length);

type Row = { txid: string; txType: string; amount: number; ownMove?: boolean };

/** The category a record gets by itself (history/taxCategory.ts `defaultTaxClass`). */
export function defaultClass(r: Row): TaxClass {
  if (r.ownMove === true) return "internal";
  if (["sendToSelf", "coinJoinMixing", "coinJoinCollateralPayment", "coinJoinMakeCollaterals", "coinJoinCreateDenominations", "masternodeRegistration", "masternodeUpdate"].includes(r.txType)) return "internal";
  if (["generated", "recvWithAddress", "recvFromOther", "recvWithCoinJoin", "dustReceive"].includes(r.txType)) return "income";
  if (["sendToAddress", "sendToOther", "coinJoinSend", "dataTransaction"].includes(r.txType)) return "expense";
  if (r.txType === "assetLock") return "transferOut";
  if (r.txType === "platformTransfer") return r.amount >= 0 ? "transferIn" : "transferOut";
  return r.amount >= 0 ? "income" : "expense";
}

/** A listed record whose own category has the longest label in `lang` the list offers, and that category. */
export async function longestRow(page: Page, lang: string, rowSelector: string): Promise<{ txid: string; c: TaxClass }> {
  const rows = (await page.evaluate(() => window.__dwFixture!.world.wallets[0].rows.map((r) => ({ txid: r.txid, txType: r.txType, amount: r.amount, ownMove: r.ownMove })))) as Row[];
  for (const c of byLength(lang))
    for (const r of rows.filter((r) => defaultClass(r) === c))
      if ((await page.locator(`${rowSelector}[data-txid="${r.txid}"]`).count()) > 0) return { txid: r.txid, c };
  throw new Error("no listed record");
}

const AS: Record<TaxClass, { txType: string; sign: number }> = {
  income: { txType: "recvWithAddress", sign: 1 },
  expense: { txType: "sendToAddress", sign: -1 },
  transferIn: { txType: "platformTransfer", sign: 1 },
  transferOut: { txType: "assetLock", sign: -1 },
  internal: { txType: "sendToSelf", sign: -1 },
};

/** Makes the first listed confirmed record one whose own category is `c`, and returns it. */
export async function rowAs(page: Page, rowSelector: string, c: TaxClass): Promise<string> {
  const listed = await page.locator(`${rowSelector}[data-txid]`).evaluateAll((els) => els.map((e) => e.getAttribute("data-txid")!));
  const as = AS[c];
  return page.evaluate(
    ({ listed, as }) => {
      const f = window.__dwFixture!;
      const w = f.world.wallets[0];
      const txid = listed.find((id) => w.rows.some((r) => r.txid === id && r.status.kind === "confirmed"))!;
      w.rows = w.rows.map((r) => (r.txid === txid ? { ...r, txType: as.txType as never, amount: as.sign * Math.abs(r.amount), ownMove: false } : r));
      f.emit({ kind: "historyChanged", network: f.world.launch.network.dirName, walletId: w.summary.walletId, txids: [txid] });
      return txid;
    },
    { listed, as },
  );
}

export type Fit = { text: string; lines: number; cut: boolean };

/** The element's text as drawn: its lines (by the Range's rects) and whether any of it lies past a box that
 * clips it, the viewport, or behind an ellipsis. */
export function fit(target: Locator): Promise<Fit> {
  return target.evaluate((el) => {
    const range = document.createRange();
    range.selectNodeContents(el);
    const rects = [...range.getClientRects()].filter((r) => r.width > 0.5 && r.height > 0.5);
    const tops: number[] = [];
    for (const r of rects) if (!tops.some((t) => Math.abs(t - r.top) < r.height / 2)) tops.push(r.top);
    let left = 0;
    let right = document.documentElement.clientWidth;
    let ellipsis = false;
    for (let a: Element | null = el; a && a !== document.documentElement; a = a.parentElement) {
      const cs = getComputedStyle(a);
      if (cs.overflowX !== "visible" || cs.clipPath !== "none") {
        const b = a.getBoundingClientRect();
        left = Math.max(left, b.left);
        right = Math.min(right, b.right);
      }
      if (cs.textOverflow === "ellipsis" && (a as HTMLElement).scrollWidth > (a as HTMLElement).clientWidth + 0.5) ellipsis = true;
    }
    const cut = ellipsis || rects.some((r) => r.right > right + 0.5 || r.left < left - 0.5);
    return { text: el.textContent ?? "", lines: tops.length, cut };
  });
}

/** Every measured label of one language against English's: no more lines, and nothing cut that English draws
 * whole. */
export function expectFits(lang: string, got: Record<string, Fit>, english: Record<string, Fit>) {
  for (const [key, f] of Object.entries(got)) {
    const say = `${lang} ${key}: "${f.text}" ${JSON.stringify(f)} (English ${JSON.stringify(english[key])})`;
    if (!english[key]?.cut) expect(f.cut, say).toBe(false);
    expect(f.lines, say).toBeLessThanOrEqual(english[key]?.lines ?? 1);
  }
}
