// The app PIN's pad (briefs/pin-unlock.md): a dot a digit and a numeric pad drawn as the money keypad's,
// the phone's own (iOS: borderless digits; Android: Material tonal keys). No text field, so no caret
// and no system keyboard; a hardware keyboard types into it too. The digits live in a ref, never in
// React state or the DOM, and are handed over once, when the last one is entered.

import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { device } from "../app/device";
import { FEW_PIN_TRIES, PIN_LENGTH, triesLeftText, wrongPinText, type PinLength } from "../app/pin";
import { useT, type Translate } from "../i18n";
import { monotonicMs } from "../app/monotonic";
import { useCaptureGuard, useUi } from "../app/ui";
import { PinChoices } from "./PinChoices";
import { untilGiveWay } from "./sheetExit";

/** `false`: the PIN was wrong (the dots shake). */
export type PinSubmit = (pin: string) => boolean | void | Promise<boolean | void>;

export interface PinEntry {
  /** Digits the PIN has. */
  length: PinLength;
  /** Digits entered so far. */
  count: number;
  /** Bumped by each refusal; the dots shake when it changes. */
  shake: number;
  /** The last entry was refused, until the next one goes or `reset`: "Wrong PIN" under the dots. */
  refused: boolean;
  /** Refused and no key pressed since: the dots leave the saying to the status line. */
  quiet: boolean;
  /** Dots drawn filled from the last digit while the entry is checked and, if it is refused, while it
   * shakes; none once it is accepted. A count only, never the digits: those go at the last digit, and
   * `count` goes where it always has, even while the dots stay drawn. The next key, `reset`, the shake's
   * end or leaving the app drops it; a refusal whose dots were dropped while checked shakes them empty. */
  kept: number;
  /** A refusal's shake is running: from the refusal (none under reduced motion) to the shake's end, so a
   * pad drawn again later (a sheet's next step) does not shake for a refusal it did not see. */
  shaking: boolean;
  /** The dots' shake has ended: the kept dots go. */
  settle(): void;
  busy: boolean;
  /** The drawn pad, when `PinPadView` draws it: a covered pad takes no key. */
  root: { current: HTMLDivElement | null };
  press(digit: string): void;
  remove(): void;
  /** Shakes the dots and clears them (a refusal the submit did not return). */
  refuse(): void;
  /** Clears the dots and a refusal without a shake (a held PIN the caller used or dropped, the biometric asked instead). */
  reset(): void;
}

/** Whether `pad` is under something: in inert content, or in a sheet another sheet is open over. */
export function padCovered(pad: HTMLElement | null): boolean {
  if (!pad) return false;
  if (pad.closest("[inert]")) return true;
  const own = pad.closest('[aria-modal="true"]');
  if (!own) return false;
  const open = pad.ownerDocument.querySelectorAll('[aria-modal="true"]');
  return open[open.length - 1] !== own;
}

const CLIP_OVERFLOW = /auto|scroll|hidden|clip/;

/** The visible box of `el` clipped to the viewport and every scrollable or clipping ancestor. */
export function visibleClip(el: HTMLElement): { top: number; bottom: number; left: number; right: number; width: number; height: number } {
  const win = el.ownerDocument?.defaultView ?? (typeof window !== "undefined" ? window : null);
  const vv = win?.visualViewport;
  let top = vv?.offsetTop ?? 0;
  let left = vv?.offsetLeft ?? 0;
  let right = left + (vv?.width ?? win?.innerWidth ?? 0);
  let bottom = top + (vv?.height ?? win?.innerHeight ?? 0);
  for (let p = el.parentElement; p && p !== el.ownerDocument?.documentElement; p = p.parentElement) {
    const s = win?.getComputedStyle?.(p);
    if (!s) continue;
    const clipX = CLIP_OVERFLOW.test(s.overflowX);
    const clipY = CLIP_OVERFLOW.test(s.overflowY);
    if (!clipX && !clipY) continue;
    const r = p.getBoundingClientRect();
    if (clipX) {
      left = Math.max(left, r.left);
      right = Math.min(right, r.right);
    }
    if (clipY) {
      top = Math.max(top, r.top);
      bottom = Math.min(bottom, r.bottom);
    }
  }
  return { top, bottom, left, right, width: Math.max(0, right - left), height: Math.max(0, bottom - top) };
}

