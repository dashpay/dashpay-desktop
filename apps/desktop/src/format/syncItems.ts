// Every sync the user waits on, as the status bar and Sync progress show them: the Dash network
// (SPV), Platform (the DashPay bring-up and the wallet's Platform-address passes) and Shielded (the
// account's passes). The bar says "Synced" only when none is syncing, unfinished or unread; a sync
// that waits for an unlock, or that a watch-only wallet cannot run, is not one the bar waits on,
// and Sync progress says why. A sync whose status was never read counts as syncing, and one whose
// read failed as unread: neither is Synced.

import type { DashPaySyncStatus, LockStateName, QuorumSource, ShieldedSyncInfo, StartupStatus, SyncStatus } from "../api/generated/types";
import { scanShare, shieldedReceiveGate } from "../shielded/syncing";
import { isSyncing, syncPercent, syncState } from "./sync";
import { t } from "../i18n";

export type SyncItemName = "core" | "platform" | "shielded";

/** `done`; `syncing` (with a percent when known; also a status not read yet); `network`: it waits for
 * the Dash network to sync far enough for it; `incomplete`: it stopped short and
 * tries again later; `unread`: its status could not be read; `unlock`: it waits
 * for an unlock; `unlockFully`: for a full unlock, the wallet being unlocked for mixing only;
 * `watchOnly`: this wallet cannot run it; `offline` and `waiting`: the network's own (not running,
 * not read yet). */
export type SyncItemState = "done" | "syncing" | "network" | "incomplete" | "unread" | "unlock" | "unlockFully" | "watchOnly" | "offline" | "waiting";

export interface SyncItem {
  name: SyncItemName;
  state: SyncItemState;
  percent: number | null;
  /** Left to a pass the session runs by itself, not to the next start. */
  pass?: boolean;
  reason?: string;
  /** Contacts whose accounts are still to be built: the session goes on with them. */
  contacts?: number;
}

const item = (name: SyncItemName, state: SyncItemState, percent: number | null = null): SyncItem => ({ name, state, percent });

export function coreItem(sync: SyncStatus | undefined): SyncItem {
  if (!sync) return item("core", "waiting");
  if (!sync.running) return item("core", sync.checking ? "syncing" : "offline");
  return isSyncing(sync) ? item("core", "syncing") : item("core", "done");
}

/** Platform's and Shielded's answers verify only against the masternode list, which needs the headers
 * (the engine's `masternodes_synced`). The look through the wallet's blocks after it holds neither.
 * With quorum keys from the trusted service (`source`) they wait only for the network to run. */
export function awaitsMasternodes(sync: SyncStatus | undefined, source?: QuorumSource): boolean {
  if (!sync?.running) return true;
  if (source === "trusted") return false;
  return isSyncing(sync) && !(["headers", "masternodes"] as const).every((name) => sync.phases.some((p) => p.phase === name && p.done));
}

/** A Platform or Shielded item that stopped short, or whose pass has not ended, before the network
 * could verify it waits for the network. A reason of its own, and the contacts left to set up, say
 * more. */
export function besideNetwork(sync: SyncStatus | undefined, i: SyncItem | null, source?: QuorumSource): SyncItem | null {
  const short = i?.state === "incomplete" || (i?.state === "syncing" && i.pass === true);
  if (!short || i.reason !== undefined || i.contacts !== undefined || !awaitsMasternodes(sync, source)) return i;
  return item(i.name, "network");
}

/** The bring-up outcomes Platform left unanswered: the engine runs it again by itself, at most ten
 * minutes apart (DASHPAY §3.2). */
export const PLATFORM_UNANSWERED: ReadonlySet<StartupStatus> = new Set(["discoveryFailed", "identityScanIncomplete", "partialNoIdentity"]);

/** The contacts' accounts, which the session goes on building after the bring-up ended (bringup.rs
 * `after_contact_accounts_queued`); `null` when the outcome is about something else. */
function contactsItem(s: DashPaySyncStatus, lock: LockStateName | undefined): SyncItem | null {
  const contacts = s.pendingContactCrypto;
  // A seed that could not be checked in time leaves them queued too, and the next try checks it again.
  if (s.startup !== "partialAccountsPending" && !(s.startup === "seedBindingUnverified" && contacts > 0 && !s.contactsPaused)) return null;
  if (lock === "locked" || lock === "unlockedMixingOnly") {
    // It can also be another wallet's seed, which no unlock settles.
    if (s.startup === "seedBindingUnverified") return null;
    return item("platform", lock === "locked" ? "unlock" : "unlockFully");
  }
  if (contacts > 0) return { ...item("platform", s.contactsPaused ? "incomplete" : "syncing"), contacts };
  return s.contactsPaused ? { ...item("platform", "incomplete"), pass: true } : item("platform", "syncing");
}

/** `null`: Platform is not on this network or this session (`--no-platform`), so not waited on.
 * `failed`: the read failed (`s` is then the last reading, if any). The wallet's address balances
 * are synced once its own Platform-address pass succeeded this session; that pass runs without the
 * full unlock, so its outcome comes before DashPay's wait for one. `lock` tells a wallet unlocked
 * for mixing only from a locked one. */
