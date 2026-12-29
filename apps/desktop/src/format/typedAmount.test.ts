import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { describe, expect, it, vi } from "vitest";
import type { DisplayUnit } from "../api/generated/types";
import { IpcBackend } from "../api/tauri";
import { ui } from "../app/ui";
import { tokenUnits, typedTokens } from "../dashpay/tokens";
import { limitCredits } from "../dashpay/connect";
import { dashStringToDuffs, dexAmountProblem, normalizeDecimalInput } from "../dex/amount";
import { shareBasisPoints } from "../masternodes/registration";
import { parseAmount } from "../fixture/send";
import { parseDash, parsePercent } from "../masternodes/shared";
import { amountProblem, parseCents } from "../screens/giftCards/model";
import { fiatAmountToDuffs, parseAssetAmount, parseDisplayUnitAmount } from "../screens/pay/externalAmount";
import { keyed } from "../components/AmountInput";
import { parseFiat } from "./fiat";
import { typedAmount } from "./typedAmount";

const DASH = 100_000_000;
// The engine's reading (dw-units `parse`) of what the backend hands it.
const asked: string[] = [];
vi.mock("../api/generated/commands", async (original) => ({
  ...(await original<object>()),
  parseAmount: async (text: string, unit: DisplayUnit) => (asked.push(text), parseAmount(text, unit)),
}));
/** What could be two numbers, or is none: no field may read a number from it. */
const REFUSED = ["1,234", "12,345", "123,456", "1,000", "1.234,50", "1,234.50", "1,234,567", "1.234.567", "1'234,50", "1’234,50", "1 23,5", "1,5,", ",,", "12,5a", "1٫5", "1,2 3"];

describe("a typed amount", () => {
  it("takes a comma for the point where it can be nothing else", () => {
    for (const [typed, read] of [["12,5", "12.5"], [" 12,50 ", "12.50"], ["0,234", "0.234"], ["1234,567", "1234.567"], ["1,2345", "1.2345"], ["0,", "0."], [",5", ".5"], ["1 234,50", "1234.50"], ["1\u00a0234,5", "1234.5"], ["12\u202f345\u2009678,9", "12345678.9"]]) expect(typedAmount(typed), typed).toBe(read);
  });

  it("refuses what could be two numbers", () => {
    for (const typed of REFUSED.filter((t) => t.includes(","))) expect(typedAmount(typed), typed).toBeNull();
  });

  it("leaves text without a comma as it was typed", () => {
    for (const typed of ["", "12", "12.5", " 1 234.5", ".", "1.234", "1.234.567", "-1", "abc", "1'234.5"]) expect(typedAmount(typed), typed).toBe(typed);
  });

  it("refuses a point that may group too, beside numbers grouped so", () => {
    expect(["1.234", "123.456", "12.5", "0.125", "1.2345", "1234.567", "1,234", "1,5"].map((t) => typedAmount(t, true))).toEqual([null, null, "12.5", "0.125", "1.2345", "1234.567", null, "1.5"]);
  });
});