/** Whether `el` is meaningfully visible on screen (not scrolled past the viewport or a scroll container). */
export function elementOnScreen(el: HTMLElement | null): boolean {
  if (!el || el.getClientRects().length === 0) return false;
  const r = el.getBoundingClientRect();
  if (r.width <= 0 || r.height <= 0) return false;
  const clip = visibleClip(el);
  const visW = Math.min(r.right, clip.right) - Math.max(r.left, clip.left);
  const visH = Math.min(r.bottom, clip.bottom) - Math.max(r.top, clip.top);
  if (visW <= 0 || visH <= 0) return false;
  const needH = Math.min(r.height * 0.5, clip.height * 0.5, 44);
  const needW = Math.min(r.width * 0.5, clip.width * 0.5, 44);
  return visH >= needH && visW >= needW;
}

/** Whether `pad` (its dots and keys, when present) is visible on screen so hardware-keyboard digits never authorise blind. */
export function padOnScreen(pad: HTMLElement | null): boolean {
  if (!elementOnScreen(pad)) return false;
  const dots = pad?.querySelector?.<HTMLElement>(".pin-dots-wrap");
  if (dots && !elementOnScreen(dots)) return false;
  const keys = pad?.querySelector?.<HTMLElement>(".pin-keys");
  if (keys && !elementOnScreen(keys)) return false;
  return true;
}

