// Scoped TanStack Query resets for React error-boundary retries.
//
// Queries seeded once at network open or fed solely by engine events have no refetch path back
// (for example the pre-upgrade backup warning and in-flight lock-drain state), so they are never
// dropped on retry. Screen and panel retries also preserve session- and shell-level queries.

import type { Query, QueryClient, QueryKey } from "@tanstack/react-query";
import { keys } from "../api/queries";
import { mnKeys } from "../masternodes/queries";
import type { Route } from "./ui";

/** Open-seeded or event-fed query roots that cannot be fetched back on their own. Never reset on
 * any error-boundary retry (screen, sheet, popover or root). */
export const UNREFETCHABLE_QUERY_ROOTS: ReadonlySet<unknown> = new Set<unknown>([
  keys.network[0],
  keys.upgradeNotice[0],
  keys.lockDrain[0],
  keys.historyGap[0],
]);

/** Session and shell query roots that belong to the outer window rather than an individual screen
 * or panel. Preserved across screen and panel retries. */
export const SESSION_SHELL_QUERY_ROOTS: ReadonlySet<unknown> = new Set<unknown>([
  ...UNREFETCHABLE_QUERY_ROOTS,
  keys.lockStatus[0],
  keys.lastLockReport[0],
  keys.lockReconcile[0],
  keys.wallets[0],
  keys.networkChoice[0],
  keys.restored[0],
  keys.restoreStatus[0],
  keys.restoreAvailable[0],
  keys.sync[0],
  keys.rescanProgress[0],
]);

/** Query roots kept across a full root error-boundary retry: unrefetchable entries plus lock-gate
 * and network-choice state that govern whether the shell or lock screen mounts. */
const ROOT_PRESERVED_QUERY_ROOTS: ReadonlySet<unknown> = new Set<unknown>([
  ...UNREFETCHABLE_QUERY_ROOTS,
  keys.lockStatus[0],
  keys.networkChoice[0],
]);

function matchesPrefix(queryKey: QueryKey, prefix: QueryKey): boolean {
  if (queryKey.length < prefix.length) return false;
  for (let i = 0; i < prefix.length; i += 1) {
    if (!Object.is(queryKey[i], prefix[i])) return false;
  }
  return true;
}

function resetMatching(client: QueryClient, prefixes: readonly QueryKey[], preserved: ReadonlySet<unknown>) {
  if (prefixes.length === 0) return;
  void client.resetQueries({
    predicate: (q: Query) => !preserved.has(q.queryKey[0]) && prefixes.some((prefix) => matchesPrefix(q.queryKey, prefix)),
  });
}

/** Resets fetchable queries on a root retry while keeping open-seeded, event-fed and lock-gate
 * entries (pre-upgrade backup warning, lock-drain progress, lock status, network open). */
export function resetRootQueries(client: QueryClient) {
  void client.resetQueries({
    predicate: (q: Query) => !ROOT_PRESERVED_QUERY_ROOTS.has(q.queryKey[0]),
  });
}

