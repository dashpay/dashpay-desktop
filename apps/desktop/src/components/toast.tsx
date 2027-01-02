// Toast (UX-SPEC C21): bottom-centre, 24 pt above the status bar, auto-dismiss. An actionable
// failure is an alert in the same stack: it stays until Dismiss or the next attempt's outcome, and
// a toast shows under it rather than over it. An alert's region comes with it: role=alert is said
// when it is inserted, unlike the status region a toast fills (issue 291). A sheet opened after the
// alert hides it until the sheet closes, so it never covers that sheet's buttons; one raised while a
// sheet is open (that sheet's own refusal) shows over it. On a phone a toast whose time ran out fades
// down and away (`useClosing`); one the lock drops goes at once.

import { useEffect, useRef, useSyncExternalStore, type KeyboardEvent } from "react";
import { device } from "../app/device";
import { useUi } from "../app/ui";
import { useCompact } from "../app/layout";
import { useClosing } from "./sheetExit";
import { DashButton } from "./button";
import { lastSheetOpened, newestOpenSheet, watchSheets } from "./sheetOrder";
import { t, useT } from "../i18n";
import { motion } from "../styles/tokens.generated";
import { currentPage } from "../app/currentPage";

/** `text` is what the toast says; a toast with `discreetText` names an amount, and says that
 * instead whenever Discreet mode is on, the toast already on screen too. */
interface Toast {
  id: number;
  text: string;
  discreetText?: string;
  /** The shell's own (the lock, links, a network switch): it shows while the wallet is locked. */
  shell?: boolean;
}

/** A failure the user may act on; `key` names the attempt a retry repeats. */
interface Alert {
  id: number;
  key: string;
  text: string;
  /** What had focus when it showed: Dismiss gives focus back there. */
  back: Element | null;
  /** `lastSheetOpened()` when it showed: a newer sheet open hides it. */
  sheet: number;
}

let current: Toast | null = null;
let alert: Alert | null = null;
const listeners = new Set<() => void>();
let seq = 0;
let held = false;
/** Whether the toast that went last ran its time out (it may fade away), or was dropped (it goes at once). */
let ranOut = false;

const notify = () => listeners.forEach((l) => l());

function show(toast: Omit<Toast, "id">, seconds: number) {
  if (held && !toast.shell) return;
  const id = ++seq;
  current = { id, ...toast };
  notify();
  globalThis.setTimeout(() => {
    if (current?.id === id) {
      current = null;
      ranOut = true;
      notify();
    }
  }, seconds * 1000);
}

/** Shows `text` as the alert until Dismiss or `clearAlert(key)`; it replaces the alert up. */
export function showAlert(text: string, key: string) {
  if (held) return;
  alert = { id: ++seq, key, text, back: document.activeElement, sheet: lastSheetOpened() };
  notify();
}

/** Drops the alert when it is `key`'s: the attempt is being retried, or a retry worked. */
export function clearAlert(key: string) {
  if (alert?.key !== key) return;
  alert = null;
  notify();
}

export function showToast(text: string, seconds: number = motion.toastDuration, discreetText?: string) {
  show({ text, discreetText }, seconds);
}

/** A toast that names nothing of the wallet, so it shows while the wallet is locked too. */
export function showShellToast(text: string, seconds: number = motion.toastDuration) {
  show({ text, shell: true }, seconds);
}

/** Whether a toast of the shell's own is up: a payment's waits for it to go. */
export const shellToastUp = (): boolean => current?.shell === true;

/** Calls `f` each time a toast of the shell's own has gone. Returns the undo. */
export function onShellToastGone(f: () => void): () => void {
  let up = shellToastUp();
  return subscribe(() => {
    const was = up;
    up = shellToastUp();
    if (was && !up) f();
  });
}

/** Drops the shell's own toast when it says `text`, which no longer holds. */
export function dropShellToast(text: string) {
  if (!current?.shell || current.text !== text) return;
  current = null;
  ranOut = false;
  notify();
}

/** While the wallet is locked (App), a page's or a flow's toast may name an amount, a wallet or a
 * contact: the one up goes, and none shows until the unlock. */
