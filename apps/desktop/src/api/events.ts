// The renderer half of the event bridge: each engine event invalidates the queries that
// read what changed. Rows are never pushed; the queries refetch (DESIGN-opus §1.5 rule 4).
// Events arrive in the engine's order on one channel (`ENGINE_EVENT`); see dw-app's bridge.rs.
// A queue overflow drops events and sends one `eventsOverflowed`, which reloads everything.

import type { InfiniteData, QueryClient, QueryKey } from "@tanstack/react-query";
import type { Backend } from "./backend";
import type { AppEvent } from "./generated/commands";
import type { DashPayStatus, HistoryRows, MnWithdrawalQuote, PlatformChangeName, ShieldedStatus, UnfinishedTransfers, ShieldedActivity, WalletSummary } from "./generated/types";
import { profileKeys } from "../dashpay/profileQueries";
import { alertDashPayNews } from "../dashpay/alerts";
import { recordConnectProgress } from "../dashpay/connect";
import { dashpayKeys } from "../dashpay/queries";
import { mnKeys } from "../masternodes/queries";
import { onTopUpSettled } from "../dashpay/topup";
import { onWithdrawSettled } from "../dashpay/withdraw";
import { HeldNews, type HeldRun } from "../payments/heldNews";
import { forgetUnsent } from "../screens/pay/unsent";
import { announceReceived, forgetReceived, LOOKUP_TIMEOUT_MS, nextLookupOrder, sealReceived } from "../payments/received";
import { recordSendProgress } from "../payments/sendSteps";
import { recordPlatformFundProgress } from "../platform/fund";
import { recordPlatformShieldProgress } from "../platform/shield";
import { onMoveSettled, recordPlatformWithdrawalProgress } from "../platform/move";
import { onRecoverySettled } from "../recovery/model";
import { forgetFirstPassphrase } from "../settings/firstPassphrase";
import { clearOptimisticShielded, moveEventsOverflowed, onShieldedSettled, recordMoveProgress } from "../shielded/flow";
import { closeWalletGate, confirmLockState, disposeConfirm, followLockStatus, keptWhileLocked, lockAsked, lockCount, lockGeneration, lockStateChanged, lockUnconfirmed, subscribeLockEnd, subscribeWalletGate, walletGateClosed } from "./lockGate";
import { withoutPrivateDetails } from "./pending";
import { keys, readsStale, scanHeightsStale } from "./queries";
import { showShellToast } from "../components/toast";
import { t } from "../i18n";
import { announceable, endSync, feedSync } from "./syncDisplay";
import { walletRemoved } from "./walletRemoved";
import { forgetScanned, noteScanned } from "./walletScanned";
import { isExportStagingNotice, onExportStagingNotice, readExportStagingNotices } from "../app/exportStaging";
import { onBlocksMissed, readBlocksMissed } from "../app/blocksMissed";
import { forgetCreatedWallet } from "../app/createdWallet";
import { forgetKeepFileRead } from "../app/keepFile";

/** DP1-09 D28: a status read while a sync pass held the wallet's state is `startupIncomplete` (the
 * engine's identity read was not live, so it proves nothing), and no Platform signal follows when
 * the bring-up has nothing to report: sync re-reads it like `noIdentity`'s. */
const withoutIdentity = (kind: DashPayStatus["kind"] | undefined) => kind === "noIdentity" || kind === "startupIncomplete";