/** The entry behind a pad: `active` takes a hardware keyboard's digits (one pad at a time). */
export function usePinEntry({
  length,
  onComplete,
  disabled = false,
  active = true,
  hold = false,
  onClear,
  onInput,
  beforeKey,
}: {
  /** The wallet's own PIN's (`pinLengthOf`), or a new one's: the last digit completes the entry. */
  length: PinLength;
  onComplete: PinSubmit;
  disabled?: boolean;
  active?: boolean;
  /** The PIN is a field's value: the dots stay full after the last digit until Delete or `reset`. */
  hold?: boolean;
  /** Delete on a held PIN: the caller drops it. */
  onClear?: () => void;
  /** A digit or Delete the pad took. */
  onInput?: () => void;
  /** Called before a hardware-keyboard digit is accepted; return `false` to reject it (e.g. after scrolling required context into view). */
  beforeKey?: (pad: HTMLDivElement) => boolean;
}): PinEntry {
  const digits = useRef("");
  const [count, setCount] = useState(0);
  const [shake, setShake] = useState(0);
  const [refused, setRefused] = useState(false);
  const [quiet, setQuiet] = useState(false);
  const [kept, setKept] = useState(0);
  const [shaking, setShaking] = useState(false);
  const [busy, setBusy] = useState(false);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      digits.current = "";
    };
  }, []);
  const complete = useRef(onComplete);
  complete.current = onComplete;
  const cleared = useRef(onClear);
  cleared.current = onClear;
  const input = useRef(onInput);
  input.current = onInput;
  const guardKey = useRef(beforeKey);
  guardKey.current = beforeKey;
  const held = useRef(false);
  const root = useRef<HTMLDivElement | null>(null);
  const blocked = disabled || busy;

  const reset = useCallback(() => {
    digits.current = "";
    held.current = false;
    setCount(0);
    setKept(0);
    setRefused(false);
    setQuiet(false);
  }, []);

  const refuse = useCallback(() => {
    digits.current = "";
    held.current = false;
    setCount(0);
    setShake((n) => n + 1);
    // The refused entry's dots, still drawn from its check, stay drawn while they shake, then go; with
    // no shake they go at once.
    const still = typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
    setShaking(!still);
    setKept((drawn) => (still ? 0 : drawn));
    setRefused(true);
    setQuiet(true);
    device.haptic("error");
  }, []);

  const settle = useCallback(() => {
    setKept(0);
    setShaking(false);
  }, []);

  const press = useCallback(
    (digit: string) => {
      if (blocked || held.current || !/^\d$/.test(digit) || digits.current.length >= length) return;
      input.current?.();
      setQuiet(false);
      // A key during the shake starts the new entry: its own dot only, in this frame.
      setKept(0);
      digits.current += digit;
      device.haptic("selection");
      if (digits.current.length < length) return setCount(digits.current.length);
      const pin = digits.current;
      digits.current = "";
      setRefused(false);
      setCount(length);
      if (hold) {
        held.current = true;
        void complete.current(pin);
        return;
      }
      // Every dot stays drawn while it is checked, even where the check disables the pad (which empties
      // `count`): a refusal shakes them, an acceptance drops them with `count`.
      setKept(length);
      setBusy(true);
      void Promise.resolve(complete.current(pin))
        .catch(() => false)
        .then((ok) => {
          if (!mounted.current) return;
          setBusy(false);
          setCount(0);
          if (ok === false) refuse();
          else setKept(0);
        });
    },
    [blocked, hold, length, refuse],
  );

  const remove = useCallback(() => {
    if (blocked) return;
    input.current?.();
    if (held.current) {
      reset();
      cleared.current?.();
      return;
    }
    if (digits.current.length === 0) return;
    digits.current = digits.current.slice(0, -1);
    device.haptic("selection");
    setCount(digits.current.length);
  }, [blocked, reset]);

  useEffect(() => {
    if (!active || blocked) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey || e.defaultPrevented) return;
      const target = e.target as HTMLElement | null;
      if (target?.closest("input, textarea, select, [contenteditable]")) return;
      // Only a pad that is drawn, on top, and on screen takes keys: with none drawn, under a sheet
      // or inert, or scrolled out of view, a digit must not enter a PIN blind (#2486).
      const pad = root.current;
      if (!pad || pad.getClientRects().length === 0 || padCovered(pad)) return;
      if (/^\d$/.test(e.key)) {
        if (guardKey.current && !guardKey.current(pad)) {
          e.preventDefault();
          return;
        }
        if (!padOnScreen(pad)) {
          pad.scrollIntoView?.({ block: "nearest" });
          e.preventDefault();
          return;
        }
        press(e.key);
      } else if (e.key === "Backspace") {
        if (!padOnScreen(pad)) return;
        remove();
      } else return;
      e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [active, blocked, press, remove]);

  // Each refusal's shake (360 ms) ends by 400 ms even if its end never comes (a starved frame).
  useEffect(() => {
    if (!shaking) return;
    const timer = window.setTimeout(settle, 400);
    return () => window.clearTimeout(timer);
  }, [shaking, shake, settle]);

  // The kept dots go at once when the app is left, the wallet locks or a sheet opens over the pad (`giveWay`).
  useEffect(() => (kept ? untilGiveWay(() => setKept(0)) : undefined), [kept]);

  // Digits typed toward another length are no part of this PIN.
  const typedFor = useRef(length);
  useLayoutEffect(() => {
    if (typedFor.current === length) return;
    typedFor.current = length;
    reset();
  }, [length, reset]);

  // A wait or a lockout clears what was typed (a held PIN stays: the caller is about to use it).
  useEffect(() => {
    if (!disabled || held.current) return;
    digits.current = "";
    setCount(0);
  }, [disabled]);

  return { length, count, shake, refused, quiet, kept, shaking, busy, root, press, remove, refuse, reset, settle };
}

/** The dots; a screen reader hears how many are entered, never which digits. Right after a refusal
 * the status line under them says it, so they say nothing until a key is pressed. */
export function PinDots({ entry, testId }: { entry: Pick<PinEntry, "length" | "count" | "shake" | "quiet" | "kept" | "shaking" | "settle">; testId: string }) {
  const t = useT();
  // A refused entry's dots shake filled, then go (`kept`); `data-count` is always what is entered.
  const drawn = entry.kept || entry.count;
  return (
    <div className="pin-dots-wrap">
      <div
        key={entry.shake}
        className={`pin-dots${entry.shaking ? " is-shaking" : ""}`}
        data-testid={`${testId}-dots`}
        data-count={entry.count}
        aria-hidden="true"
        onAnimationEnd={(e) => {
          // In this frame: one more painted frame would show the full row at rest.
          if (e.target === e.currentTarget) flushSync(entry.settle);
        }}
      >
        {Array.from({ length: entry.length }, (_, i) => (
          <span key={i} className={`pin-dot${i < drawn ? " is-filled" : ""}`} />
        ))}
      </div>
      <span className="sr-only" role="status" aria-live="polite" data-testid={`${testId}-said`}>
        {entry.quiet ? "" : t("components.pin.entered", { count: entry.count, total: entry.length })}
      </span>
    </div>
  );
}

