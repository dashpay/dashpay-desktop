import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { Utxo } from "../api/generated/types";
import { display } from "../format/display";
import { LANGUAGES } from "../i18n";
import { notPayable, notSelectable, notShieldable } from "../screens/pay/model";
import { CoinTable, dayAndTime, longestFigure } from "./coins";

const coin = (vout: number, coinjoinRounds: number | null): Utxo => ({
  outpoint: { txid: "ab".repeat(32), vout },
  address: "yXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd",
  amount: 10_000_100,
  confirmations: 1,
  blockHeight: 100,
  timestamp: null,
  instantLocked: false,
  chainLocked: false,
  userLocked: false,
  reserved: false,
  label: null,
  isChange: false,
  isCoinbase: false,
  coinjoinDenominated: coinjoinRounds !== null,
  coinjoinRounds,
  coinjoinAccount: coinjoinRounds !== null,
  spendable: true,
  assetLockSpendable: true,
  excluded: null,
  pendingUnproven: false,
  dustLocked: false, masternodeHeld: false, receivedUnconfirmed: false,
});

const rowsOf = (coins: Utxo[], why = notSelectable, selected: string[] = []) => {
  const html = renderToStaticMarkup(
    createElement(CoinTable, {
      coins,
      shown: display({ unit: "dash", decimalDigits: 2 }, { kind: "testnet", dirName: "testnet", unitName: "tDASH" }),
      selected: new Set(selected),
      onToggle: () => {},
      why,
    }),
  );
  return coins.map((_, vout) => html.split(`data-testid="coin-abababab-${vout}"`)[1]?.split("</tr>")[0] ?? "");
};

describe("the coin table's figure column", () => {
  it("measures a wallet's whole list, longer than any call's argument limit", () => {
    const shown = display({ unit: "dash", decimalDigits: 2 }, { kind: "testnet", dirName: "testnet", unitName: "tDASH" });
    const coins = Array.from({ length: 500_000 }, (_, i) => ({ ...coin(i, null), amount: i === 123_456 ? 2_000_000_000 : 10_000_100 }));
    expect(longestFigure(coins, shown.full)).toBe(shown.full(2_000_000_000).length);
    expect(longestFigure([], shown.full)).toBe(0);
  });
});