/** The query keys an event makes stale; `"all"` means every query but the network itself. */
export function invalidationsFor(event: AppEvent): QueryKey[] | "all" {
  switch (event.kind) {
    case "sessionOpened":
    case "sessionClosed":
    // The app's queue overflowed and dropped events: whatever they said, the queries know.
    case "eventsOverflowed":
      return "all";
    // A seed attached to a loaded watch-only wallet is a `walletCreated` of the same id: its
    // DashPay status stops being watch-only, and no Platform signal says so while SPV is stopped
    // (BL-153 D19).
    case "walletsChanged":
      return [keys.wallets, keys.restoreStatus, keys.scanHeightAll];
    case "walletCreated":
      return [keys.wallets, keys.dashpayStatus(event.walletId)];
    case "walletRemoved":
      return [keys.wallets, keys.dashpayStatus(event.walletId), keys.restoreStatus];
    // A wallet's load can bring back its Platform restore hold, and no sync may follow soon (issue 1021).
    case "walletLoadChanged":
      return [keys.wallets, keys.dashpayStatus(event.walletId), keys.restoreStatus];
    // Sync ends `noIdentity`'s `waitingForSync` and sends no Platform signal (BL-153 D9); only
    // statuses without an identity are re-read (bridgeEvents), `startupIncomplete` too (DP1-09 D28).
    // The Platform loops start and stop with SPV, also without one (DP6-03 D6).
    case "spvStateChanged":
      return [keys.sync, keys.scanHeightAll, keys.dashpayStatusAll, dashpayKeys.syncInfoAll, keys.unfinishedTransfersAll, keys.protocolCompatibility, mnKeys.listState];
    // The engine clears RESTORED on the first full sync after a restore: read while still set, with what it waits for.
    case "sync":
      return [keys.sync, keys.scanHeightAll, keys.dashpayStatusAll, dashpayKeys.syncInfoAll, keys.unfinishedTransfersAll, mnKeys.listState, keys.restored, keys.restoreStatus];
    // The username quote's fee grows with the wallet's coins (DP1-08).
    case "balances":
      // A status read keeps an idle wallet in the engine's CoinJoin refresher (U-06 D7). The
      // masternode overview lists collateral-shaped coins, which Show Masternodes' Auto counts.
      // A dropped payment's coins coming back, or the scan that brings them stopping, moves what
      // its details and notice say; the engine sends no history change for it.
      return [keys.balance(event.walletId), keys.wallets, keys.coinsAll(event.walletId), dashpayKeys.quote(event.walletId), keys.coinjoinStatus(event.walletId), mnKeys.list(event.walletId), keys.droppedNotices(event.walletId), keys.txDetailAll(event.walletId)];
    case "historyChanged":
      return [
        keys.historyAll(event.walletId),
        keys.txDetailAll(event.walletId),
        keys.droppedNotices(event.walletId),
        keys.receiveAll(event.walletId),
        keys.coinsAll(event.walletId),
        keys.contactsAll(event.walletId),
        keys.dexOrders(event.walletId),
        keys.giftCardPayments(event.walletId),
        mnKeys.payoutsAll(event.walletId),
        // A shared session reads its stage and `abandonable` from the wallet's history (an abandon in Activity).
        mnKeys.sharedSessions(event.walletId),
        mnKeys.sharedSessionAll(event.walletId),
        mnKeys.sharedUnreadable(event.walletId),
        mnKeys.list(event.walletId),
        [...mnKeys.detailAll, event.walletId],
        // A two-step payment's step 2 sent on its own (dw-engine `route_auto_finish`) sends no event of its own.
        keys.sendRoutes(event.walletId),
        // One abandoned, sent again or settled asks Send another thing.
        keys.abandonedPaymentsOf(event.walletId),
        keys.payoutUnlocks(event.walletId),
        keys.shieldLocks(event.walletId),
      ];
    // A registration parks for an unlock or an authorization without writing its row, so
    // without a Platform signal (DP1-08 D19).
    case "vaultLockState":
      // A lock drops the wallet's queries (lockGate.ts): only the lock screen's are read again.
      if (event.state === "locked") return [keys.lockStatus, keys.lockReconcile];
      // Masternode rows and panes carry the attached keys, `null` while locked (MG-10 §3.5 names only the pane).
      // A full unlock lets Shielded bind its viewing key: its status and address are read again.
      // It also arms open two-step payments whose Start consented, so their cards say so, and opens the gift
      // card orders, which name their payments.
      return [keys.lockStatus, keys.wallets, keys.lockReconcile, dashpayKeys.registrationsAll, mnKeys.listAll, mnKeys.detailAll, keys.shieldedAll, keys.sendRoutesAll, keys.giftCardPaymentsAll];
    case "lockProgress":
      // `done` carries the report itself (bridgeEvents sets it).
      return event.progress.kind === "done" ? [keys.lockStatus, keys.lockReconcile] : [];
    // The lock report's reconciliation reads leases and dispatch states (lockReport.ts); its
    // invalidations are coalesced (RECONCILE_COALESCE_MS).
    // A registration lease revoked or parked moves its row's `waiting` without a Platform
    // signal; a passphrase change revokes it without a `vaultLockState` (DP1-09 D14).
    // A top-up's lease changes when its call ends too, which no other signal says after a reload of the page.
    case "leaseChanged":
      if (event.lease.flow === "registration") return [keys.lockReconcile, dashpayKeys.registrationsAll];
      return event.lease.flow === "topUp" ? [keys.lockReconcile, profileKeys.stuckTopUpsAll] : [keys.lockReconcile];
    case "lockReconcileChanged":
      return [keys.lockReconcile];
    // A top-up's funding step that settled leaves the stuck list (DP1-10 D3).
    case "dispatchResolved":
      return [keys.lockReconcile, profileKeys.stuckTopUpsAll];
    // The shell's chip, bell and Contacts badge (the DashPay screens come with their tasks).
    case "dashPayNews":
      return [keys.dashpayAll, keys.wallets];
    // A contact's username lands after the first history read, and a restored send is
    // attributed after the library's DashPay pass (DP3-02 D5); a main name change moves the
    // receive reads' `user=` (DP3-03).
    case "platform":
      switch (event.change.domain) {
        case "contacts":
        case "payments":
          return [keys.dashpayAll, keys.historyAll(event.walletId), keys.txDetailAll(event.walletId)];
        // Contacts' cached profiles (display names, D4) change with the identities. The wallet
        // list's DPNS username, which names a wallet with no custom name, follows the main
        // identity's names and verification.
        case "identities":
          return [keys.dashpayAll, keys.wallets, keys.historyAll(event.walletId), keys.txDetailAll(event.walletId), keys.receiveAll(event.walletId)];
        // A registration's lock is titled by its username once the name step lands.
        case "names":
          return [keys.dashpayAll, keys.wallets, keys.historyAll(event.walletId), keys.txDetailAll(event.walletId), keys.receiveAll(event.walletId)];
        case "registration":
          return [keys.dashpayAll, keys.historyAll(event.walletId), keys.txDetailAll(event.walletId)];
        default:
          return [keys.dashpayAll];
      }
    case "coinJoin":
      return [keys.coinjoinStatus(event.walletId), keys.coinsAll(event.walletId), keys.coinjoinOthersMixing];
    // The store, the sync state or the list's voting keys changed (≤ 1 Hz, mg-engine §5). A new
    // block sends none, so the tip-derived clock and statuses go stale until the next (MG-02 D96).
    case "governance":
      return [keys.governanceAll];
    // A list, tracking, label or attached-key change (MG-10 §3.5); Platform's credits are not under it.
    case "masternodes":
      return [keys.masternodesAll];
    // A fetch, a setting, a price turning stale or expiring, mainnet opened or closed (MP-01).
    case "rates":
      return [keys.ratesAll];
    // A failed automatic backup is shown in Settings ▸ Backups; no screen reads the other notices
    // yet (the notice view comes with its task).
    case "notice":
      return event.code === "backupFailed" ? [keys.backupsAll] : [];
    // An automatic backup was written: Settings ▸ Backups lists it, and its failure row goes.
    case "backups":
      return [keys.backupsAll];
    // `newTransactions` is announced above (payments/received.ts), not read as a query.
    case "newTransactions":
    case "heldTransactionsReady":
    case "receiveAddressChanged":
    case "moveProgress":
    case "appConnectProgress":
      return [];
    default:
      return unreachable(event);
  }
}

