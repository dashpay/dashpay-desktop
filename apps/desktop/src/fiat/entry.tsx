// Amount entry in fiat (MP-01, SEND-4; rates-engine §0): a toggle swaps an amount field between the
// display unit and the chosen currency. The fiat typed is converted here, half to even, to duffs and
// written into the field's DASH text, so the engine still parses, estimates and sends that DASH text
// only: fiat never reaches a send. The unit is the user's alone to change, never under what they type:
// without a fresh price the field stays in its currency, what was typed has no DASH amount, and the
// field says why.

import { useEffect, useId, useRef, useState } from "react";
import { useUi } from "../app/ui";
import { useKeepsKeypad } from "../components/AmountInput";
import { DashButton } from "../components/basics";
import { t, useT } from "../i18n";
import { fieldAmount, type Display } from "../format/display";
import { duffsToMinor, formatMinor, minorToDuffs, minorToPlain, minorUnits, parseFiat } from "../format/fiat";
import { useBackend } from "../api/queries";
import { FiatLine, useFiat } from "./rates";
import { ENTRY_TEXT } from "./entryText";

export { ENTRY_TEXT };


/** An amount field the entry drives: its DASH text and the engine's parse of it. */
export interface AmountText {
  text: string;
  setText: (text: string) => void;
  /** Duffs once parsed; `undefined` while empty or unread, `null` when not an amount. */
  duffs: number | null | undefined;
  /** `duffs` is of this text, not of one before it. */
  settled: boolean;
}

export interface FiatEntry {
  /** The field takes fiat now. */
  active: boolean;
  /** The currency of fiat entry, while a price may show. */
  currency: string | null;
  /** What the input shows and its change handler. */
  value: string;
  onChange: (text: string) => void;
  /** The field is emptied by the form. `keepUnit`: it stays in its currency. */
  clear: (keepUnit?: boolean) => void;
  /** The unit the label names. */
  unitName: string;
  placeholder: string;
  /** The typed fiat is not an amount, or too large to convert. */
  error: string | null;
  /** What was typed in fiat isn't in the DASH field. */
  note: string | null;
  /** In a currency without a price: the way back to DASH stays beside the reason. */
  unpriced: boolean;
  /** `why`: the reason it is disabled, on the line `whyId` names (DEC-1058). */
  toggle: { shown: boolean; disabled: boolean; why: string | null; whyId: string; flip: () => void };
  /** In fiat: the DASH the typed fiat converts to, short, and every duff of it (its tooltip). */
  dash: string | null;
  dashWhole: string | null;
  fiat: ReturnType<typeof useFiat>;
  discreet: boolean;
}

export function useFiatEntry(shown: Display, amount: AmountText): FiatEntry {
  const id = useId();
  const fiat = useFiat();
  const discreet = useUi((s) => s.discreet);
  const view = fiat.view;
  const offered = !!view && view.state.kind !== "off" && !discreet;
  const [active, setActive] = useState(false);
  const [fiatText, setFiatText] = useState("");
  const [note, setNote] = useState<string | null>(null);
  // The DASH text the entry last wrote, the currency it typed in, and whether fiat was typed.
  const wrote = useRef<string | null>(null);
  const currency = useRef<string | null>(null);
  const typed = useRef(false);
  const rate = view?.state.kind === "fresh" && view.rate ? view.rate : null;
  // Another currency chosen in Settings meanwhile has a price, but not for this field.
  const fresh = active && rate?.currency !== currency.current ? null : rate;

  const convert = (text: string, rate: { price: string; currency: string }) => {
    const minor = parseFiat(text, rate.currency);
    const duffs = minor === null ? null : minorToDuffs(minor, rate.price, rate.currency);
    return duffs === null || duffs > BigInt(Number.MAX_SAFE_INTEGER) ? null : Number(duffs);
  };
  const write = (text: string) => {
    wrote.current = text;
    amount.setText(text);
  };
  const leave = () => {
    // Fiat was typed but converts to nothing (not an amount, too large): say so, never "kept".
    const lost = fiatText.trim() !== "" && amount.text === "" && wrote.current === "" && currency.current !== null;
    setActive(false);
    setNote(lost ? ENTRY_TEXT.notKept(currency.current!) : null);
    wrote.current = null;
    typed.current = false;
  };

  // Max or a reset wrote the DASH text: the field is DASH again.
  useEffect(() => {
    if (active && amount.text !== wrote.current) leave();
  }, [amount.text, active]);
  // No fresh price: what was typed is worth no DASH until there is one.
  useEffect(() => {
    if (active && typed.current && !fresh && amount.text !== "") write("");
  }, [active, fresh]);
  // A new fresh price converts the typed fiat again.
  useEffect(() => {
    if (active && typed.current && fresh && fiatText.trim() !== "") {
      const duffs = convert(fiatText, fresh);
      write(duffs === null ? "" : fieldAmount(shown, duffs));
    }
  }, [fresh?.price]);

  const worth = (rate: { price: string; currency: string }) => {
    const minor = amount.settled && typeof amount.duffs === "number" && amount.duffs > 0 ? duffsToMinor(amount.duffs, rate.price, rate.currency) : null;
    return minor === null ? "" : minorToPlain(minor, rate.currency);
  };
  // What the field shows of the DASH typed follows it, also once the engine has read it, until the user types here.
  useEffect(() => {
    if (active && !typed.current && fresh && amount.text === wrote.current) setFiatText(worth(fresh));
  }, [active, amount.duffs, amount.settled, fresh?.price]);

  const flip = () => {
    setNote(null);
    if (active) return leave();
    if (!fresh) return;
    // The field's duffs are kept until fiat is typed: switching alone never changes the amount.
    setFiatText(worth(fresh));
    wrote.current = amount.text;
    currency.current = fresh.currency;
    typed.current = false;
    setActive(true);
  };
  const onChange = (text: string) => {
    if (!active) return amount.setText(text);
    setFiatText(text);
    typed.current = true;
    const duffs = fresh && text.trim() !== "" ? convert(text, fresh) : null;
    write(duffs === null ? "" : fieldAmount(shown, duffs));
  };

  const clear = (keepUnit = false) => {
    setFiatText("");
    setNote(null);
    typed.current = false;
    wrote.current = keepUnit && active ? "" : null;
    if (!keepUnit) setActive(false);
    amount.setText("");
  };

  const code = (active ? currency.current : null) ?? view?.rate?.currency ?? view?.settings.currency ?? null;
  const typedAmount = active && fiatText.trim() !== "" && code !== null;
  const invalid = typedAmount && parseFiat(fiatText, code) === null;
  // An amount whose duffs are past what a number holds exactly: never left as an empty DASH text.
  const tooLarge = typedAmount && !invalid && !!fresh && convert(fiatText, fresh) === null;
  const unpriced = active && !fresh && !invalid && (typed.current || amount.text === "");
  const why = view?.state.kind === "stale" && view.rate?.currency === code ? ENTRY_TEXT.notFresh : ENTRY_TEXT.unavailable;
  const converted = active && fresh && !invalid && !tooLarge && typed.current ? convert(fiatText, fresh) : null;
  const inDash = !active ? null : converted ?? (typeof amount.duffs === "number" && !typed.current ? amount.duffs : null);
  return {
    active,
    currency: code,
    value: active ? fiatText : amount.text,
    onChange,
    clear,
    unitName: active && code ? code : shown.name,
    placeholder: active && code ? (minorUnits(code) === 0 ? "0" : "0.00") : shown.placeholder,
    error: invalid && code ? ENTRY_TEXT.invalid(code) : tooLarge ? ENTRY_TEXT.tooLarge : unpriced ? why : null,
    note,
    unpriced,
    toggle: {
      shown: active || (offered && code !== null),
      disabled: !active && !fresh,
      why: active || fresh ? null : why,
      whyId: `${id}-fiat-why`,
      flip,
    },
    dash: inDash === null ? null : shown.briefWithUnit(inDash),
    dashWhole: inDash === null ? null : shown.withUnit(inDash),
    fiat,
    discreet,
  };
}

