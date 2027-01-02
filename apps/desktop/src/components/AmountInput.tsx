// The one field every amount is typed into (Send, a contact's payment, Transfer, Receive's request).
// In a window it is a plain decimal <input>, exactly what the forms drew before. On a phone it is
// the same input with the app's own keypad in place of the OS keyboard: digits, the decimal point
// and delete, always in the same place, under the thumb, with the amount and its Review above it.
// The OS decimal pad varies by OS and locale (a comma on some, no point at all on others), covers
// the pinned action on iOS and has no Done key; the keypad avoids all three.
//
//   <AmountInput value={text} onValue={setText} inputRef={ref} data-testid="pay-amount" … />
//
// `onValue` gets the new text, typed or keyed. Every other prop is the <input>'s own.

import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, useSyncExternalStore, type InputHTMLAttributes, type ReactNode, type Ref } from "react";
import { createPortal, flushSync } from "react-dom";
import { placePageFocus } from "../app/currentPage";
import { device } from "../app/device";
import { clearKeypadInset, setKeypadInset, useCompact } from "../app/layout";
import { useT } from "../i18n";

type Props = Omit<InputHTMLAttributes<HTMLInputElement>, "value" | "onChange" | "inputMode" | "type"> & {
  value: string;
  mask?: string;
  nativeKeyboard?: boolean;
  onValue: (text: string) => void;
  inputRef?: Ref<HTMLInputElement>;
  /** On a phone, the keypad comes up by itself when this turns true (Send, once a recipient is set);
   * a window ignores it. */
  dock?: boolean;
  /** On a phone the amount is a display, not a box: this follows the digits (the Dash glyph, or the
   * code of the currency being typed). A window ignores it. */
  unit?: ReactNode;
};

/** How large a phone draws an amount of `chars` characters: a step past six (B-23) and a second past twelve,
 * on the same box and baseline (compact-amount.css), so the longest amount (8 digits each side of the
 * point) stays whole on a 360-wide phone. An amount of six or fewer that does not fit its track at the
 * large size takes the first step too (AmountInput measures it). Past the track the digits scroll in
 * their own clip: the end in view while the field has focus, the start once it has not. */
export const AMOUNT_STEP_AT = 6;
export const AMOUNT_SECOND_STEP_AT = 12;
const STEPS = ["l", "s", "xs"] as const;
type AmountSize = (typeof STEPS)[number];

/** A size the text took because it did not fit, and past the smallest the digits' type in px (`passes`: how
 * many times it was scaled). Taken in a box `room` px wide, where the text ran `over` px past its room: it
 * holds for that text and unit while the box stays narrower than `room + over`, so a box that grows back by
 * what the text lacked draws it as its count gives again, and one that grows by less keeps it (no flapping). */
export type AmountFit = { text: string; unit: string | null; size: "s" | "xs"; px?: number; passes?: number; room: number; over: number };

/** The smallest the digits' type goes, in px; a text that does not fit even so scrolls in its own clip. */
export const AMOUNT_FIT_FLOOR = 11;
/** The digits of the largest valid amount in any unit (21 million DASH less a duff: 20999999.99999999,
 * 20999999999.99999 mDASH, 20999999999999.99 μDASH, 2099999999999999 duffs): a text with more, which no form
 * accepts, keeps the field's own clip at the smallest size. Separators of any locale do not count. */
export const AMOUNT_LONGEST = 16;
export const scalable = (text: string) => text.replace(/\D/g, "").length <= AMOUNT_LONGEST;
/** How many times the digits' type is scaled before it goes to the floor: the room's ratio, then corrections. */
export const AMOUNT_SCALE_PASSES = 3;

/** Whether `fit` is this text's and unit's, taken in a box no narrower than it is now by its overflow. */
const holds = (fit: AmountFit | null, text: string, unit: string | null, room: number): fit is AmountFit =>
  fit !== null && fit.text === text && fit.unit === unit && room < fit.room + fit.over;

/** The size `text` is drawn at: its count's, or the smaller one it stepped to while `fit` holds. */
export function fittedSize(counted: AmountSize, fit: AmountFit | null, text: string, unit: string | null, room: number): AmountSize {
  return holds(fit, text, unit, room) && STEPS.indexOf(fit.size) > STEPS.indexOf(counted) ? fit.size : counted;
}