/** The bottom-left key: the phone's biometric, when the wallet can use it. */
export interface PinBiometricKey {
  label: string;
  kind: "face" | "fingerprint";
  onPress: () => void;
}

/** The pad's keys, drawn as the phone's own. */
export function PinKeys({ entry, disabled = false, biometric, testId }: { entry: PinEntry; disabled?: boolean; biometric?: PinBiometricKey | null; testId: string }) {
  const t = useT();
  // The press shows which digit was taken.
  useCaptureGuard();
  const hidden = useUi((s) => s.prefs.hidePinPresses);
  const off = disabled || entry.busy;
  const key = (d: string) => (
    <button key={d} type="button" className="pin-key" data-testid={`${testId}-key-${d}`} disabled={off} onClick={() => entry.press(d)}>
      {d}
    </button>
  );
  return (
    <div ref={entry.root} className="pin-keys" data-os={device.info.os === "ios" ? "ios" : "android"} data-testid={`${testId}-keys`} data-press-hidden={hidden || undefined} role="group" aria-label={t("components.pin.pad")}>
      {["1", "2", "3", "4", "5", "6", "7", "8", "9"].map(key)}
      {biometric ? (
        <button
          type="button"
          className="pin-key pin-key-icon"
          data-testid={`${testId}-biometric`}
          aria-label={biometric.label}
          disabled={entry.busy}
          onClick={() => {
            // The answer is the biometric's now: a wrong PIN before it is no longer the news.
            entry.reset();
            biometric.onPress();
          }}
        >
          <BiometricGlyph kind={biometric.kind} />
        </button>
      ) : (
        <span className="pin-key-blank" aria-hidden="true" />
      )}
      {key("0")}
      <button type="button" className="pin-key pin-key-icon" data-testid={`${testId}-delete`} aria-label={t("components.pin.delete")} disabled={off || entry.count === 0} onClick={entry.remove}>
        <svg viewBox="0 0 24 24" aria-hidden="true" className="pin-glyph">
          <path d="M8.5 5.5h10a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-10L3 12Z" />
          <path d="m11 9.5 5 5m0-5-5 5" />
        </svg>
      </button>
    </div>
  );
}

/** Which PIN a pad asks for, said to a screen reader as it changes, also where focus doesn't move. Nothing is said of the
 * first: its heading is read. It stands outside what is drawn anew for the next PIN. */
export function PinAsked({ children }: { children: string }) {
  const [first] = useState(children);
  const [changed, setChanged] = useState(false);
  if (!changed && children !== first) setChanged(true);
  return (
    <span className="sr-only" role="status" data-testid="pin-asked">
      {changed ? children : ""}
    </span>
  );
}

/** Dots over keys, for a sheet or a step; the caller keeps the entry. */
export function PinPadView({
  title,
  asks = false,
  testId,
  entry,
  disabled = false,
  biometric,
  status,
  attemptsLeft,
  waitSecs,
  verifying = false,
}: {
  /** The pad checks a PIN: a refusal shows "Wrong PIN". */
  verifying?: boolean;
  /** The pad's own heading; leave it out where the screen's title says it. */
  title?: ReactNode;
  /** It is one of several PINs asked for in a row: only the heading says which, so a short phone keeps it (pin.css). */
  asks?: boolean;
  testId: string;
  entry: PinEntry;
  disabled?: boolean;
  biometric?: PinBiometricKey | null;
  status?: string | null;
  /** The phone's attempts left, from the first wrong one: said in the line when `status` says nothing. */
  attemptsLeft?: number | null;
  /** A wait's seconds left: in the status line, said at its start and at coarse steps. */
  waitSecs?: number | null;
}) {
  return (
    <div ref={entry.root} className="pin-pad" data-testid={testId}>
      {title !== undefined && <h2 className="pin-title" data-asks={asks || undefined}>{title}</h2>}
      <PinDots entry={entry} testId={testId} />
      <PinStatus testId={`${testId}-status`} status={status} attemptsLeft={attemptsLeft} waitSecs={waitSecs} wrong={verifying && entry.refused} refusal={entry.shake} />
      <PinKeys entry={entry} disabled={disabled} biometric={biometric} testId={testId} />
    </div>
  );
}

