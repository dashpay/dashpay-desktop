// The display settings applied to amounts (U-04 D4): dash-qt's unit everywhere at once. The engine's
// `NetworkInfo.unitName` names DASH only; the other units' names come from `unitName` here, as
// dash-qt's `BitcoinUnits::name`.
//
// Two forms, on a phone and in a window alike, decided here and nowhere else: `brief` balances (Home,
// list rows, what is available, fees and totals beside a form) to 2 decimals from one coin and 4
// below, never to zero, with the whole amount one tap or hover away; `exact` payment amounts (confirm,
// sent, details) keep every duff, with only trailing zeros trimmed, so amount + fee always reads as
// the total. A Decimal places setting above 2 is a chosen precision and `brief` keeps it.

import { useMemo } from "react";
import type { DisplayUnit, NetworkInfo, UiSettings } from "../api/generated/types";
import { useUi } from "../app/ui";
import { t } from "../i18n";
import { device } from "../app/device";
import { briefAt, briefKeep, drawn, exact, exactWithUnit, floorDuffs, full, isolated, masked, short, shortDuffs, trimDecimals, unitDecimals, unitName, type Chain, type Unit } from "./amount";

export const UNIT_OF: Record<DisplayUnit, Unit> = { dash: "DASH", milliDash: "mDASH", microDash: "uDASH", duffs: "duffs" };

/** The units' names in General and in the amount fields' refusals, whatever the network. */
export const UNIT_LABEL: Record<DisplayUnit, string> = { dash: "DASH", milliDash: "mDASH", microDash: "μDASH", duffs: "duffs" };

export function chainOf(network: NetworkInfo): Chain {
  return network.kind === "mainnet" ? "main" : "test";
}

export interface Display {
  /** The unit typed amounts are parsed in. */
  unit: DisplayUnit;
  /** The same unit, as `format/amount.ts` names it. */
  amountUnit: Unit;
  chain: Chain;
  /** The unit's name on this network ("tDASH", "mtDASH", …). */
  name: string;
  full(duffs: number, signed?: boolean): string;
  /** The short form (lists, rows, captions, balances). */
  brief(duffs: number, signed?: boolean): string;
  /** The short form and the unit's name ("1.00 tDASH"). */
  briefWithUnit(duffs: number): string;
  /** The short form of a total beside the fee it holds: four decimals whatever its size, so the fee shows in it.
   * Exact where that would read less than `entered`, the amount typed. */
  briefTotal(duffs: number, entered: number): string;
  /** A payment's amount (confirm, sent): every duff, trailing zeros trimmed. */
  exact(duffs: number, signed?: boolean): string;
  /** What a figure beside `brief` (its value in a currency) is of, in duffs: on a phone the amount as shown,
   * in a window the whole amount, a hover away there. */
  shownDuffs(duffs: number): number;
  /** Home's rows (`parts` of `total`) as `brief` shows them, all at the total's decimals, each cut
   * down, and the total as their sum: no row reads more than it holds, and the rows add up to the
   * total shown. A part under the last decimal reads "<0.01" and adds nothing. */
  briefParts(total: number, parts: readonly number[]): { total: { text: string; duffs: number }; parts: { text: string; duffs: number }[] };
  /** `brief` may drop digits here: a press on a phone's balance opens the whole amount. */
  shortens: boolean;
  /** A phone's own layout and masking of amounts. */
  phone: boolean;
  masked(): string;
  withUnit(duffs: number): string;
  /** An amount field's placeholder and its refusal of text that is not an amount. */
  placeholder: string;
  invalidAmount: string;
}

/** The Decimal places setting (QT-036), 2 to 8, in the chosen unit and at most its own decimals: above
 * two, the decimals `brief` keeps. `exact` keeps every one, whatever the setting. */
export const DECIMAL_PLACES = [2, 3, 4, 5, 6, 7, 8] as const;

export function decimalPlaces(n: number): number {
  return Math.min(8, Math.max(2, Math.trunc(n) || 2));
}

/** The phone's hidden amount (Home's eye, discreet mode). */
export const PHONE_MASK = "••••";

export function display(prefs: Pick<UiSettings, "unit" | "decimalDigits">, network: NetworkInfo, phone: boolean = device.info.mobile): Display {
  const unit = UNIT_OF[prefs.unit];
  const chain = chainOf(network);
  const duffs = prefs.unit === "duffs";
  const places = decimalPlaces(prefs.decimalDigits);
  const chosen = places > 2 ? places : null;
  const shorten = (amount: number, signed = false) => short(amount, signed, unit, chosen);
  const whole = (amount: number, signed = false) => drawn(full(amount, signed, unit));
  return {
    brief: shorten,
    briefWithUnit: (amount) => `${shorten(amount)} ${unitName(unit, chain)}`,
    briefTotal: (total, entered) => {
      const keep = briefKeep(total, unit, chosen ?? 4);
      return floorDuffs(total, unit, keep) >= entered ? short(total, false, unit, keep) : exact(total, false, unit);
    },
    shownDuffs: phone ? (amount) => shortDuffs(amount, unit, chosen) : (amount) => amount,
    briefParts: (total, parts) => {
      const keep = briefKeep(total, unit, chosen);
      const step = 10 ** Math.max(0, unitDecimals(unit) - keep);
      const shownParts = parts.map((p) => {
        const duffs = floorDuffs(p, unit, keep);
        return duffs === 0 && p > 0 ? { text: isolated(`<${briefAt(step, false, unit, keep)}`), duffs: 0 } : { text: briefAt(duffs, false, unit, keep), duffs };
      });
      const sum = shownParts.reduce((n, p) => n + p.duffs, 0);
      return { total: sum === 0 ? { text: shorten(total), duffs: shortDuffs(total, unit, chosen) } : { text: briefAt(sum, false, unit, keep), duffs: sum }, parts: shownParts };
    },
    exact: (amount, signed = false) => exact(amount, signed, unit),
    shortens: phone && places < 8 && unitDecimals(unit) > 2,
    phone,
    unit: prefs.unit,
    amountUnit: unit,
    chain,
    name: unitName(unit, chain),
    full: whole,
    // A phone hides an amount as the OS wallets do, with dots; a window keeps dash-qt's "#.##".
    masked: () => (phone ? PHONE_MASK : masked(undefined, unit)),
    // Every duff but no padding zeros ("0.20 tDASH", never "0.20000000 tDASH").
    // The one exception is a phone's coin table (components/coins.tsx, in Tools ▸ Coin selection and Send ▸ Coin
    // control): it states each coin with `full`, padded to every place, so a column of coins lines up on its
    // decimal point.
    withUnit: (amount) => exactWithUnit(unit, amount, chain),
    placeholder: duffs ? "0" : "0.00",
    get invalidAmount() {
      return t("common.invalidAmount", { unit: UNIT_LABEL[prefs.unit], example: duffs ? "25000" : "0.25" });
    },
  };
}

/** An amount as a field takes it: every duff, trailing zeros trimmed to two ("0.01", never "0.01000000"). */
export const fieldAmount = (shown: Pick<Display, "full">, duffs: number): string => trimDecimals(shown.full(duffs));

/** The display settings for `network`; screens re-render when General changes them. */
export function useDisplay(network: NetworkInfo): Display {
  const unit = useUi((s) => s.prefs.unit);
  const decimalDigits = useUi((s) => s.prefs.decimalDigits);
  return useMemo(() => display({ unit, decimalDigits }, network), [unit, decimalDigits, network]);
}
