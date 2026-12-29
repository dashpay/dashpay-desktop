// Wallets created on this install (issue 2398): a brand-new wallet has no DashPay identity yet, so
// during its first sync it goes straight to "Join DashPay" (both on Home and in the sidebar)
// instead of showing "Looking for your DashPay account…" or a red lookup failure. The mark lasts
// until the wallet has an identity or a registration; any other way a wallet with this id comes
// back (a restore, an import) or goes drops it.

import type { DashPayStatus, SyncStatus } from "../api/generated/types";

const STORAGE_KEY = "dashwallet.created-wallets";

function read(): string[] {
  try {
    const value = typeof localStorage === "undefined" ? null : localStorage.getItem(STORAGE_KEY);
    const parsed: unknown = value ? JSON.parse(value) : [];
    return Array.isArray(parsed) ? parsed.filter((id): id is string => typeof id === "string") : [];
  } catch {
    return [];
  }
}

function write(ids: string[]) {
  try {
    if (ids.length > 0) localStorage.setItem(STORAGE_KEY, JSON.stringify(ids));
    else localStorage.removeItem(STORAGE_KEY);
  } catch {
    // Restricted storage contexts only lose the first-sync shortcut.
  }
}

/** Notes that `walletId` was created fresh on this install (not restored or imported). */
export function noteCreatedWallet(walletId: string) {
  const ids = read();
  if (!ids.includes(walletId)) write([...ids, walletId]);
}

export function forgetCreatedWallet(walletId: string) {
  const ids = read();
  if (ids.includes(walletId)) write(ids.filter((id) => id !== walletId));
}

export function isCreatedWallet(walletId: string): boolean {
  return read().includes(walletId);
}

/** Drops the mark once a status names an identity or a registration: a "no identity yet" read
 * keeps it, so a later snapshot read during the same first sync still shows Join. */
export function settleCreatedWallet(walletId: string | undefined, status: DashPayStatus | undefined) {
  if (walletId && (status?.kind === "ready" || status?.kind === "registering" || status?.kind === "contestPending")) forgetCreatedWallet(walletId);
}

/** For a freshly created wallet, a startup discovery state (anything except an unverified seed
 * binding) reads as `noIdentity` so Home and the sidebar show "Join DashPay" during first sync
 * instead of a lookup spinner or error. Matches the engine (`platform/banner.rs`): the
 * waiting reason stays until sync is affirmatively caught up (`sync?.caughtUp === true`), even
 * when sync is unread or stopped. */
export function effectiveDashPayStatus(
  walletId: string | undefined,
  status: DashPayStatus | undefined,
  sync: Pick<SyncStatus, "caughtUp"> | undefined,
): DashPayStatus | undefined {
  if (!walletId || !status) return status;
  if (status.kind === "startupIncomplete" && status.startup !== "seedBindingUnverified" && isCreatedWallet(walletId)) {
    return { kind: "noIdentity", reason: sync?.caughtUp === true ? null : "waitingForSync" };
  }
  return status;
}