/** How far the field's text, or the sizer's copy, runs past its room (0 or less: it fits). */
export const overflowOf = (field: Widths, sizer: Widths) => Math.max(field.scrollWidth - field.clientWidth, sizer.scrollWidth - sizer.clientWidth);

/** The next size for a text drawn at `size` that runs past its room: the field's own text, or the sizer's
 * copy of it (which reports a cut placeholder the field does not); `null` when it fits or is at the smallest. */
export function stepDown(size: AmountSize, field: Widths, sizer: Widths): "s" | "xs" | null {
  if (size === "xs") return null;
  return runsPast(field, sizer) ? (size === "l" ? "s" : "xs") : null;
}

type Widths = { scrollWidth: number; clientWidth: number };
const runsPast = (field: Widths, sizer: Widths) => field.scrollWidth > field.clientWidth || sizer.scrollWidth > sizer.clientWidth + 0.5;

export function digitWidths(field: Widths, sizer: Widths, available: number): [Widths, Widths] {
  const cap = Math.max(0, Math.floor(available));
  return [
    { scrollWidth: field.scrollWidth, clientWidth: Math.max(field.clientWidth, cap) },
    { scrollWidth: sizer.scrollWidth, clientWidth: Math.max(sizer.clientWidth, cap) },
  ];
}

/** Past the smallest size: the digits' type scaled to their room (to a quarter px, never above `px`), down to
 * the floor; after `passes` scalings it goes to the floor at once; `null` when the text fits, or the type is
 * at the floor already. */
export function scaleDown(px: number, field: Widths, sizer: Widths, passes = 0): number | null {
  if (!runsPast(field, sizer) || px <= AMOUNT_FIT_FLOOR) return null;
  if (passes >= AMOUNT_SCALE_PASSES) return AMOUNT_FIT_FLOOR;
  const ratio = Math.min(field.clientWidth / field.scrollWidth, sizer.clientWidth / sizer.scrollWidth);
  return Math.max(AMOUNT_FIT_FLOOR, Math.min(Math.floor(px * ratio * 4) / 4, px - 0.25));
}

/** The digits' type `fit` scaled them to, for its own text and unit; `null` at the size's own type. */
export const fittedPx = (fit: AmountFit | null, text: string, unit: string | null, room: number) => (holds(fit, text, unit, room) ? (fit.px ?? null) : null);

/** A resize observer's callback for the amount's box: only a new width re-fits, at once. A notification that
 * brings none (the first one, a change of height) draws nothing, so it never commits other pending work in
 * the middle of the browser's delivery, which would leave a "ResizeObserver loop" notification undelivered. */
export function onRoom(read: () => number, last: { current: number }, apply: (width: number) => void) {
  return () => {
    const width = read();
    if (width === last.current) return;
    last.current = width;
    apply(width);
  };
}

export function amountSize(chars: number): "l" | "s" | "xs" {
  return chars > AMOUNT_SECOND_STEP_AT ? "xs" : chars > AMOUNT_STEP_AT ? "s" : "l";
}

/** What a key press makes of `text` with `selected` of it chosen: a whole selection is replaced. */
export function keyed(text: string, key: string, selected: boolean): string {
  if (key === "delete") return selected ? "" : text.slice(0, -1);
  const base = selected ? "" : text;
  if (key === ".") {
    if (/[.,]/.test(base)) return base;
    return base === "" ? "0." : `${base}.`;
  }
  // No leading zeros: "0" then "5" is "5", not "05".
  return base === "0" ? key : base + key;
}

/** A long amount's clip: its end in view while the field has focus, its start otherwise. */
function showEnds(el: HTMLInputElement) {
  el.scrollLeft = el.ownerDocument.activeElement === el ? el.scrollWidth : 0;
}

function assign<T>(ref: Ref<T> | undefined, value: T | null) {
  if (typeof ref === "function") ref(value);
  else if (ref) (ref as { current: T | null }).current = value;
}

// One keypad at a time: the field focused last owns it, so moving from one amount to the next
// swaps what the keypad types into without a second keypad, or a gap, in between.
let activeField: string | null = null;
const activeWatchers = new Set<() => void>();
function activate(field: string | null) {
  activeField = field;
  for (const w of activeWatchers) w();
}
const subscribeActive = (w: () => void) => {
  activeWatchers.add(w);
  return () => void activeWatchers.delete(w);
};