function unreachable(event: never): never {
  throw new Error(`unhandled engine event ${JSON.stringify(event)}`);
}

/** A lock that cuts 16 flows sends a `leaseChanged` for each, and every reconciliation reads
 * `leases`, `lockStatus` and up to 128 `dispatchStatus`: one runs this long after the last of a
 * burst, and at most RECONCILE_MAX_WAIT_MS after its first event. */
/** The `platform` domains whose events move history rows' counterparties (DP3-02 D5, D25). */
const rereadsHistory = (domain: PlatformChangeName["domain"]) => domain === "contacts" || domain === "payments" || domain === "identities";

/** The txids of a `newTransactions` batch to announce (toast, bell, Receive). A payment the engine
 * learned live (the mempool, an InstantSend lock, a block near the network tip) is news whether or
 * not SPV has caught up; one the catch-up scan found is not. The engine's `catchUp` is "SPV is not
 * idle" at that moment, which a payment found in a new block can be too: so the whole batch is news
 * when the engine's own latest reading says caught up, or a caught-up wallet is a few blocks short of
 * it for ten minutes at most (`NEWS_MS`, through `nearTip` and `announceable`). A txid is named in
 * one batch only, its first sighting, so a payment seen in the mempool and then mined is announced
 * once. */
export function toAnnounce(event: Extract<AppEvent, { kind: "newTransactions" }>, nearTip: boolean): string[] {
  if (!event.catchUp || nearTip) return event.txids;
  return event.txids.filter((_, i) => event.live[i] === true);
}

