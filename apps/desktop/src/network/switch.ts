// The network switch (row 74): `switch_network` moves the window to the other network, then the
// page boots again, so no query, store, model or listener of the network it left survives. A
// refusal changes nothing and is said under the picker; a switch that closed the network (it went
// through, or it failed after the close) always boots again, with a note for the next page.

import type { Backend } from "../api/backend";
import { isAppError } from "../api/backend";
import type { ChosenNetwork } from "../api/generated/types";
import { storeRefusal, type StoreRefusedData } from "../api/storeOpen";
import { releaseListeners } from "../api/tauri";
import { linksTaken } from "../app/shellBridge";
import { prefsWritten } from "../settings/prefs";
import { NetworkText, type BusyItem } from "./choice";

/** Where a failed switch leaves its note for the page that boots after it. */
const NOTE_KEY = "dw-network-switch-note";

/** The note a failed switch left for this page, once. */
export function takeSwitchNote(): string | null {
  try {
    const note = sessionStorage.getItem(NOTE_KEY);
    if (note !== null) sessionStorage.removeItem(NOTE_KEY);
    return note;
  } catch {
    return null;
  }
}

function leaveSwitchNote(note: string) {
  try {
    sessionStorage.setItem(NOTE_KEY, note);
  } catch {
    // No storage: the page boots without the note.
  }
}

/** What a switch to `target` that failed with `e` means: a refusal said in place (nothing changed),
 * or a failure after the close, which boots the page again with its note. `canLock`: the vault is
 * encrypted, so the user can lock it (which ends a flow's lease). */
export function switchOutcome(e: unknown, target: ChosenNetwork, from: ChosenNetwork, canLock = false): { problem: string } | { reboot: string } | { recovery: StoreRefusedData } {
  const refusal = storeRefusal(e);
  if (refusal?.screen.lines.some((l) => l.key === "storeUpgrade.refused.wayOut.damaged")) return { recovery: refusal };
  const refused = closeRefusal(e, canLock);
  if (refused !== null) return { problem: refused };
  if (isAppError(e)) {
    const data = e.data;
    if (e.code === "app.network_switch_failed" && data?.kind === "networkSwitch")
      return { reboot: data.rolledBack ? NetworkText.backOn(target, from) : NetworkText.noneOpen(target, from) };
    return { problem: NetworkText.notSwitched };
  }
  return { problem: NetworkText.notSwitched };
}

/** A close refusal's lines; a reason without one says the engine's error. */
export type CloseRefusalText = Pick<typeof NetworkText, "busy" | "busyDraining"> & { walletOpening: string | null; shieldedUnresolved: string | null; transferPreparing: string | null };

/** Why closing the network was refused (what runs on it, a wallet opening, a shielded spend, a
 * transfer being prepared), in `text`; null for any other failure. */
export function closeRefusal(e: unknown, canLock = false, text: CloseRefusalText = NetworkText): string | null {
  if (!isAppError(e)) return null;
  const data = e.data;
  if (e.code === "app.network_busy" && data?.kind === "networkBusy") {
    if (data.draining) return text.busyDraining;
    const waits: BusyItem[] = [...(data.broadcast ? (["payment"] as const) : []), ...data.flows];
    if (waits.length > 0 || data.mixing) return text.busy(waits, data.mixing, data.stalled && canLock ? data.flows : []);
  }
  if (data?.kind === "networkCloseRefused" && data.reason === "walletOpening") return text.walletOpening;
  if (data?.kind === "networkCloseRefused" && data.reason === "shieldedSpendUnresolved") return text.shieldedUnresolved;
  if (data?.kind === "networkCloseRefused" && data.reason === "transferPreparing") return text.transferPreparing;
  return null;
}

let activeSwitch: Promise<unknown> | null = null;

/** Tracks an in-flight `switch_network` IPC call so `bootAgain()` waits for it to settle instead
 * of reloading the webview mid-switch. The barrier settles cleanly on either outcome so a handled
 * refusal on the original promise never emits an unhandled rejection. */
export function trackNetworkSwitch<T>(pending: Promise<T>): Promise<T> {
  const tracked = pending
    .then(
      () => undefined,
      () => undefined,
    )
    .finally(() => {
      if (activeSwitch === tracked) activeSwitch = null;
    });
  activeSwitch = tracked;
  return pending;
}

/** Resolves once any in-flight `switch_network` call has settled. */
export async function networkSwitchSettled(): Promise<void> {
  const pending = activeSwitch;
  if (!pending) return;
  await pending.catch(() => undefined);
}

/** Boots the page again on the window's network: after any in-flight network switch and settings
 * write, with every event subscription ended (Tauri keeps a listener's entry across a reload otherwise). */
export async function bootAgain(note: string | null = null, reload: () => void = () => location.reload()) {
  if (note !== null) leaveSwitchNote(note);
  await networkSwitchSettled();
  await prefsWritten();
  await linksTaken();
  await releaseListeners();
  reload();
}

/** Whether a wallet of this network has a transfer or a lock that is not finished: Core →
 * Shielded locks, "Add from Dash wallet" locks not applied, top-ups pending or stuck. A read that
 * fails counts as one: the question then says there may be some. */
export async function hasPendingLocks(backend: Backend, walletIds: string[]): Promise<boolean> {
  const some = <T>(read: Promise<T[] | null | undefined>) => read.then((rows) => (rows?.length ?? 0) > 0).catch(() => true);
  const checks = walletIds.flatMap((id) => [
    some(backend.unfinishedTransfers(id).then((t) => t?.locks)),
    some(backend.pendingPlatformFunds(id)),
    some(backend.creditsPendingTopUps(id)),
    some(backend.creditsStuckTopUpFundings(id)),
  ]);
  return (await Promise.all(checks)).some(Boolean);
}