/** Every reader of a typed amount: what it makes of a text, as a number, or `null`. */
const READERS: Record<string, (text: string) => number | null | Promise<number | null>> = {
  parseFiat: (t) => { const v = parseFiat(t, "EUR"); return v === null ? null : Number(v) / 100; },
  fiatAmountToDuffs: (t) => { const v = fiatAmountToDuffs(t, "1", "EUR"); return v.kind === "ok" ? v.duffs / DASH : null; },
  parseDisplayUnitAmount: (t) => { const v = parseDisplayUnitAmount(t, "dash"); return v.kind === "ok" ? v.duffs / DASH : null; },
  parseAssetAmount: (t) => { const v = parseAssetAmount(t, 8); return v.kind === "ok" && Number(v.normalized) === v.value ? v.value : null; },
  normalizeDecimalInput: (t) => { const v = normalizeDecimalInput(t); return v === null ? null : Number(v); },
  dashStringToDuffs: (t) => { const v = dashStringToDuffs(t); return v === null ? null : v / DASH; },
  parseCents: (t) => { const v = parseCents(t); return v === null ? null : v / 100; },
  parseDash: (t) => { const v = parseDash(t); return v === null ? null : v / DASH; },
  limitCredits: (t) => { const v = limitCredits(t); return v === null ? null : Number(v) / 1e11; },
  parsePercent: (t) => { const v = parsePercent(t); return v === null ? null : v / 100; },
  shareBasisPoints: (t) => { const v = shareBasisPoints(t); return v === null ? null : v / 100; },
  tokenUnits: (t) => { const v = tokenUnits(t, 4); return v === null ? null : Number(v) / 10_000; },
  parseAmount: async (t) => {
    asked.length = 0;
    const duffs = await new IpcBackend("fixture").parseAmount(t, "dash");
    expect(asked.join(), "no comma reaches the engine").not.toContain(",");
    return duffs === null ? null : duffs / DASH;
  },
};

describe("every reader of a typed amount", () => {
  for (const [name, read] of Object.entries(READERS))
    it(`${name} reads "12,5" as "12.5" and nothing from what is unclear`, async () => {
      expect([await read("12.5"), await read("12,5"), await read("12,50")]).toEqual([12.5, 12.5, 12.5]);
      for (const typed of REFUSED) expect(await read(typed), typed).toBeNull();
    });

  it("says why, where it says why", () => {
    const range = { min: 100, max: 1_000_000, wholeDollarsOnly: false };
    expect([amountProblem("12,50", range), amountProblem("1,000", range), amountProblem("12,50", { ...range, wholeDollarsOnly: true })]).toEqual([null, "invalid", "whole"]);
    expect([dexAmountProblem("12,5", 8), dexAmountProblem("1,000", 8), dexAmountProblem("1.234,5", 8), dexAmountProblem("0,00", 8), dexAmountProblem("-1,5", 8)]).toEqual([null, "comma", "comma", "notPositive", "notPositive"]);
  });

  it("names a token amount as it is sent, and refuses the group its balance shows", () => {
    expect(typedTokens("12,5")).toBe("12.5");
    const { language } = ui.get().prefs;
    ui.set({ prefs: { ...ui.get().prefs, language: "de" } });
    try {
      expect([tokenUnits("1.234", 4), tokenUnits("1,5", 4)]).toEqual([null, "15000"]);
      // Zeros past the decimals keep a three-place amount sendable.
      expect([tokenUnits("1.2340", 3), tokenUnits("1,2340", 3), tokenUnits("1.2345", 3)]).toEqual(["1234", "1234", null]);
    } finally {
      ui.set({ prefs: { ...ui.get().prefs, language } });
    }
    expect(tokenUnits("1.234", 4)).toBe("12340");
    expect([tokenUnits("10.000", 2), tokenUnits("1.000", 0)], "a thousand to some, more decimals than the token has").toEqual([null, null]);
  });

  it("the app's keypad adds no point to a pasted comma", () => {
    expect([keyed("12,5", ".", false), keyed("12", ".", false), keyed("12,5", "0", false)]).toEqual(["12,5", "12.", "12,50"]);
  });
});