/** What says something of the wallet's money or people: not looked at while a lock this page asked for is under way, and
 * read again if the wallet stays open. */
const NOT_WHILE_LOCKING: ReadonlySet<AppEvent["kind"]> = new Set(["walletLoadChanged", "balances", "historyChanged", "newTransactions", "coinJoin", "platform", "masternodes", "leaseChanged", "dispatchResolved", "dashPayNews", "governance", "backups"]);

/** The reads whose first answer decides something at once (Home's notices, a payout's button, My profile's Open Repair). */
const NOT_JOINED = ([first, second, part]: QueryKey) =>
  first === keys.payoutUnlocks("")[0] ||
  first === keys.shieldLocks("")[0] ||
  (first === keys.paymentMoves("")[0] && part === keys.paymentMoves("")[2]) ||
  (first === profileKeys.stuckTopUpsAll[0] && second === profileKeys.stuckTopUpsAll[1]);

export const RECONCILE_COALESCE_MS = 100;
export const RECONCILE_MAX_WAIT_MS = 500;

/** An event of another network than the window's (`network`, its directory name): from a session
 * the window left, as a command that ran on it finishes after a network switch. `eventsOverflowed`
 * and `rates` belong to no network, and a notice without one to none in particular. */
export function ofOtherNetwork(event: AppEvent, network: string): boolean {
  const tagged = "network" in event ? event.network : null;
  return tagged != null && tagged !== network;
}

/** What `lookup` answers, or "late" once it is no longer waited for: one without an answer does not hold up the next. */
const inTime = async <T,>(lookup: Promise<T>): Promise<T | "late"> => {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<"late">((r) => (timer = setTimeout(() => r("late"), LOOKUP_TIMEOUT_MS)));
  return Promise.race([lookup, late]).finally(() => clearTimeout(timer));
};

const oldestFirst = (runs: HeldRun[]) => runs.flatMap((r) => [...r.txids].reverse().map((txid) => ({ walletId: r.walletId, txid })));

/** Subscribes the query client to the backend's events of the window's `network` (its directory
 * name); returns the unsubscribe function. */
