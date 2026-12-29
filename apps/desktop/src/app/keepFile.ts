// The wallets whose "keep the file" line someone has read and closed. No recovery phrase brings such a wallet
// back (`needsItsKeys`): on a phone the page that ends its import says so, and Home says it until
// then. What is kept is that it was read, never that it is owed, so an app that ended or locked in the middle
// of an import owes it too, and a store that loses this says it once more. With it goes when: a wallet added
// again after that is owed it, also where nothing noticed that the first one went.

import { useSyncExternalStore } from "react";
import type { WalletSummary } from "../api/generated/types";

const STORAGE_KEY = "dashwallet.keep-file-read";

type Read = Readonly<Record<string, number>>;

const NONE: Read = {};
const listeners = new Set<() => void>();
let read: Read | null = null;

function readTimes(): Read {
  if (read) return read;
  try {
    const value = typeof localStorage === "undefined" ? null : localStorage.getItem(STORAGE_KEY);
    const parsed: unknown = value ? JSON.parse(value) : {};
    read = typeof parsed === "object" && parsed !== null ? (Object.fromEntries(Object.entries(parsed).filter(([, at]) => typeof at === "number")) as Read) : NONE;
  } catch {
    read = NONE;
  }
  return read;
}

function write(times: Read) {
  read = times;
  try {
    if (Object.keys(times).length > 0) localStorage.setItem(STORAGE_KEY, JSON.stringify(times));
    else localStorage.removeItem(STORAGE_KEY);
  } catch {
    // A store that refuses writes: this page still remembers until it closes.
  }
  for (const listener of listeners) listener();
}

/** Someone closed the line about these wallets. `addedAt`: when the last of them was added, for a clock set back since. */
export function noteKeepFileRead(walletIds: readonly string[], addedAt = 0) {
  if (walletIds.length === 0) return;
  const at = Math.max(Math.floor(Date.now() / 1000), addedAt);
  write({ ...readTimes(), ...Object.fromEntries(walletIds.map((id) => [id, at])) });
}

/** The line of this wallet was closed since it was added. */
export const keepFileWasRead = (read: Read, w: Pick<WalletSummary, "walletId" | "createdAt">): boolean => (read[w.walletId] ?? -1) >= (w.createdAt ?? 0);

/** The wallet was removed: one added again under its id is told of again. */
export function forgetKeepFileRead(walletId: string) {
  const { [walletId]: gone, ...rest } = readTimes();
  if (gone !== undefined) write(rest);
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  const onStorage = (e: StorageEvent) => {
    if (e.key !== null && e.key !== STORAGE_KEY) return;
    read = null;
    listener();
  };
  window.addEventListener("storage", onStorage);
  return () => {
    listeners.delete(listener);
    window.removeEventListener("storage", onStorage);
  };
}

/** When each wallet's line was read, kept current. */
export const useKeepFileRead = (): Read => useSyncExternalStore(subscribe, readTimes, () => NONE);

/** Tests: drop this page's copy. */
export function resetKeepFileCache() {
  read = null;
}