// A field for an amount is an `AmountInput` or asks for a decimal keyboard. Each is here with the path of its text, from
// the field to one of READERS, as the code has it: a link that goes missing fails, and a new field says its own path.
type Link = string | [file: string, code: string];
/** `useAmountField`: the text settles, then the engine reads it. */
const AMOUNT_FIELD: Link[] = [["screens/pay/form.tsx", "const typed = text.trim();"], ["screens/pay/form.tsx", "const checked = useDebounced(typed, SETTLE_MS);"], ["screens/pay/form.tsx", "queryFn: () => b.parseAmount(checked, shown.unit),"]];
/** `useFiatEntry`: the field's text is Dash, or money it converts. */
const FIAT_ENTRY: Link[] = [["fiat/entry.tsx", "const minor = parseFiat(text, rate.currency);"], ["fiat/entry.tsx", "amount.setText(text);"]];
/** `usePayAmount`: both. */
const PAY_AMOUNT: Link[] = [["screens/pay/form.tsx", "const amount = useAmountField(shown, initial);"], ["screens/pay/form.tsx", "fiat: useFiatEntry(shown, amount)"], ...AMOUNT_FIELD, ...FIAT_ENTRY];
const FIELDS: Record<string, { fields: number; path: Link[] }> = {
  "screens/Receive.tsx": { fields: 2, path: ["value={fiat.value}", "useFiatEntry(shown, { text: amountText, ", "const amt = amountText.trim();", "const checked = useDebounced(amt, 300);", "b.parseAmount(checked, shown.unit)", "b.parseAmount(amt, shown.unit)", "parseDisplayUnitAmount(amt, shown.unit)", ...FIAT_ENTRY] },
  "screens/Transactions.tsx": { fields: 2, path: ["value={minText}", "const min = useDebounced(minText.trim(), ", "backend.parseAmount(min, shown.unit)"] },
  "screens/TransferSheet.tsx": { fields: 1, path: ["value={hidden ? mask : text}", "const text = walletText.trim();", "b.parseAmount(text, shown.unit)"] },
  "screens/coinjoin/MixAmountForm.tsx": { fields: 1, path: ["value={hidden ? mask : flow.text}", "const text = flow.text.trim();", "b.parseAmount(text, shown.unit)"] },
  "screens/dashpay/AppConnectSheet.tsx": { fields: 1, path: ["value={flow.limit}", "flow.limitValid()", ["dashpay/connect.ts", "validLimit(this.limit, "], ["dashpay/connect.ts", "const credits = limitCredits(text);"], ["dashpay/connect.ts", "limitCredits(this.limit)"]] },
  "screens/dashpay/TokenSendSheet.tsx": { fields: 2, path: ["value={amount}", "const raw = tokenUnits(amount, token.decimals);"] },
  "screens/dashpay/TopUpSheet.tsx": { fields: 2, path: ['value={choice.kind === "other" ? choice.text : ""}', 'const text = choice.kind === "other" ? choice.text.trim() : "";', "const checked = useDebounced(text, 300);", "b.parseAmount(checked, shown.unit)"] },
  "screens/dashpay/WithdrawSheet.tsx": { fields: 1, path: ["value={flow.text}", "const text = flow.text.trim();", "const checked = useDebounced(text, 300);", "b.parseAmount(checked, shown.unit)"] },
  "screens/dex/DexPage.tsx": { fields: 1, path: ["value={amountText}", "normalizeDecimalInput(amountText)", "normalizeDecimalInput(debouncedAmount)", "amountProblemText(t, amountText, asset.symbol, asset.decimals)", "dexAmountProblem(text, decimals)"] },
  "screens/giftCards/PurchasePane.tsx": { fields: 1, path: ["value={customInput}", "parseCents(customInput)"] },
  "screens/marketplace/TradeSheets.tsx": { fields: 1, path: ["value={text}", "const price = text.trim();", "b.parseAmount(price, fmt.unit)"] },
  "screens/masternodes/CreateProposalSheet.tsx": { fields: 1, path: ["value={amount.text}", "const amount = useAmountField(shown, ", ...AMOUNT_FIELD] },
  "screens/masternodes/RegisterSheet.tsx": { fields: 1, path: ["value={d.operatorShare}", "buildRequest(d, keyData)", "stepErrors(step, d, ", ["masternodes/registration.ts", "operatorReward: shareBasisPoints(d.operatorShare)"], ["masternodes/registration.ts", "if (shareBasisPoints(d.operatorShare) === null)"]] },
  "screens/masternodes/Rewards.tsx": { fields: 1, path: ["value={amount}", "backend.parseAmount(amount.trim(), shown.unit)"] },
  "screens/masternodes/SharedMaintenance.tsx": { fields: 1, path: ["value={amount.text}", "const amount = useAmountField(shown, ", ...AMOUNT_FIELD] },
  "screens/masternodes/SharedSetup.tsx": { fields: 3, path: ["value={r.amount}", "parseDash(r.amount)", 'value={period === 0 ? "0" : penalty}', "parseDash(penalty)", "value={operatorShare}", "parsePercent(operatorShare)"] },
  "screens/pay/CoinControl.tsx": { fields: 1, path: ["value={text}", "const custom = useDebounced(text.trim(), 300);", 'b.parseAmount(custom, "dash")'] },
  "screens/pay/ExternalAmountFields.tsx": { fields: 2, path: ["value={amount.value}", ": text;", "parseDisplayUnitAmount(text, shown.unit)", "fiatAmountToDuffs(text, ", "parseAssetAmount(value, "] },
  "screens/pay/MoreRecipients.tsx": { fields: 1, path: ["value={fiat.value}", "const { fiat } = amount;", "const amount = usePayAmount(shown, ", ...PAY_AMOUNT] },
  "screens/pay/PayFromBalance.tsx": { fields: 1, path: ["value={fiat.value}", "const { fiat } = amount;", "amount: ReturnType<typeof usePayAmount>;", ["screens/pay/Pay.tsx", "usePayAmount(shown, "], ...PAY_AMOUNT] },
  "screens/pay/form.tsx": { fields: 2, path: ["value={fiat.value}", "const { fiat } = amount;", "amount: ReturnType<typeof usePayAmount>;", 'amount: Pick<ReturnType<typeof usePayAmount>, "fiat" | "duffs">;', ...PAY_AMOUNT] },
};