/** The entry's refusal in a phone's one short line. */
export function fiatErrorLine({ error, currency }: Pick<FiatEntry, "error" | "currency">): string | null {
  const unit = currency ?? "";
  if (error === null) return null;
  if (error === ENTRY_TEXT.tooLarge) return t("pay.amountLine.tooLargeToConvert");
  if (error === ENTRY_TEXT.notFresh || error === ENTRY_TEXT.unavailable) return t("pay.external.priceUnavailable", { unit });
  return t("pay.amountLine.enterInCurrency", { currency: unit });
}

/** The toggle beside an amount field: "USD" to type in fiat, the display unit to type in it again. */
export function FiatToggle({ entry, shown, testId }: { entry: FiatEntry; shown: Display; testId: string }) {
  const tr = useT();
  const keepsKeypad = useKeepsKeypad();
  if (!entry.toggle.shown) return null;
  const to = entry.active ? shown.name : entry.currency!;
  return (
    <DashButton
      {...keepsKeypad}
      variant="tintedGray"
      size="small"
      className="amount-toggle"
      data-testid={testId}
      aria-pressed={entry.active}
      aria-label={tr("app.fiat.toggle", { unit: to })}
      why={entry.toggle.why}
      whyId={entry.toggle.whyId}
      disabled={entry.toggle.disabled}
      onClick={entry.toggle.flip}
    >
      <span aria-hidden="true">⇅ </span>
      {to}
    </DashButton>
  );
}

/** Under the field: the amount in the other unit, and what was typed that isn't in the DASH field. */
export function FiatSecondary({ entry, duffs, testId, mask }: { entry: FiatEntry; mask?: string; duffs: number | null | undefined; testId: string }) {
  const b = useBackend();
  return (
    <>
      {entry.active ? (
        entry.dash && (
          <span className="amount-secondary" data-testid={testId}>
            <bdi dir="ltr" title={mask ?? entry.dashWhole ?? undefined}>{mask ?? entry.dash}</bdi>
          </span>
        )
      ) : typeof duffs === "number" && duffs > 0 ? (
        <FiatLine fiat={entry.fiat} duffs={duffs} hidden={entry.discreet} className="amount-secondary" testId={testId} />
      ) : (
        // No amount yet: a phone still shows the other currency, at zero (a window hides it, app.css).
        entry.fiat.shown && !entry.discreet && entry.currency && (
          <span className="amount-secondary is-zero" data-testid={`${testId}-zero`}>
            {formatMinor(0n, entry.currency, b.locale)}
          </span>
        )
      )}
      {entry.toggle.shown && entry.toggle.why && (
        <span id={entry.toggle.whyId} className="field-hint" data-testid={`${testId}-why`}>
          {entry.toggle.why}
        </span>
      )}
      {entry.note && (
        <span className="field-hint" role="status" data-testid={`${testId}-note`}>
          {entry.note}
        </span>
      )}
    </>
  );
}