export function holdWalletToasts(hold: boolean) {
  held = hold;
  if (!hold) return;
  const dropToast = current !== null && !current.shell;
  if (!dropToast && !alert) return;
  if (dropToast) {
    current = null;
    ranOut = false;
  }
  alert = null;
  notify();
}

/** iOS "Copied" toast after every copy (UX-SPEC §3.2). A `secret` (a key) goes through
 * `device.copySecret`, which a phone marks sensitive and clears later. */
export async function copyWithToast(text: string, secret = false, saidInPlace = false): Promise<boolean> {
  try {
    await (secret ? device.copySecret(text) : navigator.clipboard.writeText(text));
    device.copied();
    if (!saidInPlace) showToast(t("components.copy.copied"), motion.toastCopiedDuration);
    return true;
  } catch {
    showToast(t("components.copy.failed"));
    return false;
  }
}

const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => void listeners.delete(l);
};

/** Another wallet's alert would read as this one's: a switch drops it. */
function dropAlertOnSwitch(walletId: string | null) {
  const seen = useRef(walletId);
  useEffect(() => {
    if (seen.current === walletId) return;
    seen.current = walletId;
    if (!alert) return;
    alert = null;
    notify();
  }, [walletId]);
}

export function ToastHost() {
  const toast = useSyncExternalStore(subscribe, () => current);
  // The toast that ran out stays, fading, for its exit; what it said is kept for that.
  // It fades only on its own time, in front of the wallet: not while the wallet is locked, nor under a sheet
  // opened since (the toast is that sheet's banner then).
  const exit = useClosing(toast !== null, useCompact() && ranOut && !held && newestOpenSheet() === 0);
  const lastToast = useRef(toast);
  if (toast) lastToast.current = toast;
  const said = toast ?? (exit.closing ? lastToast.current : null);
  // Once it is gone, nothing of it is kept for a later render to draw (the lock drops it so).
  useEffect(() => {
    if (!toast && !exit.closing) lastToast.current = null;
  });
  const shown = useSyncExternalStore(subscribe, () => alert);
  const underSheet = useSyncExternalStore(watchSheets, newestOpenSheet) > (shown?.sheet ?? Infinity);
  const discreet = useUi((u) => u.discreet);
  dropAlertOnSwitch(useUi((u) => u.walletId));
  const tr = useT();
  const host = useRef<HTMLDivElement>(null);
  const dismiss = (a: Alert) => {
    const hadFocus = host.current?.contains(document.activeElement) ?? false;
    clearAlert(a.key);
    if (!hadFocus) return;
    const back = a.back instanceof HTMLElement && a.back.isConnected && a.back !== document.body ? a.back : currentPage()?.querySelector<HTMLElement>("h1");
    if (back && !back.matches("button, a[href], input, select, textarea, [tabindex]")) back.tabIndex = -1;
    back?.focus({ preventScroll: true });
  };
  const onKey = (e: KeyboardEvent, a: Alert) => {
    if (e.key !== "Escape") return;
    e.stopPropagation();
    dismiss(a);
  };
  return (
    <div className={shown ? "toast-stack has-alert" : "toast-stack"}>
      {shown && (
        <div className={underSheet ? "toast-alert is-under-sheet" : "toast-alert"} role="alert" key={shown.id} ref={host} data-testid="toast-alert" onKeyDown={(e) => onKey(e, shown)}>
          <span className="toast-alert-text" data-testid="toast-alert-text">
            {shown.text}
          </span>
          <DashButton variant="tintedWhite" size="small" className="toast-alert-dismiss" data-testid="toast-alert-dismiss" onClick={() => dismiss(shown)}>
            {tr("components.toast.dismiss")}
          </DashButton>
        </div>
      )}
      <div className="toast-host" role="status" aria-live="polite">
        {said && (
          <div
            className="toast"
            data-testid="toast"
            key={said.id}
            data-closing={exit.closing || undefined}
            aria-hidden={exit.closing || undefined}
            onAnimationEnd={(e) => exit.closing && e.target === e.currentTarget && exit.end()}
          >
            {discreet && said.discreetText !== undefined ? said.discreetText : said.text}
          </div>
        )}
      </div>
    </div>
  );
}
