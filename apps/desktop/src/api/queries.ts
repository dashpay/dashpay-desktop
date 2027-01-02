// Server state lives in TanStack Query. Keys mirror the dw-app commands, so an engine
// signal names exactly the queries to refetch (events.ts).

import { mark } from "../app/startup";
import { effectiveDashPayStatus, settleCreatedWallet } from "../app/createdWallet";
import { createContext, useContext, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { type UseQueryResult, onlineManager, queryOptions, useInfiniteQuery, useQueries, useQuery, useQueryClient, type QueryClient, type QueryKey, hashKey, partialMatchKey } from "@tanstack/react-query";
import type { AppError, PlatformFundQuote, KnownPayee, GiftCardPayment, ShieldedMost, ShieldedSpendKind, SendRouteSource, SendRouteView, FundAmount, RestoreStatus, Balances, ShieldedActivity, ShieldedSpendQuote, ShieldPayee, ShieldedStatus, ShieldedSyncInfo, SyncStatus, Utxo, ShieldQuote, StoreLine, WithdrawAmount, DashPayStatus, HistoryRequest, IdentitySummary, PlatformActivity, LockOutcome, NetworkChoiceView, LockProgress, IncomingTransfer } from "./generated/types";
import { isAppError, type Backend } from "./backend";
import type { GrantPurposeSpec, OutPoint, SyncWait } from "./generated/types";
import { freshLockStatus, lockGeneration, seedLockStatus } from "./lockGate";
import { creditsToDuffs, earlierPaymentsInTime, fundAmount, SHIELDED_CODES } from "./pending";
import { withShieldedMoves } from "../history/shieldedMoves";
import { isRestored } from "./storeOpen";
import { askScanned } from "./walletScanned";
import { feedSync, rawSync, readTicket, useLongCatchUp, useRawSync, useShownSync } from "./syncDisplay";
import { shieldedRead } from "../shielded/arrivals";
import { applyOptimisticShielded, endShieldedRefresh, onOptimisticShieldedChange, shieldedEstimate, type ShieldedEstimate, optimisticShieldedMove, type OptimisticShieldedMove, type ShieldedRequest } from "../shielded/flow";
import { hasPendingMove, isPendingPlatformCredit } from "../platform/move";
import { heroQuietEnds, heroSync, networkProofSince, newHeroWatch, NO_PEERS_MS, noPeersSince, watchHero, type HeroReading, type HeroSync, type HeroWatch, type NetworkEvidence, type PoolReading } from "../format/homeBalance";
import { readUnowned, type UnownedRead } from "../dashpay/ownAddresses";
import { pendingCoreDuffs } from "../format/spendable";
import { reconcileLockReport } from "./lockReport";
import { isChangingUsernameInRequests } from "./username";
import { catchUpArrival, keepsSettled } from "../components/emptyStates";
import { resetUnderway } from "../tools/repair";
import { useServiceAgreed } from "../services/agreed";
import { quoteLessFee } from "../shielded/lessFee";
import { device } from "../app/device";
import { historyFilterCannotMatch } from "../history/filter";

/** A history query without its paging fields. */
export type HistoryFilter = Omit<HistoryRequest, "cursor" | "limit">;

export const BackendContext = createContext<Backend | null>(null);

export function useBackend(): Backend {
  const b = useContext(BackendContext);
  if (!b) throw new Error("BackendContext missing");
  return b;
}

export const keys = {
  network: ["network"] as const,
  /** Home's last Shielded and Platform figures of a wallet (app/lastPools.ts). */
  homePools: (walletId: string) => ["homePools", walletId] as const,
  /** The network's `restored` (storeOpen.ts): seeded by the open, read again while it is `true`. */
  restored: ["restored"] as const,
  /** What RESTORED still waits for, read while it is set and again on each sync. */
  restoreStatus: ["restoreStatus"] as const,
  /** Whether a verified snapshot is there to restore, read by a screen shown instead of the wallet. */
  restoreAvailable: ["restoreAvailable"] as const,
  /** The store upgrade's notice for this session (`OpenedNetwork.notice`): seeded by the open only, `null`
   * once dismissed. */
  upgradeNotice: ["upgradeNotice"] as const,
  lockStatus: ["lockStatus"] as const,
  quickUnlockProvider: ["quickUnlockProvider"] as const,
  /** Each wallet's recovery-phrase backup, as dw-app records it (app/phraseBackup.ts). */
  phraseBackups: ["phraseBackups"] as const,
  lastLockReport: ["lastLockReport"] as const,
  /** Reads `leases`, `dispatchStatus` and `lockStatus` (lockReport.ts). */
  lockReconcile: ["lockReconcile"] as const,
  deviceUnlock: ["deviceUnlock"] as const,
  pinProbe: ["pinProbe"] as const,
  /** A lock's drain in progress, set by the event bridge (no engine query). */
  lockDrain: ["lockDrain"] as const,
  wallets: ["wallets"] as const,
  walletLoadStates: ["wallets", "loadStates"] as const,
  balance: (walletId: string) => ["balance", walletId] as const,
  /** What Dash moved from Shielded for a payment that was not sent (pay/paymentMoves.ts). */
  paymentMoves: (walletId: string) => ["balance", walletId, "payment-moves"] as const,
  // Under "dashpay" like the Platform keys: `platform{domain:"shielded"}` re-reads them all.
  shieldedStatusAll: ["dashpay", "shielded", "status"] as const,
  shieldedStatus: (walletId: string) => [...keys.shieldedStatusAll, walletId] as const,
  shieldedSyncInfo: (walletId: string) => ["dashpay", "shielded", "syncInfo", walletId] as const,
  shieldedAll: ["dashpay", "shielded"] as const,
  shieldedHistoryAll: ["dashpay", "shielded", "history"] as const,
  shieldedHistory: (walletId: string) => ["dashpay", "shielded", "history", walletId] as const,
  shieldedAddress: (walletId: string) => ["dashpay", "shielded", "address", walletId] as const,
  shieldedFundraising: (walletId: string) => ["dashpay", "shielded", "fundraising", walletId] as const,
  shieldedMost: (walletId: string, kind: string) => ["dashpay", "shielded", "most", walletId, kind] as const,
  shieldedMoves: (walletId: string) => ["dashpay", "shielded", "moves", walletId] as const,
  // Not under "dashpay": a look may ask the network, which not every signal must repeat.
  abandonedPaymentsOf: (walletId: string) => ["abandonedPayments", walletId] as const,
  earlierPaymentsOf: (walletId: string) => ["earlierPayments", walletId] as const,
  earlierPayments: (walletId: string, to: string, identity: string | null, dash: string | null, open: string) => ["earlierPayments", walletId, to, identity, dash, open] as const,
  unfinishedTransfers: (walletId: string) => ["dashpay", "unfinished", walletId] as const,
  unfinishedTransfersAll: ["dashpay", "unfinished"] as const,
  shieldedQuote: (walletId: string, request: string, basis: string | null = null) => ["shieldedQuote", walletId, request, basis] as const,
  // Under "dashpay": a `platform{domain:"platformAddresses"}` event is a domain events.ts does not
  // name, which it answers by invalidating everything under that prefix.
  platformAddresses: (walletId: string) => ["dashpay", "platformAddresses", walletId] as const,
  platformActivity: (walletId: string) => ["dashpay", "platformActivity", walletId] as const,
  // Not under "dashpay": a quote is a proven network read, which a signal must not repeat while Confirm is open.
  platformMoveQuote: (walletId: string) => ["platformMoveQuote", walletId] as const,
  platformReceiveAddress: (walletId: string) => ["dashpay", "platformReceiveAddress", walletId] as const,
  platformFundQuote: (walletId: string, amount: FundAmount) => ["platformFundQuote", walletId, amount] as const,
  // Under "dashpay" so the settle invalidation (events.ts) re-reads the unfinished locks.
  pendingPlatformFunds: (walletId: string) => ["dashpay", "pendingPlatformFunds", walletId] as const,
  /** Whether the reads name a move listed just now, asked once for each (`history/arrivals.ts`). */
  newMove: (walletId: string, txid: string) => ["newMove", walletId, txid] as const,
  paymentSync: (walletId: string) => ["paymentSync", walletId] as const,
  // Under "dashpay": a Platform or Shielded event re-reads the routes, whose step 1 they settle.
  sendRoutes: (walletId: string) => ["dashpay", "sendRoutes", walletId] as const,
  sendRoutesAll: ["dashpay", "sendRoutes"] as const,
  // Not under "coins": a quote is a network read, which a coin event must not repeat unless it changes what can pay.
  sendRouteQuote: (walletId: string, source: string, recipient: string, duffs: number, coins: readonly string[] | null = null, funding: string | null = null) =>
    ["sendRouteQuote", walletId, source, recipient, duffs, coins, funding] as const,
  platformSendQuote: (walletId: string, to: string, amount: string) => ["platformSendQuote", walletId, to, amount] as const,
  networkChoice: ["networkChoice"] as const,
  sync: ["sync"] as const,
  rescanProgress: ["rescanProgress"] as const,
  historyGap: ["historyGap"] as const,
  syncWait: ["syncWait"] as const,
  scanHeightAll: ["scanHeight"] as const,
  scanHeight: (walletId: string) => ["scanHeight", walletId] as const,
  historyAll: (walletId: string) => ["history", walletId] as const,
  /** Outside the history's key, whose queries events.ts rewrites as pages of rows; a history
   * change invalidates it by name. */
  droppedNotices: (walletId: string) => ["droppedNotices", walletId] as const,
  history: (walletId: string, filter: HistoryFilter, limit: number) => ["history", walletId, filter, limit] as const,
  /** Every Core asset unlock that pays the wallet, read once: what a payout's name is checked against
   * (history/payoutNames.ts). Outside the history's key, like `droppedNotices`; a history change
   * invalidates it by name, after the lists. */
  payoutUnlocks: (walletId: string) => ["payoutUnlocks", walletId] as const,
  /** The wallet's Core asset locks, which a Shielded add may pair with (history/shieldLocks.ts). */
  shieldLocks: (walletId: string) => ["shieldLocks", walletId] as const,
  txDetailAll: (walletId: string) => ["txDetail", walletId] as const,
  txDetail: (walletId: string, txid: string) => ["txDetail", walletId, txid] as const,
  /** Under the detail's key, so `historyChanged` refreshes the actions with the facts. */
  txDetailExtras: (walletId: string, txid: string) => ["txDetail", walletId, txid, "extras"] as const,
  /** Every receive read of a wallet: a payment uses the current address up. */
  receiveAll: (walletId: string) => ["receive", walletId] as const,
  receiveAddress: (walletId: string) => ["receive", walletId, "address"] as const,
  receiveRequests: (walletId: string) => ["receive", walletId, "requests"] as const,
  receiveUsername: (walletId: string) => ["receive", walletId, "username"] as const,
  usernameInRequests: (walletId: string) => ["receive", walletId, "usernameInRequests"] as const,
  /** The coin control list of a wallet: history and balance changes move coins. */
  coinsAll: (walletId: string) => ["coins", walletId] as const,
  utxos: (walletId: string) => ["coins", walletId, "utxos"] as const,
  feePolicy: ["feePolicy"] as const,
  // Settings (U-04). Automatic backups and the policy share a prefix: a policy change trims them.
  backupsAll: ["backups"] as const,
  automaticBackups: ["backups", "automatic"] as const,
  backups: ["backups", "all"] as const,
  automaticBackupFailures: ["backups", "failures"] as const,
  backupPolicy: ["backups", "policy"] as const,
  backupDirectory: ["backups", "directory"] as const,
  dust: ["dust"] as const,
  spendUnconfirmedChange: ["spendUnconfirmedChange"] as const,
  nodeInfo: ["nodeInfo"] as const,
  paymentAuth: ["paymentAuth"] as const,
  /** Every CoinJoin read (U-06): a settings write re-reads them all. */
  coinjoinAll: ["coinjoin"] as const,
  coinjoinStatus: (walletId: string) => ["coinjoin", "status", walletId] as const,
  coinjoinSettings: ["coinjoin", "settings"] as const,
  /** Whether another wallet mixes (the target is shared): re-read on every CoinJoin event. */
  coinjoinOthersMixing: ["coinjoin", "othersMixing"] as const,
  /** Every governance read (the `governance_*` commands, BL-232): a `governance` event makes them all stale. */
  governanceAll: ["governance"] as const,
  /** Every engine-local masternode read (the `mn_*` commands, MG-10 §3.1): a `masternodes` event makes them all stale. */
  masternodesAll: ["masternodes"] as const,
  /** Prices (MP-01): `ratesStatus` and `ratesCurrencies`; a `rates` event makes them stale. */
  ratesAll: ["rates"] as const,
  ratesStatus: ["rates", "status"] as const,
  ratesCurrencies: ["rates", "currencies"] as const,
  /** Every DashPay read below: a `platform` or `dashPayNews` signal makes them all stale. */
  dashpayAll: ["dashpay"] as const,
  /** What another user publishes, which Send pays. */
  tipAddresses: (walletId: string, identity: string, username: string | null) => ["dashpay", "tipAddresses", walletId, identity, username] as const,
  unownedAddresses: (walletId: string, identities: string) => ["dashpay", "unownedAddresses", walletId, identities] as const,
  // Not under "dashpay": Public payment addresses waits on these proven reads, which a signal must not restart
  // while its sheet is open. A signal makes a failed one again (events.ts).
  ownTipsAll: ["ownTips"] as const,
  ownTipAddresses: (walletId: string, identity: string) => ["ownTips", "published", walletId, identity] as const,
  ownShieldedTipAddress: (walletId: string, identity: string) => ["ownTips", "shielded", walletId, identity] as const,
  protocolCompatibility: ["dashpay", "protocolCompatibility"] as const,
  /** Every wallet's DashPay status: sync moves `noIdentity`'s `waitingForSync` (BL-153 D9). */
  dashpayStatusAll: ["dashpay", "status"] as const,
  dashpayStatus: (walletId: string) => ["dashpay", "status", walletId] as const,
  identities: (walletId: string) => ["dashpay", "identities", walletId] as const,
  unread: (walletId: string, identity: string) => ["dashpay", "unread", walletId, identity] as const,
  requests: (walletId: string, identity: string) => ["dashpay", "requests", walletId, identity] as const,
  /** Persisted Dash DEX swap orders for a wallet; incoming DASH reconciles active Buy orders. */
  dexOrders: (walletId: string) => ["dex", walletId, "orders"] as const,
  /** The wallet's payments that bought a gift card, from its own orders: no seller is contacted. */
  giftCardPaymentsAll: ["giftCardPayments"] as const,
  giftCardPayments: (walletId: string) => ["giftCardPayments", walletId] as const,
  /** Supported Dash DEX catalog assets and live USD spot prices. */
  dexAssets: (walletId: string) => ["dex", walletId, "assets"] as const,
  sellEstimate: (walletId: string, assetId: string | undefined, amount: string | null, address: string | null, exactOutput: boolean) =>
    ["dex", walletId, "sell-dry", assetId, amount, address, exactOutput] as const,
  /** Every Contacts list of a wallet (DP2-07): a mined payment moves `lastActivityAt` too. */
  contactsAll: (walletId: string) => ["dashpay", "contacts", walletId] as const,
  /** The credit costs (DP2-09 D10): slow to change, read again with every DashPay signal. */
  costTable: (walletId: string) => ["dashpay", "costTable", walletId] as const,
  /** An identity's event feed (DP2-09 D11). */
  events: (walletId: string, identity: string) => ["dashpay", "events", walletId, identity] as const,
};

/** The network choice as read at boot: `data` is `null` when dw-app has no such command. */
export type ChoiceRead = { status: "pending" | "error" | "success"; data?: NetworkChoiceView | null };

/** A first run before Welcome's choice (issue 1867): no choice saved, no flag pinning the launch network
 * and no network's data from an earlier start. Nothing is opened, so nothing syncs. */
export const isFirstRun = (choice: ChoiceRead): boolean => choice.status === "success" && choice.data?.firstRun === true;

/** Whether the launch network may be opened: once the choice is read, unless this is a first run. A
 * choice that could not be read opens it as before. */
export const networkOpenAllowed = (choice: ChoiceRead): boolean => choice.status !== "pending" && !isFirstRun(choice);

/** Opens the network; its lock status seeds `lockStatus`, so the shell never renders
 * one frame unlocked before the lock state is known. Resolves to the lock status. */
export function useOpenNetwork(enabled = true) {
  const b = useBackend();
  const client = useQueryClient();
  return useQuery({
    queryKey: keys.network,
    enabled,
    queryFn: async () => {
      const since = lockGeneration();
      const { network, lock, notice } = await b.openNetwork();
      mark("network");
      seedLockStatus(client, lock, since);
      seedRestored(client, network);
      seedUpgradeNotice(client, notice);
      return lock;
    },
  });
}

/** Seeds `restored` from the opened network, only when it says: a value not known yet leaves it unread. */
export function seedRestored(client: QueryClient, network: unknown) {
  const restored = isRestored(network);
  if (restored !== undefined) client.setQueryData<boolean | null>(keys.restored, restored);
}

/** `restored` read from `activeNetwork`. Its data is `undefined` while it is not known: before an answer, when
 * the read failed, or when the network has no `restored` (the cache holds `null` then, as a query can't
 * resolve to `undefined`). */
export const restoredQuery = (b: Backend) =>
  queryOptions({
    queryKey: keys.restored,
    queryFn: async (): Promise<boolean | null> => isRestored(await b.activeNetwork()) ?? null,
    select: (restored: boolean | null): boolean | undefined => restored ?? undefined,
  });

/** Whether the network's wallet data was restored and RESTORED is still set: the banner shows while it is.
 * `undefined` is not known yet. */
export function useRestored() {
  return useQuery(restoredQuery(useBackend()));
}

/** Seeds the store upgrade's notice from the open. It is kept until dismissed: through a lock
 * (`keptWhileLocked`) and with no screen showing it (no garbage collection). */
export function seedUpgradeNotice(client: QueryClient, notice: StoreLine | null | undefined) {
  client.setQueryDefaults(keys.upgradeNotice, { gcTime: Infinity });
  client.setQueryData<StoreLine | null>(keys.upgradeNotice, notice ?? null);
}

/** The store upgrade's notice (Q107 107-1): the line `openNetwork` gave for a session whose open upgraded
 * the wallet data without a before-upgrade copy it can restore, until dismissed. Never fetched on its own,
 * so nothing but the open sets it. */
export function useUpgradeNotice() {
  return useQuery<StoreLine | null>({ queryKey: keys.upgradeNotice, queryFn: () => null, enabled: false });
}

/** Dismisses the notice for this page; nothing on disk changes. */
export function useDismissUpgradeNotice() {
  const client = useQueryClient();
  return () => client.setQueryData<StoreLine | null>(keys.upgradeNotice, null);
}

/** What RESTORED still waits for (`restore_status`): `null` with nothing held. The panel reads it once
 * `restored` is known; the shell reads it whenever the wallet is unlocked. */
export function useRestoreStatus(enabled: boolean) {
  const b = useBackend();
  return useQuery({ queryKey: keys.restoreStatus, queryFn: () => b.restoreStatus(), enabled });
}

/** The cached `restore_status`'s `platformOff`: this session runs without Dash Platform. The shell reads
 * it while the wallet is unlocked (App.tsx). */
export function cachedPlatformOff(client: QueryClient): boolean {
  return client.getQueryData<RestoreStatus | null>(keys.restoreStatus)?.platformOff === true;
}

/** Whether "Restore earlier data" may show: `false` too when dw-app has no `restore_available`. */
export function useRestoreAvailable(enabled: boolean) {
  const b = useBackend();
  return useQuery({ queryKey: keys.restoreAvailable, queryFn: async () => (await b.restoreAvailable()) === true, enabled, retry: false });
}

export function useLockStatus(enabled = true) {
  const b = useBackend();
  return useQuery({ queryKey: keys.lockStatus, queryFn: () => freshLockStatus(() => b.lockStatus()), enabled });
}

export function useWallets(enabled = true) {
  const b = useBackend();
  return useQuery({ queryKey: keys.wallets, queryFn: () => b.listWallets(), enabled });
}

/** The wallet's keys are not on this device: a watch-only wallet, or one whose vault gave way to another (a
 * restore of another wallet, a start over). What its keys sealed or must sign waits for them. A Trezor signs. */
export function useKeyless(walletId: string): boolean {
  return useWallets(false).data?.some((w) => w.walletId === walletId && w.watchOnly && !w.trezor) === true;
}

/** `null` while the wallet is catching up, for a reading that must not count a partial balance. */
export const settledBalance = (balances: Balances | null): Balances | null => (balances?.catchingUp ? null : balances);

/** Per query client: the reads `readOnceMore` watches, how many times events made each stale, how many began,
 * whether the next one only replaces an answer that an event overtook, and whether such a one failed (`kept`). */
const watchedReads = new WeakMap<QueryClient, Map<string, { queryKey: QueryKey; stale: number; begun: number; replaces: boolean; kept: boolean }>>();

/** An event made every query under `queryKey` stale, or every query there is (api/events.ts). */
export function readsStale(client: QueryClient, queryKey: QueryKey = []) {
  for (const reads of watchedReads.get(client)?.values() ?? []) if (partialMatchKey(reads.queryKey, queryKey)) reads.stale++;
}

/** The query's answer is one that an event overtook, though the query says nothing of it: the read that is to replace
 * it is still to come, or failed. */
const overtakenAnswerStands = (client: QueryClient, queryKey: QueryKey): boolean => {
  const reads = watchedReads.get(client)?.get(hashKey(queryKey));
  return !!reads && (reads.replaces || reads.kept);
};

/** How soon a read that was to replace an overtaken answer, and failed, is tried once more. */
export const OVERTAKEN_RETRY_MS = 5_000;

/** An invalidation does not restart a first read, nor any read while nothing shows the query: TanStack keeps
 * the read already out and takes its answer for current. The newest read, if an event overtook it, is made
 * again once it lands. Its answer stands until then; with `keeps`, also when the new read fails the first time. */
function readOnceMore<T>({ client, queryKey }: { client: QueryClient; queryKey: QueryKey }, answer: () => Promise<T>, keeps = true): Promise<T> {
  const watched = watchedReads.get(client) ?? new Map();
  watchedReads.set(client, watched);
  const hash = hashKey(queryKey);
  const reads = watched.get(hash) ?? { queryKey, stale: 0, begun: 0, replaces: false, kept: false };
  watched.set(hash, reads);
  const { stale } = reads;
  const read = ++reads.begun;
  const newest = () => reads.begun === read;
  const readAgain = (afterMs: number) =>
    void setTimeout(() => {
      if (newest()) void client.invalidateQueries({ queryKey, exact: true });
    }, afterMs);
  const landing = answer();
  landing.then(
    () => {
      if (!newest()) return;
      reads.kept = false;
      reads.replaces = reads.stale !== stale;
      if (reads.replaces) readAgain(0);
    },
    () => undefined,
  );
  // Only then wrapped: a promise more would let another query's answer land before this one's.
  if (!keeps || !reads.replaces) return landing;
  return landing.catch((error) => {
    const last = client.getQueryData<T>(queryKey);
    if (last === undefined || !newest()) throw error;
    reads.replaces = false;
    reads.kept = true;
    readAgain(OVERTAKEN_RETRY_MS);
    return last;
  });
}

export function useBalance(walletId: string) {
  const b = useBackend();
  return useQuery({ queryKey: keys.balance(walletId), queryFn: (read) => readOnceMore(read, () => b.balance(walletId)) });
}

export function usePlainSpendable(walletId: string) {
  const b = useBackend();
  return useQuery({ queryKey: [...keys.coinsAll(walletId), "plainSpendable"], queryFn: () => b.maxSpendable(walletId, { kind: "any" }, { kind: "perKb", duffsPerKb: 1000 }) });
}

export function useIsTrezor(walletId: string) {
  return useWallets(false).data?.some((w) => w.walletId === walletId && w.trezor) === true;
}

// Pairing can reuse a loaded xpub wallet. Keep its old reads and errors out of the paired view.
function useSoftwareWalletRead(walletId: string, queryKey: readonly string[], enabled = true) {
  return useIsTrezor(walletId)
    ? { queryKey: [...queryKey, "trezor"], enabled: false, placeholderData: null }
    : { queryKey, enabled };
}

/** The wallet's Platform addresses; `null` while dw-app has no such command (api/pending.ts). */
export function usePlatformAddresses(walletId: string) {
  const b = useBackend();
  return useQuery({ ...useSoftwareWalletRead(walletId, keys.platformAddresses(walletId)), queryFn: () => b.platformAddresses(walletId), retry: false });
}

export const PENDING_MOVE_REFETCH_MS = 30_000;

/** One entry per source record: the engine may list a record twice while its reads overlap. */
export function uniqueIncoming(list: IncomingTransfer[]): IncomingTransfer[] {
  const seen = new Set<string>();
  return list.filter((t) => !seen.has(t.id) && (seen.add(t.id), true));
}

/** Money on its way between the wallet's own balances (`incoming_transfers`), one entry per source record id.
 * Under the balance's key: whatever refreshes the Dash balance refreshes it, a new Shielded or Platform reading
 * reads it again, and it is read again while any is on its way. */
export function useIncomingTransfers(walletId: string) {
  const b = useBackend();
  const client = useQueryClient();
  // The engine's four routes are read apart from the balances: a new reading of any balance reads them again.
  useEffect(() => {
    // The Dash balance's own key family already covers it.
    const balances = [keys.shieldedStatus(walletId), keys.platformAddresses(walletId)].map((k) => hashKey(k));
    return client.getQueryCache().subscribe((e) => {
      if (e.type === "updated" && e.action.type === "success" && balances.includes(e.query.queryHash))
        void client.invalidateQueries({ queryKey: [...keys.balance(walletId), "incoming"], exact: true });
    });
  }, [client, walletId]);
  return useQuery({
    queryKey: [...keys.balance(walletId), "incoming"] as const,
    queryFn: async () => uniqueIncoming(await b.incomingTransfers(walletId)),
    refetchInterval: (q) => ((q.state.data?.length ?? 0) > 0 ? PENDING_MOVE_REFETCH_MS : false),
    retry: false,
  });
}

/** How soon Platform activity is read again: while a move or send is pending or may still land (it settles in the engine within minutes). */
// Refresh while an outgoing operation can still execute or an incoming credit is awaiting proof.
export const platformActivityRefetchMs = (data: readonly PlatformActivity[] | null | undefined): number | false =>
  hasPendingMove(data) || data?.some(isPendingPlatformCredit) ? PENDING_MOVE_REFETCH_MS : false;

/** The Platform-address activity rows, newest first; `null` while dw-app has no such command. */
export function usePlatformActivity(walletId: string, enabled = true) {
  const b = useBackend();
  const client = useQueryClient();
  const q = useQuery({
    ...useSoftwareWalletRead(walletId, keys.platformActivity(walletId), enabled),
    queryFn: () => b.platformActivity(walletId),
    retry: false,
    refetchInterval: (query) => platformActivityRefetchMs(query.state.data),
  });
  // A timed 30s background poll while a Platform move is pending does not invalidate the query:
  // mark it so an empty filtered Activity list doesn't flash "Loading transactions".
  const state = client.getQueryState(keys.platformActivity(walletId));
  const backgroundPoll = q.isFetching && !q.isPending && !q.isError && state?.isInvalidated !== true && platformActivityRefetchMs(q.data) !== false;
  return { ...q, backgroundPoll };
}

/** What "Move to Dash wallet" would take and pay out, read while its sheet asks to confirm. */
export function usePlatformMoveQuote(walletId: string, enabled: boolean) {
  const b = useBackend();
  return useQuery({
    queryKey: keys.platformMoveQuote(walletId),
    queryFn: () => b.platformMoveToCoreQuote(walletId, { kind: "all" }),
    enabled,
    retry: false,
    gcTime: 0,
  });
}

let returns = 0;
const returnListeners = new Set<() => void>();
const onReturn = (f: () => void) => (returnListeners.add(f), () => void returnListeners.delete(f));

/** How often the user came back from another app: what a flow keeps of its own is read again with each. */
export const useReturns = (): number => useSyncExternalStore(onReturn, () => returns, () => 0);

/** What stands for the wallet's money as it was: read again once the user is back from another app, where time has passed
 * and another device may have paid. A read under way goes on. */
export function readMoneyAgain(client: QueryClient) {
  returns++;
  for (const f of returnListeners) f();
  const roots: ReadonlySet<unknown> = new Set(["balance", "coins", "shieldedQuote", "platformFundQuote", "platformMoveQuote"]);
  const pools = [keys.shieldedStatusAll, ["dashpay", "platformAddresses"]] as const;
  void client.invalidateQueries({ predicate: ({ queryKey }) => roots.has(queryKey[0]) || pools.some((pool) => partialMatchKey(queryKey, pool)) });
}

/** The wallet's Platform receive address, read while Receive's "Receive on Platform" card is open.
 * Under "dashpay": a Platform sync event reads it again (it changes once the address is funded). */
export function usePlatformReceiveAddress(walletId: string, enabled: boolean) {
  const b = useBackend();
  return useQuery({ queryKey: keys.platformReceiveAddress(walletId), queryFn: () => b.platformReceiveAddress(walletId), enabled, retry: false });
}

/** What sending `amount` to the Platform address `to` takes; `null` amount: no quote yet. */
export function usePlatformSendQuote(walletId: string, to: string, amount: WithdrawAmount | null, recipientRevision: string) {
  const b = useBackend();
  return useQuery({
    queryKey: [...keys.platformSendQuote(walletId, to, amount === null ? "" : amount.kind === "credits" ? amount.credits : "all"), recipientRevision],
    queryFn: () => b.platformSendQuote(walletId, to, amount!, null),
    enabled: amount !== null && to !== "",
    retry: false,
    gcTime: 0,
  });
}

/** What "Add from Dash wallet" of `amount` costs and adds; `null`: no quote yet. */
export function usePlatformFundQuote(walletId: string, amount: FundAmount | null, runs = false) {
  const b = useBackend();
  // An answer is of the coins it was asked for: once what can be moved of them has changed it is asked again, unless the
  // add `runs`.
  const coins = useUtxos(walletId, amount !== null).data;
  const of = useRef<number | null>(null);
  if (!runs) of.current = assetLockBalance(coins) ?? null;
  const asked = keys.platformFundQuote(walletId, amount ?? { kind: "duffs", duffs: 0 });
  const key = of.current === null ? asked : [...asked, of.current];
  return useQuery({
    queryKey: key,
    placeholderData: (last: PlatformFundQuote | undefined, was) => (was && hashKey(was.queryKey.slice(0, asked.length)) === hashKey(asked) ? last : undefined),
    queryFn: () => b.platformFundQuote(walletId, amount!),
    enabled: amount !== null,
    retry: false,
    gcTime: 0,
  });
}

/** The locks "Add from Dash wallet" made that are not applied yet; `null` while dw-app has no such command. */
export function usePendingPlatformFunds(walletId: string, enabled = true) {
  const b = useBackend();
  return useQuery({ ...useSoftwareWalletRead(walletId, keys.pendingPlatformFunds(walletId), enabled), queryFn: () => b.pendingPlatformFunds(walletId), retry: false });
}

const PENDING_POLL_MS = 15_000;

/** Reads the wallet's transfers to Shielded and Platform again while one is on its way (`waiting`): its lock's
 * proof lands with no event that does. */
export function useReadWhileMoving(walletId: string, waiting: boolean) {
  const client = useQueryClient();
  useEffect(() => {
    if (!waiting) return;
    const id = setInterval(() => {
      void client.invalidateQueries({ queryKey: keys.shieldedStatus(walletId) });
      void client.invalidateQueries({ queryKey: keys.pendingPlatformFunds(walletId) });
    }, PENDING_POLL_MS);
    return () => clearInterval(id);
  }, [client, walletId, waiting]);
}

/** The refusals of a payment for an earlier step: one that is not settled, and one whose Dash is locked and waits to be
 * finished, which the first can turn into. */
const EARLIER_STEP: readonly string[] = [SHIELDED_CODES.earlierStep, SHIELDED_CODES.shieldPending];
/** The answers of a payment's quote that an ended earlier step can leave. Any other (the network, the sync) says
 * nothing of that step. */
const STEP_ENDED: readonly string[] = [SHIELDED_CODES.fundingInsufficient, SHIELDED_CODES.coinsLocked, SHIELDED_CODES.belowMinimum, SHIELDED_CODES.tooManyInputs];
const forEarlierStep = (e: unknown): e is AppError => isAppError(e) && EARLIER_STEP.includes(e.code);

/** While `refused` is a payment's from the Dash wallet to a Shielded address, refused for an earlier step: quotes `pay`
 * again and again, and tells `changed` each time the quote answers otherwise, with its refusal (`now`: another step, that
 * step's new state, or, `ended`, the coins it left), or `null` where the payment can go. No event says that a step was
 * settled. */
export function useEarlierStep(walletId: string, pay: { recipient: string | null; duffs: number | null; coins: OutPoint[] | null }, refused: unknown, changed: (now: AppError | null, ended: boolean) => void) {
  const b = useBackend();
  const { recipient, duffs, coins } = pay;
  const said = forEarlierStep(refused) && recipient !== null && duffs !== null ? JSON.stringify([refused.code, refused.data]) : null;
  const { data, dataUpdatedAt } = useQuery({
    queryKey: ["earlierStep", walletId, recipient, duffs, coins, said],
    queryFn: () => b.shieldPaymentQuote(walletId, recipient!, duffs!, coins).then(
      () => ({ changed: true, now: null }),
      (e: unknown) => {
        if (forEarlierStep(e)) return { changed: JSON.stringify([e.code, e.data]) !== said, now: e };
        return isAppError(e) && STEP_ENDED.includes(e.code) ? { changed: true, now: e } : { changed: false, now: null };
      },
    ),
    enabled: said !== null,
    // Also past a change that was told: the payment can be refused for the same step again.
    refetchInterval: SEND_ROUTE_POLL_MS,
    retry: false,
    gcTime: 0,
  });
  const answer = said !== null && data?.changed ? data : null;
  const tell = useRef(changed);
  useEffect(() => {
    tell.current = changed;
  });
  useEffect(() => {
    if (answer) tell.current(answer.now, !forEarlierStep(answer.now));
  }, [answer, dataUpdatedAt]);
}

/** A two-step payment's quote for `duffs` to `recipient` from `source`; `null` arguments: none yet.
 * `coins`: the Dash wallet pays from these coins alone (coin control), `null` from any. Its quote is asked
 * for again when a coin it goes by comes, goes or changes its state, not with each confirmation. `hold`: not now, a review shows its own copy.
 * `lessFee`: from a balance other than the Dash wallet, `duffs` is what leaves it in all, the fee out of what is paid. */
export function useSendRouteQuote(walletId: string, source: SendRouteSource | "core" | null, recipient: string | null, duffs: number | null, coins: readonly OutPoint[] | null, hold: boolean, lessFee = false) {
  const b = useBackend();
  const chosen = source === "core" && coins ? [...coins] : null;
  const utxos = useUtxos(walletId, source === "core");
  const funding = useMemo(() => {
    if (source !== "core" || !utxos.data) return null;
    const key = (o: OutPoint) => `${o.txid}:${o.vout}`;
    const among = coins && new Set(coins.map(key));
    // From any coins one that is held refuses the payment, and each one counts in the fee.
    const state = (u: Utxo) => (u.assetLockSpendable ? "pays" : (u.userLocked || u.reserved) && u.excluded === null ? "held" : "waits");
    return utxos.data.filter((u) => (among ? among.has(key(u.outpoint)) : !u.coinjoinAccount)).map((u) => `${key(u.outpoint)} ${state(u)}`).join();
  }, [source, coins, utxos.data]);
  const client = useQueryClient();
  const quoted = useQuery({
    queryKey: [...keys.sendRouteQuote(walletId, source ?? "", recipient ?? "", duffs ?? 0, chosen?.map((o) => `${o.txid}:${o.vout}`).sort() ?? null, funding), lessFee],
    queryFn: async () => {
      if (source !== "core") {
        const quoted = (amount: number) => b.sendRouteQuote(walletId, source!, recipient!, amount);
        return lessFee ? quoteLessFee(duffs!, quoted, (q) => BigInt(q.step1Credits)) : quoted(duffs!);
      }
      const quote = await b.shieldPaymentQuote(walletId, recipient!, duffs!, chosen);
      if (!quote.paymentPlan) throw new Error("missing Shielded payment plan");
      return { source, recipient: recipient!, amountDuffs: duffs!, totalDuffs: quote.totalDuffs, paymentPlan: quote.paymentPlan, grant: quote.grant, coins: chosen } as const;
    },
    enabled: !hold && source !== null && recipient !== null && duffs !== null && duffs > 0 && (source !== "core" || !utxos.isPending),
    retry: false,
    gcTime: 0,
  });
  useEarlierStep(walletId, { recipient, duffs, coins: chosen }, hold || source !== "core" ? null : quoted.error, () => void client.invalidateQueries({ queryKey: ["sendRouteQuote", walletId] }));
  return quoted;
}

/** How often the two-step payments are read again while one waits for step 1's funds: their arrival
 * in the Dash wallet comes with a balance event, this is the backstop. */
export const SEND_ROUTE_POLL_MS = 15_000;

/** How often the sheet that sent a payment reads it while the user watches it go. The payment's
 * own transactions announce themselves (`historyChanged`); this covers what sends no event. */
export const SEND_ROUTE_WATCH_MS = 3_000;

/** The wallet's two-step payments. `watchMs`: read this often instead, while a sheet shows one on its way. */
export function useSendRoutes(walletId: string, watchMs?: number) {
  const b = useBackend();
  const { queryKey, enabled } = useSoftwareWalletRead(walletId, keys.sendRoutes(walletId));
  return useQuery({
    queryKey,
    enabled,
    // Send says when it could not read what is open, so a failure is never kept from it.
    queryFn: (read) => readOnceMore(read, () => b.sendRoutes(walletId), false),
    retry: false,
    // Moving, or open with step 2 armed: the engine's automatic step 2 sends no event of its own.
    // One that failed is read again: what is open is unknown until then.
    refetchInterval: (q) => watchMs ?? (q.state.status === "error" || q.state.data?.some((r) => r.state.kind === "moving" || (r.state.kind === "ready" && r.auto.kind === "armed")) ? SEND_ROUTE_POLL_MS : false),
  });
}

/** The wallet's two-step payments read now (`refetch` of `useSendRoutes`), once more if an event overtook the first
 * read there was; `null` when that gave no current answer. */
export async function sendRoutesNow(client: QueryClient, walletId: string, refetch: ReturnType<typeof useSendRoutes>["refetch"]): Promise<SendRouteView[] | null> {
  const overtaken = () => overtakenAnswerStands(client, keys.sendRoutes(walletId));
  let read = await refetch();
  if (read.status === "success" && overtaken()) read = await refetch();
  return read.status === "success" && !overtaken() ? read.data : null;
}

/** How often a view that waits for the sync asks whether a payment can start. */
export const PAYMENT_SYNC_POLL_MS = 1_000;

/** Whether a payment of `walletId` that waits for Dash on its way can start, read while `active`: its changes come with
 * no event. */
export function usePaymentSync(walletId: string, active: boolean) {
  const b = useBackend();
  return useQuery({
    queryKey: keys.paymentSync(walletId),
    enabled: active && b.paymentSync !== undefined,
    queryFn: () => b.paymentSync!(walletId),
    retry: false,
    staleTime: 0,
    gcTime: 0,
    refetchInterval: PAYMENT_SYNC_POLL_MS,
  });
}

/** How often a view that shows Shielded's sync re-reads the status while a pass runs or the account
 * is not established: the scan's progress comes with no event. */
export const SHIELDED_SCAN_POLL_MS = 5_000;

/** While a first bind is held back by a pass: each read tries the bind and waits on the pass, so
 * the status bar reads it less often. */
export const SHIELDED_BIND_POLL_MS = 15_000;

/** While a pass runs, or the account is not established and nothing but time holds it (not an
 * unlock, not a watch-only wallet). */
export function shieldedStatusRefetchMs(status: ShieldedStatus | null | undefined): number | false {
  if (status?.active && status.account === "binding") return SHIELDED_BIND_POLL_MS;
  return status?.syncing || (status?.active && !status.ready && (status.account === null || status.account === "bound")) ? SHIELDED_SCAN_POLL_MS : false;
}

/** The shielded account's status; `null` while dw-app has no such command (api/pending.ts).
 * `pollWhileSyncing`: re-read it every `SHIELDED_SCAN_POLL_MS` while it syncs (not while the window
 * is hidden: TanStack pauses interval reads in the background). */
export function useShieldedStatus(walletId: string, pollWhileSyncing = false, enabled = true) {
  const b = useBackend();
  return useQuery({
    ...useSoftwareWalletRead(walletId, keys.shieldedStatus(walletId), enabled),
    queryFn: (read) => readOnceMore(read, () => takenRead(`status:${walletId}`, () => b.shieldedStatus(walletId))),
    retry: false,
    refetchInterval: pollWhileSyncing ? (q) => (q.state.status === "error" ? SHIELDED_SCAN_POLL_MS : shieldedStatusRefetchMs(q.state.data)) : false,
  });
}

/** The wallet's open payments, as what is known of an earlier one hangs on them. */
export const openPayments = (status: ShieldedStatus | null | undefined): string =>
  (status?.pendingShields ?? []).map((p) => `${p.txid}:${p.used}:${p.consumptionUnknown}:${p.said?.at}:${p.said?.arrived}`).join();

/** The Dash wallet's earlier payments to the person at `to`, or to `payee` alone, that stand between them and a new
 * one; none while both are `null`. Looked at again when one of the wallet's open payments comes, goes or changes.
 * Only an answer says that there is none (`isAnswered`). */
export function useEarlierPayments(walletId: string, to: string | null, payee: ShieldPayee | null) {
  const b = useBackend();
  const someone = to !== null || payee !== null;
  const status = useShieldedStatus(walletId, false, someone);
  const key = keys.earlierPayments(walletId, to ?? "", payee?.identity ?? null, payee?.dash ?? null, status.data !== undefined && status.isError ? "unread" : `${openPayments(status.data)};${openSends(status.data)}`);
  return useQuery({
    queryKey: key,
    // What the same person's look said before, while the next one runs.
    placeholderData: (last, of) => (of && key.slice(0, -1).every((part, i) => part === of.queryKey[i]) ? last : undefined),
    queryFn: () => earlierPaymentsInTime(b, walletId, to, payee),
    // It waits for no status: the engine answers from its own records.
    enabled: someone && status.data !== null,
    retry: false,
    gcTime: 0,
    staleTime: 0,
  });
}

/** The payments from the wallet's Shielded balance that are open: one that comes or settles has the look made again. */
const openSends = (status: ShieldedStatus | null | undefined): string =>
  status ? [...new Set([...status.unresolvedSpends, ...status.heldSpends, ...status.unrecordedSpends].map((s) => s.activityId))].sort().join() : "";

/** The abandoned payments, and the open ones from the Shielded balance, that stand between the user and a new one to the
 * Dash addresses `to`, or to `payee`. */
export function useAbandonedPayments(walletId: string, to: readonly string[], payee: KnownPayee | null) {
  const b = useBackend();
  const enabled = to.length > 0 || payee !== null;
  const status = useShieldedStatus(walletId, false, enabled);
  const key = [...keys.abandonedPaymentsOf(walletId), to, payee, openSends(status.data)] as const;
  return useQuery({
    queryKey: key,
    // What the same look said before, while the next one runs. It waits for no status either (`useEarlierPayments`).
    placeholderData: (last, of) => (of && JSON.stringify(key.slice(0, -1)) === JSON.stringify(of.queryKey.slice(0, -1)) ? last : undefined),
    queryFn: () => b.abandonedPayments(walletId, [...to], payee),
    enabled,
    retry: false,
    gcTime: 0,
    staleTime: 0,
  });
}

/** Whether what `read` holds is its last look's answer: not once that failed, nor while one runs, also again. */
export const isAnswered = (read: Pick<UseQueryResult, "isSuccess" | "isFetching" | "isPlaceholderData">): boolean =>
  read.isSuccess && !read.isFetching && !read.isPlaceholderData;

/** The latest Shielded sync read of each kind and wallet, with when it was taken (ms): a read answered
 * after a move may have been taken before it. Kept beside the query data, which TanStack shares. */
export type SyncReadAt = { takenAt: number; syncing: boolean; lastPassFailed: boolean };
const syncReads = new Map<string, SyncReadAt>();
const syncReadListeners = new Set<() => void>();
const onSyncRead = (f: () => void) => (syncReadListeners.add(f), () => void syncReadListeners.delete(f));

export async function takenRead<T extends { syncing: boolean; lastPassFailed: boolean } | null>(key: string, read: () => Promise<T>): Promise<T> {
  const takenAt = Date.now();
  const value = await read();
  const prev = syncReads.get(key);
  if (value && (!prev || prev.takenAt <= takenAt)) {
    syncReads.set(key, { takenAt, syncing: value.syncing, lastPassFailed: value.lastPassFailed });
    shieldedRead(key.slice(key.indexOf(":") + 1), takenAt, value);
    for (const f of syncReadListeners) f();
  }
  return value;
}

export const latestSyncRead = (key: string): SyncReadAt | undefined => syncReads.get(key);

const useSyncRead = (key: string) => useSyncExternalStore(onSyncRead, () => latestSyncRead(key), () => undefined);

/** While a pass runs, the account is not established and nothing but time holds it, or its last
 * pass failed (the retry's start comes with no event); a failed read is tried again. */
export function shieldedSyncInfoRefetchMs(info: ShieldedSyncInfo | null | undefined, failed: boolean): number | false {
  if (failed) return SHIELDED_SCAN_POLL_MS;
  if (!info?.active) return false;
  return info.account === "binding" || info.syncing || info.lastPassFailed || (!info.established && info.account === "bound") ? SHIELDED_SCAN_POLL_MS : false;
}

/** Where the wallet's Shielded sync stands (`ShieldedSyncInfo`); `null` while dw-app has no such
 * command. It answers while a pass holds the note store, which the full status waits for. */
export function useShieldedSyncInfo(walletId: string, enabled = true) {
  const b = useBackend();
  return useQuery({
    ...useSoftwareWalletRead(walletId, keys.shieldedSyncInfo(walletId), enabled),
    queryFn: () => takenRead(`info:${walletId}`, () => b.shieldedSyncInfo(walletId)),
    retry: false,
    refetchInterval: (q) => shieldedSyncInfoRefetchMs(q.state.data, q.state.status === "error"),
  });
}

/** Reads a failed read once more when the account reads bound, once per bound state: a read with
 * no data goes back to pending while it refetches, so its error alone would re-read in a loop. */
export function useRereadWhenBound(bound: boolean, enabled: boolean, failed: boolean, reread: () => unknown) {
  const done = useRef(false);
  useEffect(() => {
    if (!bound) done.current = false;
    else if (enabled && failed && !done.current) {
      done.current = true;
      void reread();
    }
  }, [enabled, bound, failed, reread]);
}

/** An account the full status read may bind: the sync read cannot see a viewing key saved by an
 * earlier session, which binds with no unlock. */
export function shieldedBindable(info: ShieldedSyncInfo | null | undefined): boolean {
  return !!info?.active && info.account !== null && info.account !== "bound";
}

/** The full status read binds a bindable account, and the sync read is read again once it binds. */
export function useShieldedBind(walletId: string, info: ShieldedSyncInfo | null | undefined, enabled = true) {
  const qc = useQueryClient();
  const bindable = shieldedBindable(info);
  const bound = useShieldedStatus(walletId, true, enabled && bindable).data?.account === "bound";
  useEffect(() => {
    if (bindable && bound) void qc.invalidateQueries({ queryKey: keys.shieldedSyncInfo(walletId) });
  }, [bindable, bound, qc, walletId]);
}

/** The Core → Shielded locks not known to be applied; `null` while dw-app has no such command. */
export function useUnfinishedTransfers(walletId: string) {
  const b = useBackend();
  return useQuery({ ...useSoftwareWalletRead(walletId, keys.unfinishedTransfers(walletId)), queryFn: () => b.unfinishedTransfers(walletId), retry: false });
}

/** The account's activity with its moves of several transitions folded (history/shieldedMoves.ts). A
 * moves read that fails leaves the rows as they are. */
export async function readShieldedHistoryWithMoves(backend: Pick<Backend, "shieldedHistory" | "shieldedMoves">, walletId: string, signal: AbortSignal) {
  const [records, moves] = await Promise.all([readShieldedHistory(backend, walletId, signal), Promise.resolve().then(() => backend.shieldedMoves(walletId)).catch(() => null)]);
  return records && moves?.length ? withShieldedMoves(records, moves) : records;
}

export async function readShieldedHistory(backend: Pick<Backend, "shieldedHistory">, walletId: string, signal: AbortSignal) {
  const limit = 500;
  const rows = new Map<string, ShieldedActivity>();
  for (let offset = 0; ; offset += limit) {
    signal.throwIfAborted();
    const page = await backend.shieldedHistory(walletId, offset, limit);
    if (page === null) return null;
    const previous = rows.size;
    for (const row of page) rows.set(row.id, row);
    if (page.length < limit || rows.size === previous) return [...rows.values()];
  }
}

/** The account's activity, each move of several transitions as one row (history/shieldedMoves.ts): the
 * moves are read with the rows, so a move's rows are one from the first frame. */
export function useShieldedHistory(walletId: string, enabled = true) {
  const b = useBackend();
  return useQuery({ ...useSoftwareWalletRead(walletId, keys.shieldedHistory(walletId), enabled), queryFn: ({ signal }) => readShieldedHistoryWithMoves(b, walletId, signal), retry: false });
}

/** A quote of either kind, with the grant it asks for. */
export type ShieldedQuoteView = { kind: "add"; quote: ShieldQuote } | { kind: "spend"; quote: ShieldedSpendQuote };

/** The pool's balance in duffs (a credit is a thousandth of one); `null` while it is no reading:
 * the command is absent, the network is not active or the account has not been scanned yet. */
export function shieldedDuffs(status: ShieldedStatus | null): number | null {
  return status?.active && status.ready ? creditsToDuffs(status.balance) : null;
}

/** What payments that may still go through hold of the Shielded balance (not in `balance`): how
 * many still hold notes, and the held total in credits and duffs. `null` when nothing is held: a
 * held spend whose notes a scan saw spent holds nothing. */
export interface ShieldedHold {
  count: number;
  credits: string;
  duffs: number;
}

export function shieldedHold(status: ShieldedStatus | null | undefined): ShieldedHold | null {
  if (!status?.active || BigInt(status.held) === 0n) return null;
  return { count: status.heldSpends.filter((h) => BigInt(h.credits) > 0n).length, credits: status.held, duffs: creditsToDuffs(status.held) };
}

/** The most a spend of `kind` moves out of Shielded now, and whether that takes every note (`null`
 * while it can't be read: a figure the screen then leaves alone). */
export function useShieldedMost(walletId: string, kind: ShieldedSpendKind, enabled = true) {
  const b = useBackend();
  return useQuery({
    queryKey: keys.shieldedMost(walletId, kind),
    queryFn: async (): Promise<ShieldedMost | null> => (b.shieldedMost ? b.shieldedMost(walletId, kind) : null),
    enabled,
    retry: false,
  });
}

/** What a move out of Shielded can take of the balance, when it can't take all of it: `most` (duffs) of
 * the spendable balance, fee out. `null` when it takes every note, or isn't read. */
export function shieldedMostShort(most: ShieldedMost | null | undefined, one: boolean): number | null {
  if (!most) return null;
  if (one ? most.oneEvery : most.wholeEvery) return null;
  return creditsToDuffs(one ? most.one : most.whole);
}

/** What later moves would take after a move of `shieldedMostShort`'s figure, in duffs: `null` when one move
 * takes every note that moves, or it isn't read. */
export function shieldedMostRest(most: ShieldedMost | null | undefined): number | null {
  if (!most || most.wholeEvery) return null;
  const rest = creditsToDuffs(most.rest);
  return rest > 0 ? rest : null;
}

/** The wallet's moves out of Shielded of several transitions (`null`: the command is absent). */
export function useShieldedMoves(walletId: string) {
  const b = useBackend();
  return useQuery({ queryKey: keys.shieldedMoves(walletId), queryFn: () => b.shieldedMoves(walletId), retry: false });
}

/** What `request` costs and buys, read while the sheet asks to confirm it. An answer is of the balance it was asked
 * for: once that has changed it is asked again, unless the move `runs`. */
export function useShieldedQuote(walletId: string, request: ShieldedRequest | null, runs = false) {
  const b = useBackend();
  const fromShielded = request !== null && request.kind !== "add" && request.kind !== "resume";
  const status = useShieldedStatus(walletId, false, fromShielded).data;
  // An add is of the Dash wallet's coins: once what can be moved of them has changed, it is asked again too.
  const coins = useUtxos(walletId, request?.kind === "add");
  const held = useRef<string | null>(null);
  if (!runs) held.current = fromShielded && status ? `${status.ready} ${status.balance} ${status.unseen}` : request?.kind === "add" && coins.data ? `core ${assetLockBalance(coins.data)}` : null;
  // The earlier payments a send was warned of change nothing it costs: its review shares the form's quote.
  const key = keys.shieldedQuote(walletId, JSON.stringify(request?.kind === "send" ? { ...request, acceptEarlier: undefined } : request), held.current);
  return useQuery({
    queryKey: key,
    placeholderData: (last: ShieldedQuoteView | undefined, of) => (of && key.slice(0, -1).every((part, i) => part === of.queryKey[i]) ? last : undefined),
    queryFn: async (): Promise<ShieldedQuoteView> => {
      switch (request?.kind) {
        case "add": {
          return { kind: "add", quote: await b.shieldQuote(walletId, fundAmount(request)) };
        }
        case "send": {
          return { kind: "spend", quote: await b.shieldedSendQuote(walletId, request.to, request.credits) };
        }
        case "out": {
          // Pay's send to a Dash address is one transition; Transfer's move to the wallet's own takes as many as it needs.
          const quote = request.to ? await b.unshieldQuote(walletId, request.credits, request.to) : await b.shieldedMoveQuote(walletId, "core", request.credits);
          return { kind: "spend", quote };
        }
        case "toPlatform": {
          return { kind: "spend", quote: await b.shieldedMoveQuote(walletId, "platform", request.credits) };
        }
        default:
          throw new Error("nothing to quote");
      }
    },
    enabled: request !== null && request.kind !== "resume",
    retry: false,
    gcTime: 0,
  });
}

/** A pool query as Home reads it: a failed refetch keeps the last reading it had. */
export function poolReading<T>(q: { data: T | undefined; isError: boolean }, read: (data: T) => PoolReading): PoolReading {
  if (q.data !== undefined) return read(q.data);
  return q.isError ? "failed" : "loading";
}

/** Shielded as Home counts it: none when the command is absent or the network does not take it;
 * not ready (the account not scanned yet) is still loading. */
export const shieldedReading = (s: ShieldedStatus | null): PoolReading => (s === null || !s.active ? "absent" : s.ready ? creditsToDuffs(s.balance) : "loading");

export function useOptimisticShieldedMove(walletId: string): OptimisticShieldedMove | null {
  return useSyncExternalStore(
    onOptimisticShieldedChange,
    () => optimisticShieldedMove(walletId),
    () => null,
  );
}

/** When a sync read taken after the wallet's last confirmed move (`settledAt`, ms) says its pass ended:
 * the latest such read's time, else `null`. A failed pass ends it too; Home then says the balance may be
 * out of date. */
export function moveRefreshEndedAt(settledAt: number | undefined, reads: readonly (SyncReadAt | undefined)[]): number | null {
  if (settledAt === undefined) return null;
  const ended = reads.filter((r): r is SyncReadAt => r !== undefined && r.takenAt > settledAt && !r.syncing);
  return ended.length === 0 ? null : Math.max(...ended.map((r) => r.takenAt));
}

export function useShieldedEstimate(walletId: string): ShieldedEstimate | null {
  return useSyncExternalStore(onOptimisticShieldedChange, () => shieldedEstimate(walletId), () => null);
}

const HANDOVER_RETRY_MS = 5_000;

/** Reads the wallet's Shielded status again and ends the estimate once a read comes back: only such
 * a read counts the moves' notes. A failed read is tried again `retries` times, so the estimate and
 * its "Syncing" hint don't stick. Returns a stop of the retries. */
export function handOverEstimate(client: QueryClient, walletId: string, endedAt: number, retries = 3): () => void {
  const key = keys.shieldedStatus(walletId);
  let stopped = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  // A read already running is joined, not cancelled: each read moves the sync read's time, which
  // starts this hand-over again, and a cancelled read's promise waits on the next one, never ending it.
  const read = (left: number) =>
    void client.refetchQueries({ queryKey: key }, { cancelRefetch: false }).then(() => {
      // A read that came back ends it even after a stop: a newer read restarting the hand-over must not drop it.
      if (!client.getQueryState(key)?.error && !overtakenAnswerStands(client, key)) endShieldedRefresh(walletId, endedAt);
      else if (!stopped && left > 0) timer = setTimeout(() => read(left - 1), HANDOVER_RETRY_MS);
    });
  read(retries);
  return () => {
    stopped = true;
    clearTimeout(timer);
  };
}

/** The shielded and Platform balances in duffs, or why there is none (`PoolReading`). */
export function usePoolBalances(walletId: string) {
  const client = useQueryClient();
  const shielded = useShieldedStatus(walletId);
  // Mounted so it polls while a pass runs: its reads end the estimate.
  useShieldedSyncInfo(walletId);
  const platform = usePlatformAddresses(walletId);
  const optimisticMove = useOptimisticShieldedMove(walletId);
  const baseShielded = poolReading(shielded, shieldedReading);
  // Confirmed moves' estimate holds until a sync read taken after the last of them says its pass ended.
  const estimate = useShieldedEstimate(walletId);
  const endedAt = moveRefreshEndedAt(estimate?.settledAt, [useSyncRead(`info:${walletId}`), useSyncRead(`status:${walletId}`)]);
  useEffect(() => (endedAt === null ? undefined : handOverEstimate(client, walletId, endedAt)), [client, endedAt, walletId]);
  const shieldedDisplay: PoolReading =
    typeof baseShielded === "number" && estimate !== null
      ? estimate.duffs
      : typeof baseShielded === "number" && optimisticMove !== null
        ? applyOptimisticShielded(baseShielded, optimisticMove)
        : baseShielded;
  return {
    shielded: baseShielded,
    shieldedDisplay,
    /** Confirmed moves' estimate is shown: the engine's figure still lacks their change or new notes. */
    shieldedEstimating: estimate !== null,
    // Amount of pending activity in both directions. Open shield locks have their own journal.
    shieldedPendingCredits: shielded.data?.active ? shielded.data.pending : "0",
    shieldedHold: shieldedHold(shielded.data),
    // What a move of everything would take (`movableCredits`): Home counts that, not a remainder too small to move.
    platform: poolReading(platform, (p) => p?.duffs ?? "absent"),
    /** Credits on the Platform addresses that are too small to move (`credits - movableCredits`). */
    platformDust: platform.data ? String(BigInt(platform.data.credits) - BigInt(platform.data.movableCredits)) : "0",
  };
}

/** The saved network choice and how this run relates to it; `null` while dw-app has no such command. */
export function useNetworkChoice() {
  const b = useBackend();
  return useQuery({ queryKey: keys.networkChoice, queryFn: () => b.networkChoice(), retry: false });
}

const syncWaitQuery = (b: Backend, enabled: boolean) => queryOptions({ queryKey: keys.syncWait, queryFn: () => b.syncWait(), enabled: device.info.mobile && enabled });

/** Whether a phone's sync waits for Wi-Fi: read again on the shell's `syncWait` (app/vaultLockGuard.ts). */
export function useSyncWait(): SyncWait | undefined {
  return useQuery(syncWaitQuery(useBackend(), true)).data;
}

/** Whether the sync runs without a wait for Wi-Fi, asked while `needed`: an answer that a change since has
 * outdated is none, and no answer is a wait. */
export function useSyncGoesOn(needed: boolean): boolean {
  const { data, isStale } = useQuery(syncWaitQuery(useBackend(), needed));
  return !device.info.mobile || (data !== undefined && !isStale && !data.waits && !data.waitsLater);
}

/** The sync as the status bar and the screens show it: the engine's reading, with a new block's
 * one-block flap smoothed away (api/syncDisplay.ts). The query itself holds the raw reading. */
export function useSyncStatus() {
  const b = useBackend();
  const client = useQueryClient();
  const query = useQuery({
    queryKey: keys.sync,
    queryFn: async ({ signal }) => {
      const ticket = readTicket(b);
      const raw = await b.syncStatus();
      // A reply that was superseded or cancelled is not a reading: the query keeps the newest one.
      if (signal.aborted) return rawSync(b) ?? raw;
      if (!feedSync(b, raw, Date.now(), ticket)) {
        // An engine event took the place of this read, and the event's snapshot may already be behind
        // the engine's live state: while this read was still out, invalidating it started no second
        // one. Once it has settled, read again, which begins after the event.
        setTimeout(() => void client.invalidateQueries({ queryKey: keys.sync }), 0);
        return rawSync(b) ?? raw;
      }
      return raw;
    },
  });
  const shown = useShownSync(b);
  // `data` is the smoothed display. `raw` is the engine's own reading: an empty list follows that,
  // not a hold that keeps `caughtUp` true for a new block. It comes from the store an event feeds,
  // so it is the event's reading even while the read that follows is out or has failed.
  const raw = useRawSync(b) ?? query.data;
  useEffect(() => {
    if (raw) observeNetwork(b, raw);
  }, [b, raw]);
  if (raw === undefined) return { ...query, raw: undefined as SyncStatus | undefined };
  return { ...query, data: shown ?? raw, raw };
}

/** How many times events made every scan-height read of a backend stale (`scanHeightsStale`). */
const scanStale = new WeakMap<object, number>();

/** An event made every scan-height read of `owner` stale (api/events.ts). */
export function scanHeightsStale(owner: object) {
  scanStale.set(owner, (scanStale.get(owner) ?? 0) + 1);
}

/** The scan-height query function: if a sync event invalidates scan heights while this read is in
 * flight, schedules one trailing invalidation once it settles (exported for unit tests). */
export const scanHeightFetcher = (b: Pick<Backend, "walletScanHeight">, walletId: string, invalidate: () => void) => overtakenFetcher(b, () => b.walletScanHeight(walletId), invalidate);

function overtakenFetcher<T>(b: object, read: () => Promise<T>, invalidate: () => void) {
  return async ({ signal }: { signal?: AbortSignal }) => {
    const asked = scanStale.get(b) ?? 0;
    try {
      return await read();
    } finally {
      if (!signal?.aborted && (scanStale.get(b) ?? 0) !== asked) setTimeout(invalidate, 0);
    }
  };
}

/** This wallet's filter checkpoint. A sync event reads it again. A read with no answer cached yet
 * is not restarted by an invalidation (TanStack hands it the read already out), so a read that an
 * event overtook reads once more after it settles. */
export function useWalletScanHeight(walletId: string) {
  const b = useBackend();
  const client = useQueryClient();
  return useQuery({
    queryKey: keys.scanHeight(walletId),
    queryFn: scanHeightFetcher(b, walletId, () => void client.invalidateQueries({ queryKey: keys.scanHeight(walletId) })),
    retry: false,
  });
}

/** Whether this wallet's scan has reached the tip (walletScanned.ts), read again at each sync event as its scan height
 * is; `undefined` while it is first read. */
export function useWalletScanned(walletId: string, wanted = true): boolean | undefined {
  const b = useBackend();
  const client = useQueryClient();
  const queryKey = [...keys.scanHeight(walletId), "scanned"];
  const scanned = useQuery({
    queryKey,
    queryFn: overtakenFetcher(b, () => askScanned(b, walletId), () => void client.invalidateQueries({ queryKey })),
    enabled: wanted,
    retry: false,
  });
  return wanted ? (scanned.data ?? (scanned.isError ? false : undefined)) : undefined;
}

/** Whether this wallet's empty lists are final (`catchUpArrival`), whether its row list is caught up
 * as the status bar shows it (`settled`, held across a new block's scan-height read by
 * `keepsSettled`), and the way to read again what could not be read. */
export function useWalletCatchUp(walletId: string) {
  const sync = useSyncStatus();
  const scan = useWalletScanHeight(walletId);
  const scanReading = { failed: sync.isError, scanPending: scan.isPending, scanFailed: scan.isError, scanHeight: scan.data };
  const arrival = catchUpArrival({ status: sync.raw, ...scanReading });
  const [last, setLast] = useState({ walletId, settled: false });
  const settled =
    catchUpArrival({ status: sync.data, ...scanReading }) === "settled" ||
    keepsSettled({
      wasSettled: last.walletId === walletId && last.settled,
      status: sync.data,
      failed: sync.isError,
      rereading: scan.isFetching && !scan.isPending && !scan.isError,
      scanHeight: scan.data,
    });
  if (last.walletId !== walletId || last.settled !== settled) setLast({ walletId, settled });
  const recheck = () => {
    if (sync.isError) void sync.refetch();
    if (scan.isError) void scan.refetch();
  };
  return { arrival, settled, recheck };
}

// Whether the device is online, heard from the window's start: a change before a screen that reads
// it mounts is not lost. Linux can say "offline" of a network it doesn't manage, so what sync finds
// on the network afterwards outweighs it.
let deviceOnline = typeof navigator === "undefined" || navigator.onLine !== false;
let heardOffline = false;
/** Sync alone says that it is online, so sync alone can say that it no longer is. */
let onlineBySync = false;
let noPeers: number | null = null;
let peersGone: ReturnType<typeof setTimeout> | undefined;
const onlineListeners = new Set<() => void>();
const setDeviceOnline = (online: boolean) => {
  deviceOnline = online;
  for (const l of onlineListeners) l();
};
if (typeof window !== "undefined") {
  const heard = (online: boolean) => () => {
    heardOffline = !online;
    onlineBySync = false;
    clearTimeout(peersGone);
    setDeviceOnline(online);
  };
  window.addEventListener("online", heard(true));
  window.addEventListener("offline", heard(false));
}
const lastEvidence = new WeakMap<object, NetworkEvidence>();
/** Peers counted before the system said "offline" prove nothing: they linger after the cable is pulled. Those of the
 * first reading do where it said so from the start. */
function observeNetwork(backend: object, now: SyncStatus) {
  const before = lastEvidence.get(backend);
  lastEvidence.set(backend, now);
  if (device.info.mobile || (deviceOnline && !onlineBySync)) return;
  if (!deviceOnline) {
    if (!(before ? networkProofSince(before, now) : !heardOffline && now.running && now.connectedPeers > 0)) return;
    noPeers = null;
    sayBySync(true);
  }
  noPeers = noPeersSince(now, noPeers, Date.now());
  clearTimeout(peersGone);
  if (noPeers !== null) peersGone = setTimeout(() => sayBySync(false), Math.max(0, noPeers + NO_PEERS_MS - Date.now()));
}
/** The reads that wait for a network, and the screens that ask it, go by the same. */
function sayBySync(online: boolean) {
  onlineBySync = online;
  setDeviceOnline(online);
  onlineManager.setOnline(online);
}
const subscribeOnline = (l: () => void) => {
  onlineListeners.add(l);
  return () => void onlineListeners.delete(l);
};

/** The device is offline and sync has not shown otherwise, or SPV has run with no peer for `NO_PEERS_MS`. */
export function useNoConnection(sync: SyncStatus | null | undefined): boolean {
  const online = useSyncExternalStore(subscribeOnline, () => deviceOnline, () => true);
  const since = useRef<number | null>(null);
  const now = Date.now();
  since.current = noPeersSince(sync, since.current, now);
  const ends = since.current === null ? null : since.current + NO_PEERS_MS;
  const [, wake] = useState(0);
  useEffect(() => {
    if (ends === null || ends <= Date.now()) return;
    const timer = setTimeout(() => wake((n) => n + 1), ends - Date.now() + 1);
    return () => clearTimeout(timer);
  }, [ends]);
  return !online || (ends !== null && now >= ends);
}

/** Whether to ask for the app to stay on the screen: a phone's long catch-up runs, and gets on only there. Not while it
 * is stuck or has no connection: staying helps neither, and Home says those itself. */
export function useKeepOnScreen(): boolean {
  const { raw } = useSyncStatus();
  const long = useLongCatchUp(useBackend());
  const offline = useNoConnection(raw);
  return device.info.mobile && long && !raw?.stuck && !offline;
}

/** What Home's balance line needs of this wallet's sync: its catch-up, read errors whatever is
 * still cached, and the first-read and new-block quiet, which end on a timer of their own. */
export function useHeroSync(walletId: string): HeroSync {
  const sync = useSyncStatus();
  const scan = useWalletScanHeight(walletId);
  const { arrival } = useWalletCatchUp(walletId);
  const offline = useNoConnection(sync.raw);
  const reading: HeroReading = {
    offline,
    walletId,
    arrival,
    running: !!sync.raw?.running,
    checking: !!sync.raw?.checking,
    networkCaughtUp: !!sync.data?.caughtUp,
    tip: sync.raw?.tipHeight ?? null,
    scanHeight: scan.data,
    scanPending: scan.isPending,
    readFailed: sync.isError || scan.isError,
  };
  const watch = useRef<HeroWatch | null>(null);
  const now = Date.now();
  const w = watchHero(watch.current ?? newHeroWatch(walletId, now), reading, now);
  watch.current = w;
  const [, wake] = useState(0);
  const ends = heroQuietEnds(w, reading);
  useEffect(() => {
    if (ends === null) return;
    const timer = setTimeout(() => wake((n) => n + 1), Math.max(0, ends - Date.now()) + 1);
    return () => clearTimeout(timer);
  }, [ends]);
  return heroSync(w, reading, now);
}

/** Pages of `limit` records; `fetchNextPage` follows the engine's keyset cursor. */
export function useHistory(walletId: string, filter: HistoryFilter, limit: number, enabled = true) {
  const b = useBackend();
  return useInfiniteQuery({
    queryKey: keys.history(walletId, filter, limit),
    queryFn: ({ pageParam }) => b.historyPage(walletId, { ...filter, cursor: pageParam, limit }),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.nextCursor,
    enabled: enabled && !historyFilterCannotMatch(filter),
  });
}

/** The notices of payments DashPay Desktop dropped because what they spent was never valid. */
export function useDroppedNotices(walletId: string) {
  const b = useBackend();
  return useQuery({ queryKey: keys.droppedNotices(walletId), queryFn: () => b.droppedNotices(walletId) });
}

export function useTxDetail(walletId: string, txid: string) {
  const b = useBackend();
  return useQuery({ queryKey: keys.txDetail(walletId, txid), queryFn: () => b.txDetail(walletId, txid) });
}

export function useTxDetailExtras(walletId: string, txid: string) {
  const b = useBackend();
  return useQuery({ queryKey: keys.txDetailExtras(walletId, txid), queryFn: () => b.txDetailExtras(walletId, txid) });
}

export function useReceiveAddress(walletId: string) {
  const b = useBackend();
  return useQuery({ queryKey: keys.receiveAddress(walletId), queryFn: () => b.currentReceiveAddress(walletId) });
}

/** The DashPay username a Receive QR carries (DP3-03); `null` without one. */
export function useReceiveUsername(walletId: string) {
  const b = useBackend();
  return useQuery({ ...useSoftwareWalletRead(walletId, keys.receiveUsername(walletId)), queryFn: () => b.receiveUsername(walletId) });
}

/** The wallet's username default (DP3-03b): absent/"0" is off, "1" is on. Explicit per-request choices override it. Off while a change is under way (D22). */
export function useUsernameInRequests(walletId: string) {
  const b = useBackend();
  return useQuery({
    queryKey: keys.usernameInRequests(walletId),
    queryFn: async () => (await b.usernameInRequests(walletId)) && !isChangingUsernameInRequests(walletId),
  });
}

/**
 * Whether the Receive QR and requests without an override may show the username now (DP3-03b D22): only once the
 * setting has read on. A failed read is off; `undefined` until it first answers.
 */
export function useUsernameAllowed(walletId: string): boolean | undefined {
  const setting = useUsernameInRequests(walletId);
  return setting.isError ? false : setting.data;
}

export function useReceiveRequests(walletId: string) {
  const b = useBackend();
  return useQuery({ queryKey: keys.receiveRequests(walletId), queryFn: () => b.receiveRequests(walletId) });
}

/** The QR modules of `text` (dw-uri; level L). */
export function useQrMatrix(text: string | undefined) {
  const b = useBackend();
  return useQuery({ queryKey: ["qr", text ?? ""] as const, queryFn: () => b.qrMatrix(text!), enabled: !!text, staleTime: Infinity });
}

/** Every coin of the wallet, the locked and reserved ones too (coin control, U-03 D7). */
export function useUtxos(walletId: string, enabled: boolean) {
  const b = useBackend();
  return useQuery({
    queryKey: keys.utxos(walletId),
    queryFn: () => b.utxos(walletId, { includeLocked: true, fullyMixedOnly: false, minConfirmations: null }),
    enabled,
  });
}

export function assetLockBalance(coins: readonly Utxo[] | undefined): number | undefined {
  return coins?.reduce((total, coin) => total + (coin.assetLockSpendable ? coin.amount : 0), 0);
}

/** The network's fee rules (constant on SPV). */
export function useFeePolicy() {
  const b = useBackend();
  return useQuery({ queryKey: keys.feePolicy, queryFn: () => b.feePolicy(), staleTime: Infinity });
}

/** "Ask for my passphrase for every payment"; read again each time the confirm sheet opens. */
export function usePaymentAuthentication(enabled = true) {
  const b = useBackend();
  return useQuery({ queryKey: keys.paymentAuth, queryFn: () => b.paymentAuthentication(), enabled, staleTime: 0, gcTime: 0, retry: false });
}

/** The spend limit and the post-unlock signing window. Read again with the confirm sheet. */
export function useQuickUnlockPolicy(enabled = true) {
  const b = useBackend();
  return useQuery({
    queryKey: [...keys.paymentAuth, "window"] as const,
    queryFn: () => b.quickUnlockPolicy(),
    enabled,
    staleTime: 0,
    gcTime: 0,
    retry: false,
  });
}

export function useQuickUnlockProvider(enabled = true) {
  const backend = useBackend();
  return useQuery({ queryKey: keys.quickUnlockProvider, queryFn: () => backend.quickUnlockProvider(), enabled, retry: false, gcTime: 0, staleTime: 0 });
}

export function useDeviceApproval(purposes: GrantPurposeSpec[] | null) {
  const backend = useBackend();
  const lock = useLockStatus().data;
  const enrolled = lock?.quickUnlockEnrolled === true && !lock.legacyQuickUnlock && purposes !== null;
  const provider = useQuickUnlockProvider(enrolled);
  const eligible = useQuery({
    queryKey: ["deviceApprovalEligible", purposes],
    queryFn: () => backend.deviceApprovalEligible(purposes!),
    enabled: enrolled,
    retry: false,
    gcTime: 0,
    staleTime: 0,
  });
  return enrolled && eligible.isSuccess && eligible.data ? provider.data ?? null : null;
}

/** The network's last lock report (E0-13 D3); `null` until something locks the vault. */
export function useLastLockReport() {
  const b = useBackend();
  return useQuery({ queryKey: keys.lastLockReport, queryFn: () => b.lastLockReport() });
}

/** What the engine knows now about what `report` left pending or left out. */
export function useLockReconcile(report: LockOutcome, enabled: boolean) {
  const b = useBackend();
  return useQuery({ queryKey: [...keys.lockReconcile, report] as const, queryFn: () => reconcileLockReport(report, b), enabled });
}

export type LockDrain = Extract<LockProgress, { kind: "draining" }>;

/** The drain of a lock in progress (`lockProgress` `draining` until `done`). Until then
 * `lastLockReport` is still the previous lock's. A refetch of every query (an overflow) resets
 * it, so a dropped `done` cannot hide reports for good. */
export function useLockDrain() {
  return useQuery<LockDrain | null>({ queryKey: keys.lockDrain, queryFn: () => null, initialData: null });
}

/** The main identity a status names: a contested username's too (BL-153 D11). */
export function mainIdentityOf(status: DashPayStatus | undefined): string | null {
  switch (status?.kind) {
    case "ready":
      return status.main;
    case "contestPending":
      return status.identity;
    default:
      return null;
  }
}

/** `main`'s summary in a read of the identities; `undefined` while unknown or when the read
 * failed, a refetch included: the answer cached before it may be wrong now (DP1-08 D24). */
export function mainSummaryOf(
  identities: { data?: IdentitySummary[]; isError: boolean },
  main: string | null,
): IdentitySummary | undefined {
  return identities.isError ? undefined : identities.data?.find((i) => i.identity === main);
}

/** How soon a profile that could not be read is read again. */
const UNREAD_AGAIN_MS = 60_000;

/** The wallet's identities whose profile publishes an address that isn't the wallet's. The engine can't judge
 * every address before the sync catches up or while the wallet is locked, so both ends are read again. */
export function useUnownedAddresses(walletId: string) {
  const b = useBackend();
  const client = useQueryClient();
  const canJudge = useSyncStatus().raw?.caughtUp === true;
  const unlocked = useLockStatus().data?.state === "unlocked";
  const joined = useDashPayShell(walletId).main !== undefined;
  const identities = useQuery({ queryKey: keys.identities(walletId), queryFn: () => b.identities(walletId), enabled: joined }).data ?? [];
  const queryKey = keys.unownedAddresses(walletId, identities.map((i) => i.identity).join());
  const read = useQuery({
    queryKey,
    queryFn: () => readUnowned(b, walletId, identities, client.getQueryData<UnownedRead>(queryKey)),
    enabled: identities.length > 0,
    refetchInterval: (query) => (query.state.data?.unread ? UNREAD_AGAIN_MS : false),
    retry: false,
  });
  const { refetch } = read;
  const known = read.data !== undefined;
  const before = useRef({ canJudge, unlocked });
  useEffect(() => {
    // Until the first answer the change is still to come: that read may have begun before it.
    if (!known) return;
    const was = before.current;
    before.current = { canJudge, unlocked };
    if ((canJudge && !was.canJudge) || (unlocked && !was.unlocked)) void refetch();
  }, [canJudge, unlocked, known, refetch]);
  return read;
}

/** The identity chip's, the sidebar's and the bell's DashPay state (DASHPAY §4
 * `DashPayStatusModel`): the status, the main identity's summary, its unread events and the
 * contact requests waiting. Each read is `undefined` while unknown or when it fails, a refetch
 * that failed included: the answer cached before it may be wrong now (DP1-08 D24). A contested
 * username's identity is the main one too (BL-153 D11). */
export function useDashPayShell(walletId: string | undefined) {
  const b = useBackend();
  const status = useQuery({
    queryKey: keys.dashpayStatus(walletId ?? ""),
    queryFn: () => b.dashpayStatus(walletId!),
    enabled: !!walletId,
  });
  const sync = useSyncStatus().data;
  useEffect(() => settleCreatedWallet(walletId, status.data), [walletId, status.data]);
  const effective = effectiveDashPayStatus(walletId, status.data, sync);
  const main = mainIdentityOf(effective);
  const identities = useQuery({
    queryKey: keys.identities(walletId ?? ""),
    queryFn: () => b.identities(walletId!),
    enabled: !!walletId && main !== null,
  });
  const unread = useQuery({
    queryKey: keys.unread(walletId ?? "", main ?? ""),
    queryFn: () => b.dashpayUnreadCount(walletId!, main!),
    enabled: !!walletId && main !== null,
  });
  const requests = useQuery({
    queryKey: keys.requests(walletId ?? "", main ?? ""),
    queryFn: async () => {
      const list = await b.dashpayContacts(walletId!, main!, { sections: ["requests"], sort: "dateAdded", text: null });
      return list.sections.reduce((n, s) => n + (s.section === "requests" ? s.contacts.length : 0), 0);
    },
    enabled: !!walletId && main !== null,
  });
  return {
    status: status.isError ? undefined : effective,
    main: mainSummaryOf(identities, main),
    unread: unread.data ?? null,
    requests: requests.data ?? 0,
  };
}

/** A wallet's main DashPay identity id and DPNS main username, for display names and avatars. */
export interface WalletDashPayInfo {
  identity: string | null;
  mainName: string | null;
}

/** Reads each loaded wallet's main identity and DPNS main username using the existing DashPay queries. */
export function useWalletDashPayInfoMap(walletIds: readonly string[]): ReadonlyMap<string, WalletDashPayInfo> {
  const b = useBackend();
  const statuses = useQueries({
    queries: walletIds.map((walletId) => ({
      queryKey: keys.dashpayStatus(walletId),
      queryFn: () => b.dashpayStatus(walletId),
      enabled: walletId !== "",
    })),
  });
  const mains = walletIds.map((_, i) => (statuses[i]?.isError ? null : mainIdentityOf(statuses[i]?.data)));
  const identities = useQueries({
    queries: walletIds.map((walletId, i) => ({
      queryKey: keys.identities(walletId),
      queryFn: () => b.identities(walletId),
      enabled: walletId !== "" && mains[i] !== null,
    })),
  });
  const key = walletIds
    .map((id, i) => {
      const main = mains[i];
      const summary = mainSummaryOf(identities[i] ?? { isError: false }, main);
      return `${id}:${main ?? ""}:${summary?.mainName ?? ""}`;
    })
    .join("|");
  return useMemo(() => {
    const map = new Map<string, WalletDashPayInfo>();
    for (let i = 0; i < walletIds.length; i++) {
      const main = mains[i];
      const summary = mainSummaryOf(identities[i] ?? { isError: false }, main);
      map.set(walletIds[i], { identity: main, mainName: summary?.mainName ?? null });
    }
    return map;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);
}

// Settings (U-04): read when the tab shows, kept until the change that moves them.
export function useAutomaticBackups(enabled = true) {
  const b = useBackend();
  // The engine writes an automatic backup on its own after an import or a restore and says nothing
  // when it is done, so the list is read again whenever the tab shows (D28).
  return useQuery({ queryKey: keys.automaticBackups, queryFn: () => b.automaticBackups(null), refetchOnMount: "always", enabled });
}

/** The automatic backups when they are known: `undefined` while they are first read and when the last read failed,
 * whatever an earlier one said. */
export function useKnownBackups() {
  const { data, isError } = useAutomaticBackups();
  return isError ? undefined : data;
}

/** Every backup in the app's own folder, the user's among them (`automatic`). */
export const backupsQuery = (b: Backend) => ({ queryKey: keys.backups, queryFn: () => b.backups() });

export function useBackups(enabled = true) {
  return useQuery({ ...backupsQuery(useBackend()), refetchOnMount: "always", enabled });
}

/** The backups that stay when a wallet goes, where they are known (`useKnownBackups`): a phone keeps all of them in
 * the app; on a computer the lines speak of the automatic ones. */
export function useStayingBackups() {
  const automatic = useKnownBackups();
  const { data, isError } = useBackups(device.info.mobile);
  return device.info.mobile ? (isError ? undefined : data) : automatic;
}

/** The wallets this network has, closed ones too. */
export function useWalletLoadStates() {
  const b = useBackend();
  return useQuery({ queryKey: keys.walletLoadStates, queryFn: () => b.walletLoadStates() });
}

export function useAutomaticBackupFailures() {
  const b = useBackend();
  return useQuery({ queryKey: keys.automaticBackupFailures, queryFn: () => b.automaticBackupFailures(), refetchOnMount: "always" });
}

export function useBackupPolicy() {
  const b = useBackend();
  return useQuery({ queryKey: keys.backupPolicy, queryFn: () => b.backupPolicy() });
}

export function useBackupDirectory() {
  const b = useBackend();
  return useQuery({ queryKey: keys.backupDirectory, queryFn: () => b.backupDirectory() });
}

export function useDustProtection() {
  const b = useBackend();
  return useQuery({ queryKey: keys.dust, queryFn: () => b.dustProtection() });
}

export function useSpendUnconfirmedChange() {
  const b = useBackend();
  return useQuery({ queryKey: keys.spendUnconfirmedChange, queryFn: () => b.spendUnconfirmedChange() });
}

/** The wallet's unconfirmed Dash as a normal payment sees it. With "Spend unconfirmed funds" on
 * (the default; owner ruling 2026-12-12) the wallet's own unconfirmed Dash is `spendable`: the
 * engine's Available and Max count it. Dash someone else sent that is neither locked nor confirmed
 * is `confirming` either way, as is all of it with the setting off; a refusal it would cover says
 * it is still confirming. */
export function usePaymentPending(walletId: string): { spendable: number; confirming: number } {
  const pending = pendingCoreDuffs(useBalance(walletId).data);
  const on = useSpendUnconfirmedChange().data !== false;
  const received = receivedPendingDuffs(useUtxos(walletId, on && pending > 0).data);
  if (!on) return { spendable: 0, confirming: pending };
  // Until the coins are read, either part may be all of it.
  if (received === undefined) return { spendable: pending, confirming: pending };
  const confirming = Math.min(pending, received);
  return { spendable: pending - confirming, confirming };
}

/** Dash someone else sent that is neither locked nor confirmed, kept out of no balance. */
export function receivedPendingDuffs(coins: readonly Utxo[] | undefined): number | undefined {
  return coins?.reduce((total, coin) => total + (coin.receivedUnconfirmed && coin.excluded === null ? coin.amount : 0), 0);
}

/** What a normal payment spends of confirmed or InstantSend-locked Dash (`usePlainSpendable` less the
 * unconfirmed Dash it may count): the bound of the moves that need final coins (Transfer, Mixing).
 * `undefined` while unread. */
export function useConfirmedPlainSpendable(walletId: string): number | undefined {
  const plain = usePlainSpendable(walletId).data;
  const pending = usePaymentPending(walletId).spendable;
  return plain === undefined ? undefined : Math.max(0, plain - pending);
}

/** Node facts (the data directory); read again each time a tab that shows them opens. */
export function useNodeInfo() {
  const b = useBackend();
  return useQuery({ queryKey: keys.nodeInfo, queryFn: () => b.nodeInfo(), staleTime: 0 });
}

/** The running rescan, re-read every few seconds: an in-memory read the engine answers at once. */
export function useRescanProgress() {
  const b = useBackend();
  return useQuery({ queryKey: keys.rescanProgress, queryFn: () => b.rescanProgress(), refetchInterval: 5_000 });
}

/** When `history_gap` is read while SPV runs: at once, then while it answers `null`, since the
 * engine's first header anchor reaches disk some seconds after the start and no event says so. */
const HISTORY_GAP_READS_MS = [0, 6_000, 20_000, 60_000];

/** Reads `history_gap` (about 1 MB of headers on disk) for the app shell: never on a sync tick.
 * Kept until the wallet locks, so Home finds it again however long it was away. */
const historyGapQuery = (b: Backend) => ({ queryKey: keys.historyGap, queryFn: () => b.historyGap(), gcTime: Infinity });

/** `wallets` is the open wallets' ids and birth heights, joined: a new wallet or a lower birth
 * height reads again. With sync stopped it reads once, as stored headers answer without SPV. */
export function useHistoryGapReads(running: boolean, wallets: string) {
  const b = useBackend();
  const client = useQueryClient();
  useEffect(() => {
    if (!wallets || (!running && resetUnderway(b))) return;
    const timers = (running ? HISTORY_GAP_READS_MS : [0]).map((ms) =>
      setTimeout(() => {
        if (ms > 0 && client.getQueryData(keys.historyGap) != null) return;
        void client.fetchQuery({ ...historyGapQuery(b), staleTime: 0 }).catch(() => undefined);
      }, ms),
    );
    return () => timers.forEach(clearTimeout);
  }, [b, client, running, wallets]);
}

/** The last `history_gap` answer the shell read; this never reads itself. */
export function useHistoryGap() {
  const b = useBackend();
  return useQuery({ ...historyGapQuery(b), enabled: false });
}

export function useProtocolCompatibility() {
  const b = useBackend();
  return useQuery({ queryKey: keys.protocolCompatibility, queryFn: () => b.protocolCompatibility() });
}

export const dexOrdersQuery = (b: Backend, walletId: string) =>
  queryOptions({
    queryKey: keys.dexOrders(walletId),
    queryFn: () => (typeof b.dexOrders === "function" ? b.dexOrders(walletId) : Promise.resolve([])),
    staleTime: 15_000,
    retry: false,
  });

export function useDexOrders(walletId: string, enabled = true) {
  return useQuery({ ...dexOrdersQuery(useBackend(), walletId), enabled });
}

/** The gift card each of the wallet's payments bought, by txid. */
export const useGiftCardPayments = (walletId: string): ReadonlyMap<string, GiftCardPayment> | undefined => useGiftCardPaymentsRead(walletId).data;

export function useGiftCardPaymentsRead(walletId: string) {
  const b = useBackend();
  return useQuery({
    queryKey: keys.giftCardPayments(walletId),
    queryFn: () => (typeof b.giftCardPayments === "function" ? b.giftCardPayments(walletId) : Promise.resolve([])),
    select: paymentsByTxid,
    // A read of this computer's own rows: again with each page that shows them, so a logo seen since shows too.
    staleTime: 0,
    retry: false,
  });
}
const paymentsByTxid = (payments: GiftCardPayment[]) => new Map(payments.map((p) => [p.txid, p]));

/** The swap services' assets and prices, read only once the user agreed to those services. */
export function useDexAssets(walletId: string, enabled = true) {
  const b = useBackend();
  const agreed = useServiceAgreed("swap");
  return useQuery({
    queryKey: keys.dexAssets(walletId),
    queryFn: () => b.dexAssets(walletId),
    enabled: agreed && enabled && typeof b.dexAssets === "function",
    staleTime: 60_000,
    retry: false,
  });
}

export function useSellEstimate(walletId: string, assetId: string | undefined, amount: string | null, address: string | null, exactOutput: boolean) {
  const backend = useBackend();
  return useQuery({
    queryKey: keys.sellEstimate(walletId, assetId, amount, address, exactOutput),
    queryFn: () => backend.dexQuote(walletId, {
      direction: "sell", assetId: assetId!, amount: amount!, exactOutput, address, dry: true,
    }),
    enabled: !!assetId && amount !== null,
    retry: false,
    staleTime: 15_000,
  });
}