describe("coin status (#1684)", () => {
  it("names a CoinJoin coin's rounds without calling an unfinished coin mixed", () => {
    const [zero, one, two, plain] = rowsOf([coin(0, 0), coin(1, 1), coin(2, 2), coin(3, null)]);
    expect(zero).toContain("0 mixing rounds");
    expect(one).toContain("1 mixing round<");
    expect(two).toContain("2 mixing rounds");
    for (const row of [zero, one, two, plain]) expect(row).not.toContain("Mixed");
  });

  it("a payment's list doesn't offer a coin of the CoinJoin account and says so; a mixed one on an ordinary account it does", () => {
    const restored = { ...coin(1, 4), coinjoinAccount: false };
    const collateral = { ...coin(2, null), coinjoinAccount: true };
    const locked = { ...coin(3, 4), userLocked: true, spendable: false };
    const coins = [coin(0, 4), restored, collateral, locked, coin(4, null)];
    const says = "CoinJoin coin";
    const listed = rowsOf(coins, notPayable);
    expect(listed.map((row) => row.includes(says))).toEqual([true, false, true, true, false]);
    expect(listed.map((row) => row.includes("disabled"))).toEqual([true, false, true, true, false]);
    expect(listed[1]).toContain("4 mixing rounds");
    // Its row doesn't explain another status than the one it shows.
    const waiting = [coin(0, 4), { ...coin(1, 4), pendingUnproven: true }].map((u) => ({ ...u, dustLocked: false, receivedUnconfirmed: true }));
    for (const row of rowsOf(waiting, notPayable)) expect(row).not.toMatch(/waits for the payment|isn&#x27;t spendable/);
    expect(rowsOf(waiting)[0]).toContain("waits for the payment");
    expect(rowsOf(waiting)[1]).toContain("isn&#x27;t spendable");
    // One ticked already (in Tools) can still be unticked.
    expect(rowsOf(coins, notPayable, [`${"ab".repeat(32)}:0`])[0]).not.toContain("disabled");
    // Tools offers them all but the locked one.
    const tools = rowsOf(coins);
    expect(tools.some((row) => row.includes(says))).toBe(false);
    expect(tools.map((row) => row.includes("disabled"))).toEqual([false, false, false, true, false]);
  });

  it("the list for a Shielded address offers only coins its lock takes, and says why not the others", () => {
    const plain = coin(0, null);
    const restored = { ...coin(1, 4), coinjoinAccount: false, assetLockSpendable: false };
    const unknownRounds = { ...restored, outpoint: { ...plain.outpoint, vout: 2 }, coinjoinRounds: null };
    const change = { ...coin(3, null), confirmations: 0, isChange: true, assetLockSpendable: false };
    const received = { ...coin(4, null), confirmations: 0, dustLocked: false, receivedUnconfirmed: true, assetLockSpendable: false };
    const locked = { ...coin(5, null), userLocked: true, spendable: false, assetLockSpendable: false };
    const small = { ...coin(6, null), amount: 14_900, assetLockSpendable: false };
    const coins = [plain, restored, unknownRounds, change, received, locked, small];
    const listed = rowsOf(coins, notShieldable);
    const says = ["CoinJoin coin", "Not locked yet", "Locked", "Too small to cover the fee"];
    expect(listed.map((row) => says.find((s) => row.includes(s)))).toEqual([undefined, "CoinJoin coin", "CoinJoin coin", "Not locked yet", "Not locked yet", "Locked", "Too small to cover the fee"]);
    expect(listed.map((row) => row.includes("disabled"))).toEqual([false, true, true, true, true, true, true]);
    // The tooltip of a normal payment says that this coin pays, only later: not true here.
    expect(listed[4]).not.toContain("waits for the payment");
    // One ticked before the address was entered can still be unticked.
    expect(rowsOf(coins, notShieldable, coins.map((u) => `${u.outpoint.txid}:${u.outpoint.vout}`)).some((row) => row.includes("disabled"))).toBe(false);
    // A normal payment takes all but the locked one.
    expect(rowsOf(coins, notPayable).map((row) => row.includes("disabled"))).toEqual([false, false, false, false, false, true, false]);
  });
});

describe("a coin's phone date", () => {
  const at = new Date(Date.UTC(2026, 9, 6, 17, 45));
  const options = (year: "numeric" | undefined): Intl.DateTimeFormatOptions => ({ year, month: "short", day: "numeric", hour: "numeric", minute: "2-digit", timeZone: "UTC" });
  const locales = [...LANGUAGES.filter((l) => !l.pseudo).map((l) => l.tag), "en-US", "en-GB", "pt-BR", "zh-CN"];

  it("is the formatter's own string, cut only at the space between its day and its time, in every language the app ships", () => {
    for (const locale of locales)
      for (const year of ["numeric", undefined] as const) {
        const format = new Intl.DateTimeFormat(locale, options(year));
        const text = format.format(at);
        const split = dayAndTime(format.formatToParts(at), text);
        if (!split) continue;
        expect(split.join(""), locale).toBe(text);
        expect(split[1], locale).toMatch(/^ +$/);
        expect(split[0].length * split[2].length, locale).toBeGreaterThan(0);
      }
    const us = new Intl.DateTimeFormat("en-US", options(undefined));
    expect(dayAndTime(us.formatToParts(at), us.format(at))?.map((s) => s.replace(/\u202f/g, " "))).toEqual(["Oct 6,", " ", "5:45 PM"]);
  });

  it("is not cut where the time comes first, follows the day without a space a line may break at, or the parts are not the string", () => {
    const part = (type: Intl.DateTimeFormatPartTypes, value: string): Intl.DateTimeFormatPart => ({ type, value });
    const joined = (parts: Intl.DateTimeFormatPart[]) => parts.map((p) => p.value).join("");
    const cases = [
      [part("hour", "5"), part("literal", ":"), part("minute", "45"), part("literal", " "), part("month", "Oct")],
      [part("month", "Oct"), part("literal", " "), part("day", "6"), part("literal", ","), part("hour", "5")],
      [part("month", "Oct"), part("literal", " "), part("day", "6"), part("literal", ",\u00a0"), part("hour", "5")],
      [part("month", "Oct"), part("literal", " "), part("day", "6")],
    ];
    for (const parts of cases) expect(dayAndTime(parts, joined(parts))).toBeNull();
    const parts = [part("month", "Oct"), part("literal", " "), part("day", "6"), part("literal", ", "), part("hour", "5")];
    expect(dayAndTime(parts, "Oct 6, 5")).toEqual(["Oct 6,", " ", "5"]);
    expect(dayAndTime(parts, "Oct 6,  5")).toBeNull();
  });
});