/** Whether the app's keypad stands in for the OS keyboard: a phone, in the phone layout. */
export function useKeypad(): boolean {
  return useCompact() && device.info.mobile;
}

type Press = (e: { preventDefault: () => void }) => void;

/** Props for a button beside an amount field (Max, the unit switch): with the keypad up, a press on
 * it keeps the focus, and so the keypad, on the field. A window's button behaves as before. */
export function useKeepsKeypad(): { onPointerDown?: Press; onMouseDown?: Press } {
  const keypad = useKeypad();
  if (!keypad) return {};
  const keep: Press = (e) => {
    if (activeField !== null) e.preventDefault();
  };
  return { onPointerDown: keep, onMouseDown: keep };
}

const withoutMask = (text: string) => /[#•]/.test(text) ? "" : text;

export function AmountInput({ value: amount, mask, nativeKeyboard = false, onValue, inputRef, onFocus, onBlur, disabled, readOnly, dock = false, unit, ...rest }: Props) {
  const keypad = useKeypad() && !nativeKeyboard;
  const value = mask ?? amount;
  const field = useId();
  const active = useSyncExternalStore(subscribeActive, () => activeField === field, () => false);
  const own = useRef<HTMLInputElement | null>(null);
  // Where the keypad draws: the sheet the field is in (so a screen reader inside the sheet reaches
  // it), else the page. `null` while closed.
  const [host, setHost] = useState<HTMLElement | null>(null);
  // A held delete repeats on the newest text, not the text its press began on.
  const current = useRef(value);
  current.current = value;
  const bind = useCallback(
    (el: HTMLInputElement | null) => {
      own.current = el;
      assign(inputRef, el);
    },
    [inputRef],
  );
  const shown = keypad && active && host !== null && !disabled && !readOnly;
  // A phone sizes the field to its text, so the unit sits right after the digits.
  const sized = value || (typeof rest.placeholder === "string" ? rest.placeholder : "");
  // Text (typed or the placeholder) that did not fit the room left after the unit, which may be a
  // written name ("mtDASH", "tduffs") far wider than the glyph: it takes the next step down, then the
  // one after, before a digit is ever cut.
  const unitName = typeof unit === "string" ? unit : null;
  const [fit, setFit] = useState<AmountFit | null>(null);
  // The width of the box the amount is drawn in: a fit is measured again when it changes (a sheet settling,
  // Max appearing beside the field, a font arriving), before the browser paints it.
  const [room, setRoom] = useState(0);
  const measured = useRef(0);
  // A written unit drawn in a web font widens once the font arrives, with the amount's box the same width and its
  // observer silent: the fit is checked again when the page's fonts finish loading.
  const [fonts, setFonts] = useState(0);
  const size = fittedSize(amountSize(sized.length), fit, sized, unitName, room);
  const px = fittedPx(fit, sized, unitName, room);
  useLayoutEffect(() => {
    // The nearest box around the amount (a label drawn as its contents has none of its own).
    let box = own.current?.closest(".amount-display")?.parentElement ?? null;
    while (box && getComputedStyle(box).display === "contents") box = box.parentElement;
    if (!keypad || !box) return;
    const read = () => Math.round(box.getBoundingClientRect().width * 4) / 4;
    measured.current = read();
    setRoom(measured.current);
    // Only in a box still the width last measured: one whose new width the observer has yet to deliver is fitted
    // again with that width, and a fit taken now would record the old one.
    const fontsLoaded = () => {
      if (read() === measured.current) setFonts((n) => n + 1);
    };
    document.fonts?.addEventListener("loadingdone", fontsLoaded);
    const seen = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(onRoom(read, measured, (width) => flushSync(() => setRoom(width))));
    seen?.observe(box);
    return () => {
      seen?.disconnect();
      document.fonts?.removeEventListener("loadingdone", fontsLoaded);
    };
  }, [keypad]);
  useLayoutEffect(() => {
    const el = own.current;
    const sizer = el?.parentElement;
    const display = sizer?.parentElement;
    if (!keypad || !el || !sizer || !display || room === 0) return;
    const unitEl = display.querySelector<HTMLElement>(".amount-unit");
    const displayStyle = getComputedStyle(display);
    const unitSpace = unitEl
      ? unitEl.getBoundingClientRect().width + (parseFloat(getComputedStyle(unitEl).marginInlineStart) || 0) + (parseFloat(displayStyle.columnGap) || 0)
      : 0;
    let box = display.parentElement;
    while (box && getComputedStyle(box).display === "contents") box = box.parentElement;
    const boxStyle = box ? getComputedStyle(box) : null;
    const innerRoom = room - (boxStyle ? (parseFloat(boxStyle.paddingLeft) || 0) + (parseFloat(boxStyle.paddingRight) || 0) : 0);
    const boxGap = boxStyle ? parseFloat(boxStyle.columnGap) || 0 : 0;
    const siblingSpace = box
      ? [...box.children].reduce((sum, child) => {
          if (child === display) return sum;
          const cs = getComputedStyle(child);
          if (cs.display === "none" || cs.position === "absolute" || cs.position === "fixed") return sum;
          return sum + child.getBoundingClientRect().width + boxGap;
        }, 0)
      : 0;
    const [fieldW, sizerW] = digitWidths(el, sizer, innerRoom - siblingSpace - unitSpace);
    const next = stepDown(size, fieldW, sizerW);
    const held = holds(fit, sized, unitName, room) ? fit : null;
    const scaled = next === null && size === "xs" && scalable(sized) ? scaleDown(parseFloat(getComputedStyle(sizer).fontSize), fieldW, sizerW, held?.passes ?? 0) : null;
    if (next === null && scaled === null) return;
    const taken = { room, over: Math.max(0.5, overflowOf(fieldW, sizerW)) };
    if (next) setFit({ text: sized, unit: unitName, size: next, ...taken });
    else setFit({ text: sized, unit: unitName, size: "xs", px: scaled!, passes: (held?.passes ?? 0) + 1, ...taken });
  }, [keypad, sized, size, px, unitName, room, fonts]);
  // A long amount, however it got there (typed, Max, a link), shows its end while the field has focus (the
  // digit just typed) and its start otherwise (the leading digits say what it is).
  useLayoutEffect(() => {
    const el = own.current;
    if (keypad && el) showEnds(el);
  }, [keypad, value, size]);
  useEffect(() => () => {
    if (activeField === field) activate(null);
  }, [field]);
  useEffect(() => {
    if (dock && keypad && !disabled) placePageFocus(own.current, { preventScroll: true });
  }, [dock, keypad, disabled]);
  const press = (key: string) => {
    const el = own.current;
    if (!el) return;
    const selected = el.selectionStart === 0 && el.selectionEnd === el.value.length && el.value !== "";
    const next = keyed(current.current, key, !!mask || selected);
    if (next !== current.current) onValue(next);
    device.haptic("selection");
    requestAnimationFrame(() => {
      const at = el.value.length;
      el.setSelectionRange?.(at, at);
      showEnds(el);
    });
  };
  const input = (
      <input
        {...rest}
        ref={bind}
        value={value}
        disabled={disabled}
        readOnly={readOnly}
        inputMode={keypad ? "none" : "decimal"}
        // A number reads left to right in every language; a right-to-left field would turn the ends `showEnds` scrolls to.
        dir={keypad ? "ltr" : undefined}
        // The phone's display sizes the field to its text (`.amount-sizer`), not to a default width.
        size={keypad ? 1 : undefined}
        onKeyDown={(e) => {
          rest.onKeyDown?.(e);
          if (mask && !e.defaultPrevented && (e.key === "Delete" || e.key === "Backspace")) {
            e.preventDefault();
            onValue("");
          }
        }}
        onPaste={(e) => {
          rest.onPaste?.(e);
          if (mask && !e.defaultPrevented) {
            e.preventDefault();
            onValue(withoutMask(e.clipboardData.getData("text/plain")));
          }
        }}
        onChange={(e) => {
          if (!mask) return onValue(e.target.value);
          const { data, inputType } = e.nativeEvent as InputEvent;
          const text = data ?? e.target.value.replace(mask, "");
          onValue(inputType?.startsWith("delete") ? "" : withoutMask(text));
        }}
        onFocus={(e) => {
          if (mask) e.currentTarget.select();
          if (keypad) showEnds(e.currentTarget);
          if (!readOnly) {
            setHost(e.currentTarget.closest<HTMLElement>('[aria-modal="true"]') ?? document.body);
            activate(field);
          }
          onFocus?.(e);
        }}
        onBlur={(e) => {
          const el = e.currentTarget;
          if (keypad) el.scrollLeft = 0;
          closeAfterPress(() => {
            if (document.activeElement === el) return;
            setHost(null);
            if (activeField === field) activate(null);
          });
          onBlur?.(e);
        }}
      />
  );
  return (
    <>
      {keypad ? (
        <span className="amount-display" data-size={size}>
          <span className="amount-sizer" data-value={sized} style={px === null ? undefined : { fontSize: `${px}px` }}>
            {input}
          </span>
          {unit && (
            <span className="amount-unit" aria-hidden="true">
              {unit}
            </span>
          )}
        </span>
      ) : (
        input
      )}
      {shown && <Keypad host={host} onKey={press} />}
    </>
  );
}

// A blur closes the keypad only once the press that moved focus is over: closing it at once would
// move the page under the finger between press and release (a tap's focus change lands between
// them on Android), and the press would land on something else, or nowhere.
function closeAfterPress(close: () => void) {
  let done = false;
  const finish = () => {
    if (done) return;
    done = true;
    window.removeEventListener("click", after, true);
    close();
  };
  const after = () => setTimeout(finish, 0);
  window.addEventListener("click", after, true);
  setTimeout(finish, 350);
}

const KEYS = ["1", "2", "3", "4", "5", "6", "7", "8", "9", ".", "0", "delete"] as const;

function Keypad({ host, onKey }: { host: HTMLElement; onKey: (key: string) => void }) {
  const t = useT();
  const panel = useRef<HTMLDivElement>(null);
  const repeat = useRef<ReturnType<typeof setTimeout> | null>(null);
  // A sheet still sliding in moves what it holds: the keypad waits for it to settle.
  const [settled, setSettled] = useState(() => host.getAnimations().length === 0);
  useEffect(() => {
    if (settled) return;
    let live = true;
    void Promise.all(host.getAnimations().map((a) => a.finished.catch(() => undefined))).then(() => live && setSettled(true));
    return () => void (live = false);
  }, [host, settled]);
  useLayoutEffect(() => {
    const el = panel.current;
    if (!el) return;
    const owner = {};
    const measure = () => setKeypadInset(owner, el.getBoundingClientRect().height);
    measure();
    const watch = new ResizeObserver(measure);
    watch.observe(el);
    return () => {
      watch.disconnect();
      clearKeypadInset(owner);
    };
  }, [settled]);
  useEffect(() => () => {
    if (repeat.current) clearTimeout(repeat.current);
  }, []);
  const keep = (e: { preventDefault: () => void }) => e.preventDefault();
  // Held, delete repeats as the OS keyboard's does.
  const hold = (key: string) => {
    if (key !== "delete") return;
    const again = (wait: number) => {
      repeat.current = setTimeout(() => {
        onKey("delete");
        again(80);
      }, wait);
    };
    again(420);
  };
  const release = () => {
    if (repeat.current) clearTimeout(repeat.current);
    repeat.current = null;
  };
  if (!settled) return null;
  return createPortal(
    <div ref={panel} className="amount-keypad" role="group" aria-label={t("components.keypad.label")} data-testid="amount-keypad" onPointerDown={keep} onMouseDown={keep}>
      {KEYS.map((key) => (
        <button
          key={key}
          type="button"
          tabIndex={-1}
          className={`amount-key${key === "delete" ? " is-delete" : ""}`}
          data-testid={`amount-key-${key === "." ? "point" : key}`}
          aria-label={key === "delete" ? t("components.keypad.delete") : key === "." ? t("components.keypad.point") : undefined}
          onPointerDown={() => hold(key)}
          onPointerUp={release}
          onPointerLeave={release}
          onPointerCancel={release}
          onClick={() => onKey(key)}
        >
          {/* What slides in: the key itself is in its place from the start, so an early tap gives its digit. */}
          <span className="amount-key-face">
            {key === "delete" ? (
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d="M9 5h10.5A1.5 1.5 0 0 1 21 6.5v11a1.5 1.5 0 0 1-1.5 1.5H9l-6-7 6-7Z" />
                <path d="m12.5 9.5 5 5m0-5-5 5" />
              </svg>
            ) : (
              key
            )}
          </span>
        </button>
      ))}
    </div>,
    host,
  );
}