/** A new PIN entered twice; `onPin` may answer `false` when it was not taken. A mismatch says so and asks for the confirmation again; a second one
 * starts over from the first entry, so no Back is needed. The first entry is a ref, dropped on use. */
export function useNewPin({ disabled, onPin }: { disabled?: boolean; onPin: (pin: string) => unknown }) {
  const [length, setLength] = useState<PinLength>(PIN_LENGTH);
  const first = useRef<string | null>(null);
  const misses = useRef(0);
  const [confirming, setConfirming] = useState(false);
  const [mismatch, setMismatch] = useState(false);
  useEffect(() => () => void (first.current = null), []);
  const entry = usePinEntry({
    length,
    disabled,
    onComplete: async (pin) => {
      if (first.current === null) {
        first.current = pin;
        misses.current = 0;
        setMismatch(false);
        setConfirming(true);
        return true;
      }
      if (pin !== first.current) {
        setMismatch(true);
        if (++misses.current >= 2) {
          first.current = null;
          setConfirming(false);
        }
        return false;
      }
      first.current = null;
      setMismatch(false);
      // Not taken, and no wrong PIN: the next one is typed from its first entry.
      if ((await onPin(pin)) === false) setConfirming(false);
      return true;
    },
  });
  /** Another length starts over from the first entry. */
  const choose = (next: PinLength) => {
    first.current = null;
    setLength(next);
    setConfirming(false);
    setMismatch(false);
  };
  return { entry, confirming, mismatch, choose };
}

/** A new PIN in a sheet: Set a PIN, then Confirm PIN; `onPin` gets the PIN once both agree. */
export function NewPin({
  testId,
  title,
  error,
  busy = false,
  onPin,
  onPassphrase,
  onPhrase,
  phraseOf,
}: {
  testId: string;
  /** The first entry's heading, where the sheet's own title already says "Set a PIN". */
  title?: string;
  error?: string | null;
  busy?: boolean;
  /** `false`: the PIN was not taken, and the pad starts over from its first entry. */
  onPin: (pin: string) => void | Promise<void | boolean>;
  /** A passphrase instead, where the step can set one. */
  onPassphrase?: () => void;
  /** See `PinChoices`, both. */
  onPhrase?: () => void;
  phraseOf?: string;
}) {
  const t = useT();
  const { entry, confirming, mismatch, choose } = useNewPin({ disabled: busy, onPin });
  const asked = confirming ? t("lock.pin.confirm") : (title ?? t("lock.pin.set"));
  return (
    <>
      <PinAsked>{asked}</PinAsked>
      <PinPadView
        title={asked}
        asks
        testId={testId}
        entry={entry}
        disabled={busy}
        status={mismatch ? t("lock.pin.mismatch") : error}
      />
      <PinChoices testId={testId} length={entry.length} disabled={busy} onLength={choose} onPassphrase={onPassphrase} onPhrase={onPhrase} phraseOf={phraseOf} />
    </>
  );
}

/** The line under the dots, where the eye is after the dots shake, always one line: "Wrong PIN"
 * (the refusal's own line, else from the phone's `attemptsLeft`), the last three saying what the
 * last try does instead (before the next attempt too), another refusal, or a wait ("Try again in
 * 5:59 · 6 tries left", the count in its short form). The wait
 * is a timer a screen reader does not read out each second: the same words are said when it starts
 * and again at coarse steps (each minute; each ten minutes above an hour). Its height is kept. */