export async function bridgeEvents(backend: Backend, client: QueryClient, network: string): Promise<() => void> {
  // Payments already received by the bridge wait for a confirmed unlock to be looked up for the bell.
  const heldNews = new HeldNews();
  const readDashpayAgain = () => {
    readsStale(client, keys.dashpayAll);
    void client.invalidateQueries({ queryKey: keys.dashpayAll });
  };
  // Payments that arrived while a lock this page asked for was under way: announced as ever if the wallet stayed open,
  // else for the bell after the unlock, as above.
  const duringLock = new HeldNews();
  let locksBefore = 0;
  /** The bell's own payments since the gate closed, the oldest first: read again after the unlock, before any other. */
  let own: { walletId: string; txid: string }[] = [];
  /** A lock ended unknown and the status is being read. */
  let lockUnknown = false;
  const locking = () => lockAsked() || (lockUnknown && lockUnconfirmed());
  const announceOrHold = async (walletId: string, txids: string[]) => {
    const session = sessionVersion;
    await holdRefused({ walletId, txids }, session, announceReceived(backend, walletId, txids));
  };
  /** A payment whose lookup did not count waits for the next unlock, or is looked up again if the wallet is open. */
  const holdRefused = async ({ walletId, txids }: HeldRun, session: number, lookup: ReturnType<typeof announceReceived>) => {
    const answer = await lookup;
    if (disposed || session !== sessionVersion || (answer !== "stale" && answer !== "refused")) return;
    heldNews.hold(walletId, txids);
    if (answer === "refused") lockedAlready();
    else void drain();
  };
  /** The engine answers that it is locked: the gate closes until a status read says otherwise. */
  const lockedAlready = () => {
    if (!walletGateClosed()) confirmLockState(client, () => backend.lockStatus());
  };
  /** Sorts what came during a lock: for the bell alone if the wallet locked, else to be announced. */
  const settleDuringLock = () => {
    if (walletGateClosed() || lockAsked()) return;
    lockUnknown = false;
    const { runs } = duringLock.take();
    if (lockCount() !== locksBefore) heldNews.holdOlder(oldestFirst(runs));
    else left.push(...runs);
  };
  /** Payments to announce after a failed lock, the oldest first, and the ones that came since. They are looked up one after
   * the other, so the bell ends newest first. */
  let left: HeldRun[] = [];
  let announcing = false;
  const announceLeft = async () => {
    if (announcing) return;
    announcing = true;
    try {
      while (!disposed && left.length > 0) {
        if (lockAsked()) return keepLeft();
        // The bell's own from before a lock are older.
        if (!walletGateClosed() && (draining || heldNews.size > 0)) {
          await drain();
          continue;
        }
        const run = left[0];
        const session = sessionVersion;
        const lookup = announceReceived(backend, run.walletId, run.txids);
        const answer = await inTime(lookup);
        // A lock, a closed session or a removed wallet took it meanwhile.
        if (disposed || left[0] !== run) continue;
        if (answer === "refused") {
          if (lockAsked()) keepLeft();
          else heldNews.holdOlder(oldestFirst(left));
          left = [];
          return lockedAlready();
        }
        left.shift();
        if (answer === "late") void holdRefused(run, session, lookup);
      }
    } finally {
      announcing = false;
    }
  };
  /** What is left waits for the end of a lock asked for or under way, before what comes during it. */
  const keepLeft = () => {
    if (left.length === 0) return;
    if (duringLock.size === 0) locksBefore = lockCount();
    duringLock.holdOlder(oldestFirst(left));
    left = [];
  };
  let disposed = false;
  let sessionVersion = 0;
  let draining = false;
  let drained = Promise.resolve();
  const drain = () => {
    if (!draining) drained = drainHeld();
    return drained;
  };
  const drainHeld = async () => {
    draining = true;
    try {
      while (!disposed && !walletGateClosed() && heldNews.size > 0) {
        const session = sessionVersion;
        const { runs, overflowed } = heldNews.take();
        const orders = runs.map(nextLookupOrder);
        for (const [i, run] of runs.entries()) {
          const lookup = walletGateClosed() ? Promise.resolve("stale" as const) : announceReceived(backend, run.walletId, run.txids, LOOKUP_TIMEOUT_MS, false, orders[i]);
          const answer = await inTime(lookup);
          if (disposed || session !== sessionVersion) break;
          if (answer === "recorded" || answer === "failed") continue;
          if (answer === "late" && !walletGateClosed()) {
            void holdRefused(run, session, lookup);
            continue;
          }
          // Locked again: what is left waits for the next unlock.
          heldNews.holdOlder(oldestFirst(runs.slice(i)));
          if (answer === "refused") lockedAlready();
          break;
        }
        if (overflowed && !walletGateClosed()) readDashpayAgain();
      }
    } finally {
      draining = false;
    }
  };
  let pulling = false;
  let pullRequested = false;
  const removedDuringPull = new Set<string>();
  const pullHeld = async () => {
    pullRequested = true;
    if (pulling || disposed || walletGateClosed()) return;
    pulling = true;
    try {
      while (pullRequested && !disposed && !walletGateClosed()) {
        pullRequested = false;
        const session = sessionVersion;
        removedDuringPull.clear();
        const held = await backend.takeHeldTransactions?.(network).catch(() => []) ?? [];
        if (disposed || session !== sessionVersion) continue;
        for (const payment of held) {
          if (!removedDuringPull.has(payment.walletId))
            heldNews.hold(payment.walletId, [payment.txid]);
        }
        void drain();
      }
    } finally {
      pulling = false;
    }
  };
  const readNotices = async () => {
    if (walletGateClosed()) return;
    const since = lockGeneration();
    const notices = await backend.recentNotices();
    if (disposed || walletGateClosed() || since !== lockGeneration()) return;
    readExportStagingNotices(notices, network);
    readBlocksMissed(notices, network);
  };
  const stopGateEffects = subscribeWalletGate(() => {
    if (walletGateClosed()) {
      moveEventsOverflowed();
      keepLeft();
      own = [...own, ...sealReceived()];
      // It locked: what came meanwhile is newer than the bell's own.
      if (!lockUnconfirmed()) own.push(...oldestFirst(duringLock.take().runs));
    } else {
      settleDuringLock();
      // The oldest of all: put in front last.
      heldNews.holdOlder(own);
      own = [];
      void drain();
      void announceLeft();
      void pullHeld();
      void readNotices().catch(() => undefined);
    }
  });
  const stopLockEnd = subscribeLockEnd((how) => {
    if (how === "locked") return;
    if (how === "unknown") {
      lockUnknown = true;
      if (!walletGateClosed()) confirmLockState(client, () => backend.lockStatus());
      return;
    }
    if (walletGateClosed() || lockAsked()) return;
    settleDuringLock();
    void announceLeft();
    void readNotices().catch(() => undefined);
    // A first read still out may predate what came meanwhile: it is cancelled, not joined.
    void client.cancelQueries({ predicate: (q) => q.state.fetchStatus === "fetching" && NOT_JOINED(q.queryKey) }).then(readAllAgain);
  });
  const stopGate = followLockStatus(client);
  let reconcile: ReturnType<typeof setTimeout> | undefined;
  let reconcileBy = 0;
  const stopReconcile = () => {
    clearTimeout(reconcile);
    reconcile = undefined;
  };
  const readKeptAddressAgain = () => void client.invalidateQueries({ queryKey: [keys.receiveAddress("")[0]], predicate: (q) => keptWhileLocked(q.queryKey) });
  const readAllAgain = () => {
    scanHeightsStale(backend);
    readsStale(client);
    stopReconcile();
    void client.invalidateQueries({ predicate: (q) => q.queryKey[0] !== keys.network[0] });
  };
  const unsubscribe = await backend.onEvent((event) => {
    if (ofOtherNetwork(event, network)) return;
    if (event.kind === "heldTransactionsReady") {
      void pullHeld();
      return;
    }
    if (event.kind === "moveProgress") {
      recordMoveProgress(event);
      recordSendProgress(event);
      recordPlatformFundProgress(event);
      recordPlatformWithdrawalProgress(event);
      recordPlatformShieldProgress(event);
      return;
    }
    if (event.kind === "appConnectProgress") {
      recordConnectProgress(event);
      return;
    }
    if (locking() && NOT_WHILE_LOCKING.has(event.kind)) {
      if (event.kind === "newTransactions") {
        const txids = toAnnounce(event, event.catchUp && announceable(backend));
        if (duringLock.size === 0) locksBefore = lockCount();
        if (txids.length > 0) duringLock.hold(event.walletId, txids);
      }
      // The lock keeps the receiving address, and one that was paid is not offered again.
      if (event.kind === "historyChanged") readKeptAddressAgain();
      return;
    }
    // The lock is the engine's word: the gate closes before anything below reads again, and no
    // status read or lock answer from before this event counts.
    if (event.kind === "vaultLockState") {
      lockStateChanged();
      if (event.state === "locked") {
        lockUnknown = false;
        closeWalletGate(client, undefined, true);
      }
      if (event.state === "unlockedMixingOnly") {
        const history = { queryKey: keys.shieldedHistoryAll };
        void client.cancelQueries(history);
        client.setQueriesData<ShieldedActivity[] | null>(history, (rows) =>
          rows?.map(withoutPrivateDetails) ?? rows,
        );
      }
    }
    // Lost events may have held a lock: the gate closes until a status read says otherwise.
    if (event.kind === "eventsOverflowed") {
      moveEventsOverflowed();
      confirmLockState(client, () => backend.lockStatus());
    }
    if (event.kind === "walletRemoved") {
      if (pulling) removedDuringPull.add(event.walletId);
      heldNews.drop(event.walletId);
      duringLock.drop(event.walletId);
      left = left.filter((run) => run.walletId !== event.walletId);
      own = own.filter((payment) => payment.walletId !== event.walletId);
      forgetReceived(event.walletId);
      forgetUnsent(event.walletId);
      forgetScanned(event.walletId);
      walletRemoved(event.walletId);
      // A wallet added again with the same id is a restore, not the one created here.
      forgetCreatedWallet(event.walletId);
      forgetKeepFileRead(event.walletId);
      // Its Mine rows, votes and proposal previews go with it, not when the cache would let them.
      client.removeQueries({ queryKey: keys.governanceAll, predicate: (q) => q.queryKey.includes(event.walletId) });
      // Home's last figures went with its rows: a wallet added again starts without them.
      client.removeQueries({ queryKey: keys.homePools(event.walletId) });
    }
    if (event.kind === "sessionOpened" || event.kind === "sessionClosed" || (event.kind === "vaultLockState" && event.state === "noVault")) {
      sessionVersion++;
      forgetFirstPassphrase();
      heldNews.clear();
      duringLock.clear();
      left = [];
      own = [];
      forgetReceived();
      forgetUnsent();
      forgetScanned();
    }
    // What was lost may be a wallet that went and was restored.
    if (event.kind === "eventsOverflowed") forgetScanned();
    // A notice's detail can name a wallet or an asset lock: not while locked.
    if (event.kind === "notice") console.warn("engine notice", event.code, ...(walletGateClosed() || lockAsked() ? [] : [event.detail]));
    if (event.kind === "notice" && event.code === "backupFailed") showShellToast(t("settings.backups.automaticFailed.toast"));
    if (event.kind === "notice" && event.detail && !walletGateClosed() && !lockAsked() && isExportStagingNotice(event.code)) onExportStagingNotice(event.code, event.detail);
    if (event.kind === "notice" && event.code === "blocksMissed") onBlocksMissed(network);
    // The engine's own reading, as it arrives: the display's (api/syncDisplay.ts) and what decides
    // below. Not the query's, which only follows once its refetch is back.
    if (event.kind === "sessionClosed" || (event.kind === "spvStateChanged" && !event.running)) endSync(backend);
    if (event.kind === "sync") {
      feedSync(backend, event.status);
      noteScanned(backend, event.status, client.getQueryData<WalletSummary[]>(keys.wallets) ?? []);
    }
    // A payment that arrives while the app is open is announced (toast, bell, Receive); what the
    // sync found on catching up is not news (`toAnnounce`). The smoothed display never decides this.
    // A batch received while the renderer is confirming the unlock waits for confirmation.
    if (event.kind === "newTransactions") {
      const txids = toAnnounce(event, event.catchUp && announceable(backend));
      if (txids.length > 0) {
        if (walletGateClosed()) heldNews.hold(event.walletId, txids);
        else if (left.length > 0) left.push({ walletId: event.walletId, txids });
        else void announceOrHold(event.walletId, txids);
      }
    }
    // A contact request that arrives while the app runs is an OS notification on a phone.
    if (event.kind === "dashPayNews" && !walletGateClosed()) void alertDashPayNews(backend, event);
    if (event.kind === "receiveAddressChanged") readKeptAddressAgain();
    if (event.kind === "historyChanged" || (event.kind === "platform" && rereadsHistory(event.change.domain))) {
      // Refetch only the first page of each list: every history_page call re-reads the whole
      // history in the engine, and during sync events arrive up to 4 times a second (contacts
      // events in bursts, one per identity and landing name).
      client.setQueriesData<InfiniteData<HistoryRows, string | null>>({ queryKey: keys.historyAll(event.walletId) }, (d) =>
        d && d.pages.length > 1 ? { pages: d.pages.slice(0, 1), pageParams: d.pageParams.slice(0, 1) } : d,
      );
    }
    // A wallet that comes (a restore, a re-import) or goes keeps none of its receive reads: the
    // engine may hold another "Include my username in payment requests" for it now, and a
    // cached `true` would draw the name until a refetch (DP3-03b D17).
    if (event.kind === "walletCreated" || event.kind === "walletRemoved") void client.resetQueries({ queryKey: keys.receiveAll(event.walletId) });
    if (event.kind === "walletCreated" || event.kind === "walletRemoved" || event.kind === "walletLoadChanged")
      void client.resetQueries({ queryKey: keys.scanHeight(event.walletId) });
    if (event.kind === "sessionOpened" || event.kind === "sessionClosed" || event.kind === "eventsOverflowed")
      void client.resetQueries({ queryKey: keys.scanHeightAll });
    if (event.kind === "lockProgress") {
      const { progress } = event;
      // The new report shows with its `done`, never the previous lock's while a refetch runs: a
      // fetch already under way may hold the previous one, so it is dropped first.
      if (progress.kind === "done") {
        void client.cancelQueries({ queryKey: keys.lastLockReport });
        client.setQueryData(keys.lastLockReport, progress.report);
      }
      // While a lock drains, the last report is the previous lock's (useLockDrain).
      client.setQueryData(keys.lockDrain, progress.kind === "draining" ? progress : null);
    }
    if (event.kind === "masternodes" && !walletGateClosed()) {
      void client.refetchQueries({
        queryKey: mnKeys.withdrawalQuotes, type: "active",
        predicate: (query) => {
          const quote = query.state.data as MnWithdrawalQuote | undefined;
          return [quote?.ownerDestination, quote?.payoutDestination].some((destination) =>
            destination?.kind === "checking" && ["platform_behind", "unverified", "unknown_protocol"].includes(destination.reason));
        },
      }, { cancelRefetch: false });
    }
    const stale = invalidationsFor(event);
    if (stale !== "all" && stale.includes(keys.scanHeightAll)) scanHeightsStale(backend);
    if (event.kind === "balances") {
      // Home's read for the notice of an unsent payment, still out, may predate the change: its answer must not pass
      // for a new one.
      const queryKey = [...keys.paymentMoves(event.walletId), "unsent"];
      void client.cancelQueries({ queryKey, fetchStatus: "fetching" }).then(() => client.invalidateQueries({ queryKey, fetchStatus: "idle" }));
    }
    if (stale === "all") readAllAgain();
    else
      for (const queryKey of stale) {
        readsStale(client, queryKey);
        if (queryKey === keys.dashpayStatusAll)
          void client.invalidateQueries({ queryKey, predicate: (q) => withoutIdentity((q.state.data as DashPayStatus | undefined)?.kind) });
        else if (queryKey === keys.unfinishedTransfersAll)
          // Only a list that was partial is read again: sync events arrive up to 4 times a second.
          void client.invalidateQueries({ queryKey, predicate: (q) => (q.state.data as UnfinishedTransfers | null | undefined)?.complete === false });
        else if (queryKey === keys.restored) void client.invalidateQueries({ queryKey, predicate: (q) => q.state.data === true });
        else if (queryKey === keys.restoreStatus && event.kind === "sync") void client.invalidateQueries({ queryKey, predicate: (q) => q.state.data !== null });
        else if (
          (event.kind === "balances" && queryKey[0] === mnKeys.listAll[0] && queryKey[1] === "list" && queryKey[2] === event.walletId) ||
          // A first read still out may predate the change: it is cancelled, not joined.
          queryKey[0] === keys.payoutUnlocks("")[0] ||
          queryKey[0] === keys.shieldLocks("")[0] ||
          queryKey === profileKeys.stuckTopUpsAll
        )
          void client.cancelQueries({ queryKey }).then(() => client.invalidateQueries({ queryKey }));
        else if (queryKey === keys.dashpayAll) {
          void client.invalidateQueries({ queryKey });
          void client.invalidateQueries({ queryKey: keys.ownTipsAll, predicate: (q) => q.state.status === "error" }, { cancelRefetch: false });
        } else if (queryKey !== keys.lockReconcile) void client.invalidateQueries({ queryKey });
        else {
          const now = Date.now();
          if (reconcile === undefined) reconcileBy = now + RECONCILE_MAX_WAIT_MS;
          stopReconcile();
          reconcile = setTimeout(
            () => {
              reconcile = undefined;
              void client.invalidateQueries({ queryKey });
            },
            Math.min(RECONCILE_COALESCE_MS, reconcileBy - now),
          );
        }
      }
  });
  // DP1-10 D22: a top-up or a pending row's call that ended may have moved the locks, the stuck
  // fundings and the balance, and a funding left unknown sends no signal: read them again.
  const stopTopUps = onTopUpSettled(readDashpayAgain);
  // DP6-02: a withdrawal that ended moved the balance and the recent withdrawals.
  const stopWithdrawals = onWithdrawSettled(readDashpayAgain);
  // 0.1: a Platform-address move or a shielded call that ended moved the pools and Activity's rows.
  const stopMoves = onMoveSettled(readDashpayAgain);
  const stopShielded = onShieldedSettled((confirmed) => {
    // What a pass is to find of the call is known once the status is read again, which can wait for a pass.
    client.setQueriesData<ShieldedStatus | null>({ queryKey: keys.shieldedStatusAll }, (prev) => (prev && prev.active && prev.ready ? { ...prev, unseen: null } : prev));
    if (confirmed) {
      void client.cancelQueries({ queryKey: keys.shieldedStatus(confirmed.walletId) });
      client.setQueryData<ShieldedStatus | null>(keys.shieldedStatus(confirmed.walletId), (prev) =>
        // The engine has asked for the pass that finds the move's note: the status syncs until it ends.
        prev && prev.active && prev.ready ? { ...prev, balance: confirmed.balance, syncing: true } : prev,
      );
    }
    readDashpayAgain();
    // A quote read before the call may count notes it spent.
    void client.invalidateQueries({ queryKey: ["shieldedQuote"] });
  });
  // A finished transfer leaves the unfinished list and joins the Shielded balance.
  const stopRecovery = onRecoverySettled(readDashpayAgain);
  void pullHeld();
  void readNotices().catch(() => undefined);
  return () => {
    disposed = true;
    stopReconcile();
    stopGateEffects();
    stopLockEnd();
    stopGate();
    disposeConfirm();
    stopTopUps();
    stopWithdrawals();
    stopMoves();
    stopShielded();
    clearOptimisticShielded();
    stopRecovery();
    unsubscribe();
  };
}
