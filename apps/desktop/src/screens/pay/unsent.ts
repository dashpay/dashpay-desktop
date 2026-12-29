// Payments not sent after Dash moved for them, whose page went before it could say so (a lock takes it down at
// once, or the user left): kept by wallet, for the window to say once that wallet shows (App.tsx). In memory.

import { useSyncExternalStore } from "react";
import type { Outcome } from "./model";

export type Unsent = Extract<Outcome, { kind: "failed" }>;

const unsent = new Map<string, readonly Unsent[]>();
/** Replaced as a wallet goes: a payment begun before that leaves nothing behind for one added again. */
const eras = new Map<string, symbol>();
const listeners = new Set<() => void>();
const changed = () => listeners.forEach((l) => l());

const eraOf = (walletId: string): symbol => {
  const era = eras.get(walletId) ?? Symbol();
  eras.set(walletId, era);
  return era;
};

/** Where a payment of `walletId` that begins now leaves its result, should its page go. */
export function unsentKeeper(walletId: string): (o: Unsent) => void {
  const era = eraOf(walletId);
  return (o) => {
    if (eras.get(walletId) !== era) return;
    unsent.set(walletId, [...(unsent.get(walletId) ?? []), o]);
    changed();
  };
}

export const unsentOf = (walletId: string): Unsent | null => unsent.get(walletId)?.[0] ?? null;

/** `o` was read. */
export function unsentRead(walletId: string, o: Unsent) {
  const rest = (unsent.get(walletId) ?? []).filter((u) => u !== o);
  if (rest.length > 0) unsent.set(walletId, rest);
  else unsent.delete(walletId);
  changed();
}

/** A wallet removed, or every wallet (a network switch, a wipe). */
export function forgetUnsent(walletId?: string) {
  if (walletId === undefined) {
    unsent.clear();
    eras.clear();
  } else {
    unsent.delete(walletId);
    eras.delete(walletId);
  }
  changed();
}

/** The oldest one of `walletId` still to be read. */
export const useUnsent = (walletId: string | undefined): Unsent | null =>
  useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => void listeners.delete(l);
    },
    () => (walletId === undefined ? null : unsentOf(walletId)),
  );