/** Query prefixes owned by `route` (for `walletId` when applicable) for a scoped screen retry. */
export function screenRetryPrefixes(route: Route, walletId: string | null | undefined): QueryKey[] {
  const w = walletId ?? null;
  switch (route) {
    case "home":
      return w
        ? [
            keys.balance(w),
            keys.coinsAll(w),
            keys.historyAll(w),
            keys.droppedNotices(w),
            keys.dexOrders(w),
            keys.giftCardPayments(w),
            keys.contactsAll(w),
            keys.shieldedAll,
            keys.platformAddresses(w),
            keys.platformActivity(w),
            keys.unfinishedTransfers(w),
            keys.pendingPlatformFunds(w),
            keys.coinjoinStatus(w),
            keys.dashpayStatus(w),
            keys.identities(w),
            keys.ratesAll,
          ]
        : [keys.ratesAll];
    case "activity":
      return w
        ? [
            keys.historyAll(w),
            keys.txDetailAll(w),
            keys.droppedNotices(w),
            keys.dexOrders(w),
            keys.giftCardPayments(w),
            keys.shieldedHistory(w),
            keys.shieldedStatus(w),
            keys.platformActivity(w),
            keys.unfinishedTransfers(w),
            keys.pendingPlatformFunds(w),
            keys.contactsAll(w),
            keys.ratesAll,
          ]
        : [keys.ratesAll];
    case "pay":
      return w
        ? [
            keys.balance(w),
            keys.coinsAll(w),
            keys.dexAssets(w),
            keys.feePolicy,
            keys.dust,
            keys.spendUnconfirmedChange,
            keys.paymentAuth,
            keys.contactsAll(w),
            keys.shieldedAll,
            ["shieldedQuote"],
            keys.platformAddresses(w),
            keys.platformMoveQuote(w),
            ["platformFundQuote", w],
            ["platformSendQuote", w],
            keys.pendingPlatformFunds(w),
            keys.unfinishedTransfers(w),
            keys.ratesAll,
          ]
        : [keys.feePolicy, keys.dust, keys.spendUnconfirmedChange, keys.paymentAuth, keys.ratesAll];
    case "receive":
      return w ? [keys.receiveAll(w), keys.shieldedAddress(w), keys.platformReceiveAddress(w), keys.ratesAll] : [keys.ratesAll];
    case "swap":
      return w ? [keys.dexOrders(w), keys.dexAssets(w), keys.balance(w), keys.coinsAll(w), keys.feePolicy, keys.ratesAll] : [keys.feePolicy, keys.ratesAll];
    case "contacts":
      return w
        ? [
            keys.contactsAll(w),
            keys.dashpayStatus(w),
            keys.identities(w),
            keys.costTable(w),
            ["dashpay", "pendingSetup", w],
            ["dashpay", "eligibility", w],
            ["dashpay", "myUserLink", w],
            ["dashpay", "avatar"],
            keys.balance(w),
            keys.ratesAll,
          ]
        : [keys.ratesAll];
    case "notifications":
      return w
        ? [
            ["dashpay", "events", w],
            keys.contactsAll(w),
            ["dashpay", "unread", w],
            ["dashpay", "requests", w],
            keys.dashpayStatus(w),
            keys.identities(w),
          ]
        : [];
    case "joinDashPay":
      return w ? [keys.dashpayAll, keys.balance(w), keys.coinsAll(w), keys.feePolicy, keys.ratesAll] : [keys.dashpayAll, keys.feePolicy, keys.ratesAll];
    case "profile":
      return w ? [keys.dashpayAll, keys.balance(w), keys.ratesAll] : [keys.dashpayAll, keys.ratesAll];
    case "coinJoin":
      return w ? [keys.coinjoinAll, keys.balance(w), keys.coinsAll(w), keys.ratesAll] : [keys.coinjoinAll, keys.ratesAll];
    case "masternodes":
      return w ? [keys.masternodesAll, keys.governanceAll, ["mnPlatform"], keys.balance(w), keys.coinsAll(w), keys.ratesAll] : [keys.masternodesAll, keys.governanceAll, ["mnPlatform"], keys.ratesAll];
    case "explore":
      return w ? [["explore"], ["giftCards"], ["ctxGiftCards"], ["bitrefillGiftCards"], ["cardsrelayGiftCards"], keys.balance(w), keys.ratesAll] : [["explore"], ["giftCards"], ["ctxGiftCards"], ["bitrefillGiftCards"], ["cardsrelayGiftCards"], keys.ratesAll];
    case "marketplace":
      return w ? [["marketplace"], keys.identities(w), keys.balance(w), keys.ratesAll] : [["marketplace"], keys.ratesAll];
    case "walletConnect":
      return w ? [["walletconnect"], keys.dashpayAll, keys.balance(w), keys.ratesAll] : [["walletconnect"], keys.dashpayAll, keys.ratesAll];
    case "tools":
      return [keys.nodeInfo, keys.scanHeightAll, keys.feePolicy, keys.masternodesAll, ...(w ? [keys.coinsAll(w)] : [])];
    case "settings":
      return [keys.backupsAll, keys.dust, keys.spendUnconfirmedChange, keys.paymentAuth, keys.feePolicy, keys.ratesAll, keys.coinjoinSettings, keys.dashpayAll];
  }
}

/** Resets only fetchable queries belonging to `route` (preserving session and shell state). */
export function resetScreenQueries(client: QueryClient, route: Route, walletId: string | null | undefined) {
  resetMatching(client, screenRetryPrefixes(route, walletId), SESSION_SHELL_QUERY_ROOTS);
}

/** Resets fetchable queries backing the transaction / source detail sheet for `walletId` and `txid`. */
export function resetTxDetailQueries(client: QueryClient, walletId: string, txid: string) {
  resetMatching(
    client,
    [
      keys.txDetail(walletId, txid),
      keys.historyAll(walletId),
      keys.droppedNotices(walletId),
      keys.dexOrders(walletId),
      keys.giftCardPayments(walletId),
      keys.contactsAll(walletId),
      keys.dashpayStatus(walletId),
      keys.identities(walletId),
      keys.shieldedHistory(walletId),
      keys.shieldedStatus(walletId),
      keys.platformActivity(walletId),
      keys.platformAddresses(walletId),
    ],
    SESSION_SHELL_QUERY_ROOTS,
  );
}

/** Resets fetchable queries backing the toolbar Notifications popover for `walletId` and `identity`. */
export function resetNotificationsPopoverQueries(client: QueryClient, walletId: string, identity: string) {
  resetMatching(
    client,
    [keys.events(walletId, identity), keys.contactsAll(walletId), keys.unread(walletId, identity), keys.requests(walletId, identity), keys.identities(walletId)],
    SESSION_SHELL_QUERY_ROOTS,
  );
}

/** Resets fetchable queries backing the Masternode Keys sheet for `walletId`. */
export function resetMasternodeKeysQueries(client: QueryClient, walletId: string) {
  resetMatching(
    client,
    [[...keys.masternodesAll, "keychain", walletId], mnKeys.list(walletId), [...mnKeys.detailAll, walletId]],
    SESSION_SHELL_QUERY_ROOTS,
  );
}

/** Resets fetchable queries backing the Sync details sheet. */
export function resetSyncSheetQueries(client: QueryClient) {
  resetMatching(client, [keys.sync, keys.rescanProgress, keys.scanHeightAll, ["dashpay", "syncInfo"]], UNREFETCHABLE_QUERY_ROOTS);
}

/** Resets the App Connect owner lookup query without recreating the active ConnectFlow. */
export function resetAppConnectQueries(client: QueryClient, walletId: string) {
  resetMatching(client, [["app-connect-owner", walletId]], SESSION_SHELL_QUERY_ROOTS);
}