export function PinStatus({
  testId,
  status: given,
  attemptsLeft,
  waitSecs,
  wrong = false,
  refusal = 0,
}: {
  testId: string;
  status?: string | null;
  attemptsLeft?: number | null;
  waitSecs?: number | null;
  wrong?: boolean;
  /** The pad's count of refusals (`PinEntry.shake`): each one is a new alert, so a screen reader says
   * it again even when the words are the same as the last. */
  refusal?: number;
}) {
  const t = useT();
  // Before a try, only the last few are said (what the last one does); a wrong one says the count.
  const status = given ?? (attemptsLeft != null && attemptsLeft <= FEW_PIN_TRIES ? triesLeftText(t, attemptsLeft) : null);
  // Beside a wait only the count (never a refusal's own line): the whole line stays one line.
  const wait = waitSecs ? t("lock.pin.wait", { wait: waitText(t, waitSecs) }) : null;
  const shown = wait && attemptsLeft != null ? t("lock.pin.waitAnd", { wait, left: t("lock.pin.triesLeft", { count: attemptsLeft }) }) : wait;
  const said = useRef<{ step: number; text: string } | null>(null);
  if (!waitSecs || !shown) said.current = null;
  else {
    const step = waitSecs >= 3600 ? Math.floor(waitSecs / 600) : Math.floor(waitSecs / 60);
    if (said.current?.step !== step) said.current = { step, text: shown };
  }
  // A wrong PIN says so (the refusal's own line when it gave one); the last three say what the last
  // try does instead.
  const line = wrong ? (given ?? (attemptsLeft != null ? wrongPinText(t, attemptsLeft) : t("components.pin.wrong"))) : status;
  return (
    <>
      {shown ? (
        // The ticking line is for the eye; assistive tech hears the same words once, at coarse steps
        // (the status below), so it is not read or listed twice.
        <p className="pin-status" role="timer" aria-hidden="true" data-testid={testId}>
          {shown}
        </p>
      ) : (
        <p key={refusal} className={`pin-status${line ? " is-problem" : ""}`} role="alert" data-testid={testId} data-wrong={wrong || undefined}>
          {line}
        </p>
      )}
      <span className="sr-only" role="status" data-testid={`${testId}-wait-said`}>
        {said.current?.text}
      </span>
    </>
  );
}

/** Seconds left until `retryAt` (on [`monotonicMs`], never the wall clock), ticking each second;
 * `null` once it is over. */
export function useCountdown(retryAt: number | null): number | null {
  const [now, setNow] = useState(() => monotonicMs());
  useEffect(() => {
    if (retryAt === null) return;
    setNow(monotonicMs());
    const id = window.setInterval(() => setNow(monotonicMs()), 1000);
    return () => window.clearInterval(id);
  }, [retryAt]);
  if (retryAt === null) return null;
  const left = Math.ceil((retryAt - now) / 1000);
  return left > 0 ? left : null;
}

/** A wait as a person reads it: "0:59", "5:59" below an hour, "21 h 35 min" above. */
export function waitText(t: Translate, secs: number): string {
  if (secs >= 3600) return t("lock.pin.waitHours", { hours: String(Math.floor(secs / 3600)), minutes: String(Math.floor((secs % 3600) / 60)) });
  return `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}`;
}

/** Face ID's frame or a fingerprint, as the OS draws its key. */
export function BiometricGlyph({ kind }: { kind: "face" | "fingerprint" }) {
  return kind === "face" ? (
    <svg viewBox="0 0 24 24" aria-hidden="true" className="pin-glyph">
      <path d="M3.5 8V6a2.5 2.5 0 0 1 2.5-2.5h2M16 3.5h2A2.5 2.5 0 0 1 20.5 6v2M20.5 16v2a2.5 2.5 0 0 1-2.5 2.5h-2M8 20.5H6A2.5 2.5 0 0 1 3.5 18v-2" />
      <path d="M8.5 9v1.5M15.5 9v1.5M12 9v4h-1M9 15.5c1.7 1.3 4.3 1.3 6 0" />
    </svg>
  ) : (
    <svg viewBox="0 0 24 24" aria-hidden="true" className="pin-glyph">
      <path d="M6 7a8 8 0 0 1 12 0M4.5 12a7.5 7.5 0 0 1 15 0v1.5M7.5 19a12 12 0 0 0 1-4.5V12a3.5 3.5 0 0 1 7 0v2M12 12v2.5a10 10 0 0 1-2 6M15.5 16.5a15 15 0 0 1-1 4M19.5 16a13 13 0 0 1-.5 2.5" />
    </svg>
  );
}