export function platformItem(s: DashPaySyncStatus | null | undefined, failed = false, lock?: LockStateName): SyncItem | null {
  if (s === null) return null;
  if (s === undefined) return item("platform", failed ? "unread" : "syncing");
  if (!s.platformEnabled) return null;
  if (s.startup === "starting") return item("platform", "syncing");
  if (s.startup === "waitingForNetwork") return item("platform", "network");
  const contacts = contactsItem(s, lock);
  const waits = contacts?.state === "unlock" || contacts?.state === "unlockFully";
  if (contacts && !waits) return contacts;
  if (PLATFORM_UNANSWERED.has(s.startup)) return { ...item("platform", "incomplete"), pass: true };
  // The recovery phrase on this device is not this wallet's: only the next start looks again.
  if (!contacts && s.startup === "seedBindingUnverified") return item("platform", "incomplete");
  if (s.addresses === "pending") return { ...item("platform", "syncing"), pass: true };
  if (s.addresses === "failed") return { ...item("platform", "incomplete"), pass: true };
  // The bar does not wait on an unlock, so it comes after what would hide behind it.
  if (contacts) return contacts;
  if (s.startup === "identityUnsettled") return item("platform", lock === "unlockedMixingOnly" ? "unlockFully" : "unlock");
  return item("platform", "done");
}

/** `null` while Shielded is off. A running pass takes precedence over the last pass's outcome.
 * A local hold shows up even before the account's first successful pass. */
export function shieldedItem(s: ShieldedSyncInfo | null | undefined, failed = false): SyncItem | null {
  if (s === null) return null;
  if (s === undefined) return item("shielded", failed ? "unread" : "syncing");
  if (!s.active) return null;
  if (s.account === "mixingOnly") return item("shielded", "unlockFully");
  const gate = shieldedReceiveGate(s);
  if (gate === "unlock" || gate === "watchOnly") return item("shielded", gate);
  if (s.syncing) return item("shielded", "syncing", scanShare(s.scan));
  if (s.lastPassFailed && s.lastPassFailureReason) {
    return { ...item("shielded", "incomplete"), pass: true, reason: s.lastPassFailureReason };
  }
  if (!s.established) return item("shielded", "syncing");
  return s.lastPassFailed ? { ...item("shielded", "incomplete"), pass: true } : item("shielded", "done");
}

export type BarButton = "offline" | "syncing" | "incomplete" | "synced";

/** What the status bar shows: its state text, the percent beside it (`null`: none), and the sync
 * button's state. The network's own state comes first: while it is not up to date the bar is as it
 * always was. Then the first item still syncing, then the first that did not finish. */
export function barSync(sync: SyncStatus | undefined, items: readonly (SyncItem | null)[]): { text: string; percent: number | null; button: BarButton | null } {
  if (!sync) return { text: syncState(sync), percent: null, button: null };
  if (!sync.running) return { text: syncState(sync), percent: sync.checking?.percent ?? null, button: sync.checking ? "syncing" : "offline" };
  if (isSyncing(sync)) return { text: syncState(sync), percent: syncPercent(sync), button: "syncing" };
  const others = items.filter((i): i is SyncItem => i !== null && i.name !== "core");
  // The network is up to date here: a status that still waits for it is a moment old.
  const syncing = others.find((i) => i.state === "syncing" || i.state === "network");
  if (syncing) return { text: t(syncing.name === "platform" ? "shell.status.syncingPlatform" : "shell.status.syncingShielded"), percent: syncing.percent, button: "syncing" };
  const incomplete = others.find((i) => i.state === "incomplete" || i.state === "unread");
  if (incomplete?.state === "unread") return { text: t(incomplete.name === "platform" ? "shell.status.platformUnread" : "shell.status.shieldedUnread"), percent: null, button: "incomplete" };
  if (incomplete) return { text: t(incomplete.name === "platform" ? "shell.status.platformIncomplete" : "shell.status.shieldedIncomplete"), percent: null, button: "incomplete" };
  return { text: syncState(sync), percent: null, button: "synced" };
}

/** A Sync progress row's text. */
export function itemText(i: SyncItem, percent: (p: number) => string): string {
  switch (i.state) {
    case "done":
      return t("shell.sync.done");
    case "syncing":
      if (i.contacts) return t("shell.sync.items.contacts", { count: i.contacts });
      return i.percent !== null ? t("shell.sync.items.scan", { percent: percent(i.percent) }) : t("shell.sync.items.syncing");
    case "network":
      return t("shell.sync.items.network");
    case "incomplete":
      if (i.contacts) return t("shell.sync.items.contactsPaused", { count: i.contacts });
      return i.reason ?? t(i.name === "platform" && !i.pass ? "shell.sync.items.platformIncomplete" : "shell.sync.items.shieldedIncomplete");
    case "unread":
      return t("shell.sync.items.unread");
    case "unlock":
      return t("shell.sync.items.unlock");
    case "unlockFully":
      return t("shell.sync.items.unlockFully");
    case "watchOnly":
      return t("shell.sync.items.watchOnly");
    case "offline":
      return t("shell.status.notSyncing");
    case "waiting":
      return t("shell.sync.waiting");
  }
}