/** Decimals no one types: a shown amount, scanned payment links, a quote, an export. */
const NOT_TYPED = ["components/sheet.tsx", "dex/address.ts", "dex/sell.ts", "dex/uri.ts", "history/taxCsv.ts"];

describe("every field for an amount", () => {
  const src = resolve(import.meta.dirname, "..");
  const read = (f: string) => readFileSync(join(src, f), "utf8");
  const files = readdirSync(src, { recursive: true, encoding: "utf8" }).filter((f) => /\.tsx?$/.test(f) && !/\.test\.tsx?$/.test(f) && !f.startsWith("fixture")).map((f) => f.replaceAll("\\", "/"));

  it("has a reader named here", () => {
    const found = Object.fromEntries(files.filter((f) => f.endsWith(".tsx") && f !== "components/AmountInput.tsx").map((f) => [f, (read(f).match(/<AmountInput\b|inputMode=(?:"decimal"|\{[^}]*"decimal")/g) ?? []).length]).filter(([, n]) => n));
    expect(found, "Read its text with one of READERS, and add its path to FIELDS").toEqual(Object.fromEntries(Object.entries(FIELDS).map(([f, { fields }]) => [f, fields])));
  });

  for (const [f, { path }] of Object.entries(FIELDS))
    it(`${f}: what is typed reaches its reader`, () => {
      for (const link of path) {
        const [file, code] = typeof link === "string" ? [f, link] : link;
        expect(read(file).includes(code), `${file}: ${code}`).toBe(true);
      }
    });

  it("asks the engine only through the backend, which reads the comma first", () => {
    expect(files.filter((f) => /\bcmd\.parseAmount\(/.test(read(f)))).toEqual(["api/tauri.ts"]);
  });

  it("is read nowhere by a pattern of its own", () => {
    // A pattern for a whole decimal: digits, a point, digits, from start to end.
    const own = files.filter((f) => /\/\^[^/\n]*(?:\\d|\[0-9\])[^/\n]*(?:\\\.|\[\.,\])[^/\n]*(?:\\d|\[0-9\])[^/\n]*\$\//.test(read(f)) && !/\btypedAmount\(/.test(read(f)));
    expect(own.toSorted(), "Read a typed amount with typedAmount; anything else is named here").toEqual(NOT_TYPED);
  });
});
