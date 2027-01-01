import { Fragment, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject, type WheelEvent } from "react";
import { flushSync } from "react-dom";
import { setHomeMini, setHomeTotal } from "../app/homeTop";
import type { CoinJoinStatus, Balances, NetworkInfo, NoIdentityReason, TxRow } from "../api/generated/types";
import { device } from "../app/device";
import { launchReady, mark } from "../app/startup";
import { useHomeReady } from "../app/unlockCover";
import { useLateSyncing } from "../app/lateSyncing";
import { navigate, openActivity, openPayContact, ui, useUi } from "../app/ui";
import { usePageStack } from "../app/navigation";
import { useCompact } from "../app/layout";
import { errorMessage } from "../api/errorText";
import { backupReminder, dismissBackupReminder, snoozeBackupReminder } from "../app/backupReminder";
import { usePhraseOnly } from "../app/useDeviceUnlock";
import { phraseBackupRowShown, phraseNotBackedUp, putOffPhraseBackupRow, usePhraseBackupRowState, usePhraseBackups } from "../app/phraseBackup";
import { keepHomeCardHint, readHomeCardHint, type HomeCardHint } from "../app/homeCardHint";
import { dismissJoinRow, joinRowDismissed } from "../app/homeJoinRow";
import { restoredWithBip39, showsBip39EmptyHint } from "../app/bip39Restore";
import { useStatusBarOver } from "../app/statusBar";
import { useBackend, useBalance, useDexOrders, useGiftCardPayments, useHeroSync, useHistory, useIncomingTransfers, usePendingPlatformFunds, usePlatformActivity, usePoolBalances, useShieldedHistory, useShieldedStatus, useShieldedSyncInfo, useSyncStatus, useWalletCatchUp, useWallets, type HistoryFilter, type ShieldedHold } from "../api/queries";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AmountText, DashButton, EyeIcon, NetworkCapsule, VisuallyHidden } from "../components/basics";
import { useStripFit } from "../components/adaptive";
import { VectorBadge, VectorIcon, type VectorName } from "../components/icons/vector";
import { HideSwap } from "../components/HideSwap";
import { POOL_ICON } from "../components/poolIcon";
import { historyEmptyCopy, listDisplay, optionalHistorySource, sourceGap, type ListArrival, type ListSource } from "../components/emptyStates";
import { type RowDecor, EmptyState, LoadingState, TxGroups, useLogHistoryFailure, useRowContext } from "../components/history";
import { Sheet } from "../components/sheet";
import { useContactsOwner } from "../contacts/queries";
import { dashpayKeys, useStatusInputs } from "../dashpay/queries";
import { furtherVoteCards, homeCard, homeCardPending, lookingCard, type CardActionKind } from "../dashpay/status";
import { useDisplay } from "../format/display";
import { FiatLine, ratesNote, useFiat, type Fiat } from "../fiat/rates";
import { coinJoinMoney, inCoinJoinText } from "../payments/coinJoinMoney";
import { AmountWords, ExactBalances, markAmounts } from "./ExactBalances";
import { heldLine, heldWayOutText } from "../format/heldUnfinished";
import { dexOrdersByTxid, orderShown } from "../dex/link";
import { decorateActivityRow, heldActivities, mergeActivity, pendingFundTxids, pendingShieldDispatches, platformRow, rowSource, shieldedRow, withPayoutNames, withShieldedLegs } from "../history/sourceRows";
import { moveLegRows, withoutMovePayouts } from "../history/shieldedMoves";
import { usePayoutNames } from "../history/payoutNames";
import { useShieldLocks } from "../history/shieldLocks";
import { useArrivalReads } from "../history/arrivals";
import { bandLayout, type BandSlotKind, breakdownRows, coreDetails, corePending, coreSubtitle, HERO_FIRST_READ_MS, HERO_SETTLE_MS, HERO_SYNC, heroDigits, heroSyncLine, homeBalance, syncMark, known, platformBusy, platformSubtitle, poolsAwaitingFigure, poolsUnread, POOL_ROWS, rowFigures, rowsWithFigures, shieldedDetails, type HeroSync, type HomeBalance, type Pool, type PoolReading } from "../format/homeBalance";
import { useQuietPools } from "../format/quietPools";
import { isSyncing, syncPercent, wholePercent } from "../format/sync";
import { useShownPools } from "../app/lastPools";
import { firstShownRows, withoutNames } from "../format/tx";
import { CoinJoinCard } from "./coinjoin/CoinJoinCard";
import { mixingTileSubtitle, ResumeSheetPart, ResumeTileAction, useResumeMixing } from "./coinjoin/ResumeMixing";
import { useCoinJoinStatus } from "../coinjoin/queries";
import { DashPayCard, defaultCardAction, moveToDashWallet } from "./dashpay/DashPayCard";
import { identityCardAction } from "./dashpay/MyProfile";
import { useFrequentContacts } from "./pay/contactQueries";
import { FrequentStrip } from "./pay/FrequentStrip";
import { ExportStagingBanner } from "./ExportStagingBanner";
import { focusHomeAfterDismiss, focusHomeOnceGone, ProtocolAdvisoryBanner } from "./ProtocolAdvisoryBanner";
import { RestoredBanner } from "./RestoredBanner";
import { RestoredStatePanel } from "./RestoredStatePanel";
import { UnsentPaymentNotice } from "./UnsentPaymentNotice";
import { UpgradeNoticeBanner } from "./UpgradeNoticeBanner";
import { DroppedNoticeBanner } from "./DroppedNoticeBanner";
import { KeepFileNotice } from "./KeepFileNotice";
import { UpgradeReplayNotice } from "./UpgradeReplayNotice";
import { HistoryGapNotice } from "./HistoryGapNotice";
import { KeepOnScreenNotice } from "./KeepOnScreenNotice";
import { WifiWaitNotice } from "./WifiWaitNotice";
import { OwnAddressNotice } from "./OwnAddressNotice";
import { ShieldedClosedNotice } from "./ShieldedClosedNotice";
import { usePlatformHold } from "./PlatformMoveSheet";
import { TransferSheet, useTransferPools } from "./TransferSheet";
import { PendingTransfersPart, TransferAttention, usePendingAmounts, usePendingListed } from "./UnfinishedTransfersCard";
import { RouteFinishPart, RouteSheet, useRouteFinishListed, useRouteHistory } from "./RoutePending";
import { LeavingNotices, NoticeRow, offerWaits } from "./HomeNotice";
import { markRemoved, type LeavingProps } from "../components/leavingRows";
import { withoutRouteLegs, withRoutes } from "../transfer/routePending";
import { defaultRoute, transferFor } from "../transfer/model";
import { t, useT } from "../i18n";
import { SAVED_LINKS_KEY } from "./SavedLinks";
import { ShortcutCard } from "./HomeShortcuts";

/** dash-qt's overview shows this many recent transactions; adjacent mixing rows fold into one. */
const RECENT_COUNT = 5;
/** Read enough history that a long mixing run still leaves Home its other recent rows; a run
 * longer than this reads further pages, up to `RECENT_PAGES`. */
const RECENT_READ = 100;
const RECENT_PAGES = 5;
const RECENT_FILTER: HistoryFilter = { categories: [], text: null, sort: "newestFirst" };
const POOL_INFO = {
  core: { get title() { return t("home.poolInfo.core.title"); } },
  mixing: { get title() { return t("home.poolInfo.mixing.title"); } },
  mixed: { get title() { return t("home.poolInfo.mixed.title"); } },
  shielded: { get title() { return t("home.poolInfo.shielded.title"); } },
  platform: { get title() { return t("home.poolInfo.platform.title"); } },
} as const;

function useBalanceTooltip() {
  const [hoveredId, setHoveredId] = useState<string | null>(null);
  const pending = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(pending.current), []);
  const clear = () => {
    window.clearTimeout(pending.current);
    setHoveredId(null);
  };
  const track = (target: EventTarget) => {
    if (!(target instanceof Element)) return;
    const next = target.closest(".breakdown-cell")?.getAttribute("aria-describedby") ?? null;
    window.clearTimeout(pending.current);
    if (next === hoveredId) return;
    if (!hoveredId) setHoveredId(next);
    else pending.current = window.setTimeout(() => setHoveredId(next), 200);
  };
  return { hoveredId, clear, track };
}

/** `amount` null: the read failed, shown as "—" with no unit; `undefined`: still being read. */
function BreakdownCell({ title, description, subtitle, detail, hoveredId, amount, unitName, testId, fiat, onOpen, action, icon, syncing = false, syncMark, provisional = false, masked }: { title: string; description: string; subtitle: string; detail: string; hoveredId: string | null; amount: string | null | undefined; unitName: string; testId: string; fiat: ReactNode; onOpen?: () => void; action?: ReactNode; icon: VectorName; syncing?: boolean; syncMark?: string; provisional?: boolean; masked?: { hidden: boolean; amount: string | null | undefined; subtitle: string } }) {
  const tr = useT();
  const detailId = useId();
  const [dismissed, setDismissed] = useState(false);
  const hovered = !!detail && hoveredId === detailId;
  const interactive = onOpen !== undefined;
  useEffect(() => {
    if (!hovered) return;
    const dismiss = (event: KeyboardEvent) => {
      if (event.key === "Escape") setDismissed(true);
    };
    window.addEventListener("keydown", dismiss);
    return () => window.removeEventListener("keydown", dismiss);
  }, [hovered]);
  const unknownFigure = (figure: null | undefined) => (
    <span className="breakdown-amount">
      <span aria-hidden="true">{figure === null ? "—" : "…"}</span>
      <VisuallyHidden>{figure === null ? tr("home.hero.notAvailable") : tr("home.hero.loading")}</VisuallyHidden>
    </span>
  );
  const figures = (figure: string | null | undefined, its: ReactNode) =>
    typeof figure === "string" ? (
      <>
        <AmountText className="breakdown-amount" text={figure} unitName={unitName} />
        {its}
      </>
    ) : (
      unknownFigure(figure)
    );
  const cell = (
    <div
      className="breakdown-cell"
      data-testid={testId}
      role={interactive ? "button" : undefined}
      aria-description={interactive ? description : undefined}
      aria-describedby={interactive && detail ? detailId : undefined}
      data-hovered={hovered || undefined}
      tabIndex={interactive ? 0 : undefined}
      onClick={interactive ? onOpen : undefined}
      onKeyDown={(e) => {
        if (!onOpen) return;
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          onOpen();
        }
        if (e.key === "Escape") setDismissed(true);
      }}
      data-dismissed={dismissed || undefined}
      data-syncing={syncing || undefined}
      data-provisional={provisional || undefined}
      onFocus={interactive ? () => setDismissed(false) : undefined}
      onPointerEnter={interactive ? () => setDismissed(false) : undefined}
    >
      <VectorIcon name={icon} size={22} className="compact-only breakdown-icon" />
      <span className="breakdown-title">
        {title}
        {syncing && (
          <span className="compact-only">
            <VectorIcon name="sync" size={13} className="breakdown-sync" />
            <VisuallyHidden>{syncMark ?? tr("home.hero.syncingMark")}</VisuallyHidden>
          </span>
        )}
      </span>
      {masked && (typeof amount === "string" || typeof masked.amount === "string") ? (
        <span className="breakdown-amounts">
          <HideSwap hidden={masked.hidden} layer="breakdown-amounts-layer" shown={figures(amount, fiat)} masked={figures(masked.amount, null)} />
        </span>
      ) : amount === null || amount === undefined ? (
        unknownFigure(amount)
      ) : (
        <span className="breakdown-amounts">{figures(amount, fiat)}</span>
      )}
      <span className="breakdown-subtitle">
        {masked && (subtitle || masked.subtitle) ? (
          <HideSwap hidden={masked.hidden} layer="breakdown-subtitle-layer" shown={<AmountWords text={subtitle} unitName={unitName} />} masked={<AmountWords text={masked.subtitle} unitName={unitName} />} />
        ) : (
          <AmountWords text={subtitle} unitName={unitName} />
        )}
      </span>
      {detail && (
        <span className="breakdown-tooltip" role="tooltip" id={detailId}>
          <AmountWords text={detail} unitName={unitName} />
        </span>
      )}
    </div>
  );
  // The tile opens its info sheet: its own action sits beside it, not inside it.
  if (!action) return cell;
  return (
    <div className="breakdown-slot">
      {cell}
      <div className="breakdown-action" data-testid={`${testId}-action`}>
        {action}
      </div>
    </div>
  );
}

/** The coins a dropped payment holds back, and a link to how to get them back. Shown whenever any
 * coin is held, in discreet mode too (with the amount masked). */
function HeldLine({ text, unitName, walletId, awaiting }: { text: string; unitName: string; walletId: string; awaiting: boolean }) {
  const tr = useT();
  const wallets = useWallets();
  const [open, setOpen] = useState(false);
  const textId = useId();
  // The variant depends on how many wallets are open: none is chosen before the list is read.
  const wayOut = wallets.isPending ? null : heldWayOutText(walletId, wallets.data ?? [], awaiting);
  return (
    <>
      <p className="hero-held" data-testid="hero-held">
        <span className="hero-held-text" id={textId} data-testid="hero-held-text">
          <AmountWords text={text} unitName={unitName} />
        </span>
        <DashButton variant="tintedWhite" size="small" aria-describedby={textId} data-testid="hero-held-way-out" onClick={() => setOpen(true)}>
          {tr("home.core.heldWhatCanIDo")}
        </DashButton>
      </p>
      {open && (
        <Sheet title={tr("home.core.heldWhatCanIDo")} width="small" testId="held-way-out" onClose={() => setOpen(false)}>
          {wayOut && (
            <p className="sheet-text" data-testid="held-way-out-text">
              {wayOut}
            </p>
          )}
        </Sheet>
      )}
    </>
  );
}

/** The phone's one word on syncing (the compact layout shows it in place of the hero's caption, which
 * stays the live region for assistive tech, and of the History header's percent): while this
 * wallet syncs, how far it is, with a bar, once that has lasted a second; else the caption's line. A tap opens the sync sheet. */
function HeroSyncPill({ walletId, line: now, running, percent, network }: { walletId: string; line: string; running: boolean; percent: number | null; network?: string }) {
  const tr = useT();
  const line = useLateSyncing(now, now === HERO_SYNC.syncing || now === HERO_SYNC.unknownSyncing, useBackend(), walletId);
  if (!line) return null;
  const progress = running && line === HERO_SYNC.syncing && percent !== null;
  // The line stays for a second once the sync runs, whose percentage this then is.
  const bar = progress || (now === HERO_SYNC.checking && line === now && percent !== null);
  return (
    <button type="button" className="compact-only hero-sync" data-testid="hero-sync" data-running={running || undefined} data-network={network?.toLocaleUpperCase()} onClick={() => ui.set({ dialog: "sync" })}>
      <span className="hero-sync-text">{progress ? tr("home.history.syncing", { percent: wholePercent(percent) }) : line === HERO_SYNC.syncing ? tr("home.sync.syncingShort") : line === HERO_SYNC.checking ? tr("home.sync.checkingShort") : line}</span>
      {bar && (
        <span className="hero-sync-track" aria-hidden="true">
          <span className="hero-sync-fill" style={{ inlineSize: `${Math.max(2, Math.min(100, percent))}%` }} />
        </span>
      )}
    </button>
  );
}

// When each wallet's total first waited for a balance, this run: it waits once, `HERO_SETTLE_MS` at most.
const settleStarts = new Map<string, number>();

/** Home's total waits (a skeleton, no number) while `waiting`, for at most `HERO_SETTLE_MS` per wallet
 * and run: never a number that jumps up as the last balance arrives, nor a skeleton that stays. */
function useSettling(walletId: string, waiting: boolean): boolean {
  const now = Date.now();
  if (waiting && !settleStarts.has(walletId)) settleStarts.set(walletId, now);
  const start = settleStarts.get(walletId);
  const ends = waiting && start !== undefined ? start + HERO_SETTLE_MS : null;
  const [, wake] = useState(0);
  useEffect(() => {
    if (ends === null || ends <= Date.now()) return;
    const timer = setTimeout(() => wake((n) => n + 1), ends - Date.now() + 1);
    return () => clearTimeout(timer);
  }, [ends]);
  return ends !== null && now < ends;
}

function BalanceHero({ walletId, balances, balancesPending, onKeptPending, shielded, shieldedFresh, shieldedPendingCredits, shieldedHold, shieldedSyncing, shieldedStale, platform, platformHold, coinjoin, network, hero, percent }: { walletId: string; balances: Balances | null; balancesPending: boolean; onKeptPending: (pending: boolean) => void; shielded: PoolReading; shieldedFresh: PoolReading; shieldedPendingCredits: string; shieldedHold: ShieldedHold | null; shieldedSyncing: boolean; shieldedStale: boolean; platform: PoolReading; platformHold: ReturnType<typeof usePlatformHold>; coinjoin: CoinJoinStatus | undefined; network: NetworkInfo; hero: HeroSync; percent: number | null }) {
  const tr = useT();
  const tooltip = useBalanceTooltip();
  const discreet = useUi((s) => s.discreet);
  const shown = useDisplay(network);
  const fmtFor = (masked: boolean) => (duffs: number) => (masked ? shown.masked() : shown.brief(duffs));
  const fmt = fmtFor(discreet);
  // A phone's hidden balances change figures only: its rows and captions stay with their figures
  // masked, and its price lines are emptied (as before) with their room kept, so hiding them moves
  // nothing. A window's hidden balances drop their captions.
  const hideCaptions = discreet && !shown.phone;
  // Its figures cross-fade where the phone's layout draws them.
  const compact = useCompact();
  const fades = shown.phone && compact;
  // dash-qt's `.withUnit` tooltip on amounts (UX-SPEC §5.1); none while masked.
  const full = (duffs: number) => (discreet ? undefined : shown.withUnit(duffs));
  const unit = shown.name;
  // What is on its way to Shielded or Platform: its row's caption, a quiet row shows for it, and the total
  // keeps it while it has left the Dash wallet and not reached its balance.
  const { amounts: pendingTo, present: transferTo, inFlight, inFlightTo, stalledTo } = usePendingAmounts(walletId);
  // The four routes the engine reports apart (Platform and Shielded to anywhere): out of their source, not yet in
  // their destination. Home's total keeps them and the destination says pending.
  const incomingRead = useIncomingTransfers(walletId);
  const incoming = incomingRead.data ?? [];
  const arriving = { core: 0, shielded: 0, platform: 0 };
  for (const t of incoming) arriving[t.to] += t.duffs;
  // A Shielded account that cannot be read until something else happens (a full unlock, a watch-only
  // wallet) is not said to be syncing.
  const account = useShieldedStatus(walletId).data?.account;
  const shieldedReadable = account !== "locked" && account !== "mixingOnly" && account !== "watchOnly";
  const pools = useShownPools(network.dirName, walletId, { shielded, platform }, { shielded: shieldedFresh, platform }, shieldedReadable);
  useLayoutEffect(() => onKeptPending(pools.pending), [onKeptPending, pools.pending]);
  const strip = useRef<HTMLDivElement>(null);
  useStripFit(strip, shown.phone);
  const home = balances && homeBalance(balances, pools.shielded, pools.platform, coinjoin, hero, inFlight + arriving.core + arriving.shielded + arriving.platform, shown.phone);
  const captionedFor = (masked: boolean) => markAmounts(shown.phone, fmtFor(masked));
  const captioned = captionedFor(discreet);
  const held = balances ? heldLine(balances, captioned) : "";
  // A tap on the balance hides it and shows it again, as the eye does; a phone says so under it. A
  // shortened balance's every decimal is in its pool's sheet: a balance row's, or a long press on
  // the balance where Dash is the only one.
  // The total is drawn with the Dash balance: Shielded and Platform count with their last figure, or
  // not yet. Those kept figures and what is on its way between balances are waited for briefly (one
  // second at most), so the total does not jump.
  // Not read yet is not unavailable: until the Dash balance's first read answers, the total is the
  // settling mark in the amount's own place.
  const settling = useSettling(walletId, !!home && !hero.offline && (incomingRead.isPending || pools.pending)) || balancesPending;
  // A balance still showing its figure from an earlier session (another device may have moved money
  // since): the total holds it too, so the total and that row read as not final, and the line above
  // the balance says it is syncing, for as long as that lasts. A balance not in the total yet (still
  // read for the first time on a phone, or a read that failed) makes it not final too.
  const awaitedPools = home && shown.phone ? poolsAwaitingFigure(home.pools, shieldedReadable) : [];
  const provisional = !!home && (pools.lastKnown.shielded || pools.lastKnown.platform || !!balances?.catchingUp || poolsUnread(home.pools).length > 0 || awaitedPools.length > 0);
  const toggleLabel = discreet ? tr("home.hero.show") : tr("home.hero.hide");
  const press = useRef<{ timer: ReturnType<typeof setTimeout>; fired: boolean } | null>(null);
  const endPress = () => {
    if (press.current) clearTimeout(press.current.timer);
  };
  const quiet = useQuietPools(walletId, pools);
  // A balance at zero shows only while something is on its way to or from it (main's busy rule); a pool
  // the wallet never used stays quiet on top of that unless a transfer is on its way to it.
  const busy = balances
    ? {
        core: coreDetails(balances, fmt) !== "" || arriving.core > 0,
        shielded: shieldedDetails(shieldedHold, fmt, shieldedPendingCredits) !== "" || transferTo.shielded || arriving.shielded > 0,
        platform: platformBusy(platformHold.activity.data, platformHold.activity.isError ? "failed" : platformHold.block) || transferTo.platform || arriving.platform > 0,
      }
    : {};
  const listedFor = (masked: boolean) =>
    home
      ? breakdownRows(home.pools, busy, masked, shown.phone).filter(
          (row) => !(row.pool === "platform" && quiet.platform && !transferTo.platform && !arriving.platform) && !(row.pool === "shielded" && quiet.shielded && !transferTo.shielded && !arriving.shielded),
        )
      : [];
  const listed = listedFor(discreet);
  // A phone shows no row for a balance with no figure yet; the band keeps a slot for each row still to
  // come, so one arriving moves nothing (`bandLayout`).
  const withFigures = home && shown.phone ? rowsWithFigures(listed, home.pools) : listed;
  // A phone's rows hold the whole total, each with what is on its way to it (its caption names it),
  // shown rounded half up so that they add up to the total shown. A window's rows are each
  // balance alone, shortened; its sheet has it whole.
  const extra = { core: arriving.core, shielded: inFlightTo.shielded + arriving.shielded, platform: inFlightTo.platform + arriving.platform };
  const resume = useResumeMixing(walletId, network, !!balances?.catchingUp || (hero.running && !hero.atTip));
  // One balance on a phone: its row would repeat the total, so there is none; what it has pending sits
  // under the total and opens its sheet. A Resume button keeps its row.
  const single = shown.phone && withFigures.length <= 1 && !(withFigures[0]?.pool === "mixing" && resume.resume);
  const lone: Pool = single && withFigures.length === 1 ? withFigures[0].pool : "core";
  // Each time Home is shown (a tab away and back, a page closed over it), the stack is a new one.
  const visit = usePageStack();
  // What this install already knows is decided before any slot is held: nothing is held while the
  // kept figures are read, and a balance with a kept figure (zero included) holds none.
  const band = useBand(home && balances && shown.phone && !pools.pending ? { walletId, rows: withFigures.map((row) => row.pool), awaited: awaitedPools, pools: home.pools, single, visit, shieldedReadable, stored: pools.stored } : null);
  // The rows that hold the total; a held slot's zero row or skeleton is drawn only, never counted.
  const rows = withFigures;
  const slots: { pool: Pool; kind: BandSlotKind }[] = band ? band.strip : single ? [] : rows.map((row) => ({ pool: row.pool, kind: "row" as const }));
  const placed = home && shown.phone ? rowFigures(home, rows.map((row) => row.pool), extra) : null;
  const figured = home ? rows.filter((row) => (placed ? placed.figures[row.pool] !== undefined : known(home.pools[row.pool]))) : [];
  const split = home && placed && figured.length > 0 ? shown.briefParts(home.total, figured.map((row) => placed.figures[row.pool]!)) : null;
  const parts = split ? split.parts : home ? figured.map((row) => ({ text: fmt(home.pools[row.pool] as number), duffs: shown.shownDuffs(home.pools[row.pool] as number) })) : [];
  // A phone's total is its rows as shown, added up; with no rows, the total cut down as they would be. A window's is
  // the whole total cut down, so it holds still while money is on its way between rows.
  const heroFigures = home ? (split ? split.total : { text: shown.brief(home.total), duffs: shown.shownDuffs(home.total) }) : null;
  const heroShown = heroFigures && discreet ? { text: shown.masked(), duffs: heroFigures.duffs } : heroFigures;
  // A window's cut-down total is whole on hover; a screen reader gets it as the description.
  const exactTotal = home && !shown.phone && !discreet && !settling && shown.brief(home.total) !== shown.exact(home.total) ? shown.withUnit(home.total) : null;
  const digits = heroShown ? heroDigits(heroShown.text) : null;
  const figureDigits = heroFigures ? heroDigits(heroFigures.text) : null;
  const maskDigits = heroDigits(shown.masked());
  const barTotal = heroShown && !settling ? heroShown.text : "";
  useEffect(() => setHomeTotal(barTotal, unit, walletId), [barTotal, unit, walletId]);
  useHomeReady("figures", barTotal !== "");
  const partOf = new Map(figured.map((row, i) => [row.pool, parts[i]]));
  const roomLeft = band ? band.room : 0;
  const fiat = useFiat();
  const [infoPool, setInfoPool] = useState<"core" | "mixing" | "mixed" | "shielded" | "platform" | null>(null);
  // With balances hidden, a balance's sheet has no figure to say: it opens only for what the user can do in it.
  const pendingListed = usePendingListed(walletId);
  const routeListed = useRouteFinishListed(walletId);
  const opens = (pool: Pool) => !discreet || (pool === "core" ? routeListed : pool === "mixing" ? !!home && home.pools.mixing !== "absent" : pool === "mixed" ? false : pendingListed[pool]);
  const openPool = (pool: Pool) => (opens(pool) ? () => setInfoPool(pool) : undefined);
  const closed = infoPool !== null && !opens(infoPool);
  useEffect(() => {
    if (closed) setInfoPool(null);
  }, [closed]);
  const info = infoPool ? POOL_INFO[infoPool] : null;
  const asked = useUi((s) => s.poolSheet);
  useEffect(() => {
    if (asked === null) return;
    setInfoPool(asked);
    ui.set({ poolSheet: null });
  }, [asked]);
  const syncLine = heroSyncLine(balances, hero) || (provisional ? HERO_SYNC.syncing : "");
  // A row's caption and the details behind it, in `f`'s amounts: Home's short ones, or the sheet's exact ones.
  const describe = (pool: Pool, f: (duffs: number) => string, hide = hideCaptions) => {
    const reading = home ? home.pools[pool] : "loading";
    let subtitle = "";
    let detail = "";
    if (!hide && pool === "core" && balances) subtitle = corePending(balances, f, arriving.core);
    if (!discreet && pool === "core" && balances) detail = coreDetails(balances, f);
    if (pool === "mixing" && coinjoin) subtitle = mixingTileSubtitle(resume);
    if (pool === "shielded" && known(reading)) subtitle = shieldedSyncing ? tr("home.shielded.syncing") : shieldedStale ? tr("home.shielded.stale") : subtitle;
    if (!discreet && pool === "shielded") detail = shieldedDetails(shieldedHold, shown.phone ? f : (duffs) => `${f(duffs)} ${unit}`, shieldedPendingCredits);
    if (!hide && pool === "platform" && known(reading)) {
      const status = platformHold.activity.isError ? "failed" : platformHold.block;
      subtitle = platformSubtitle(platformHold.activity.data, status);
    }
    const balance = pool === "shielded" || pool === "platform" ? pool : null;
    const reread = balance !== null && pools.lastKnown[balance];
    const rereadFailed = reread && (balance === "shielded" ? shielded : platform) === "failed";
    const uncounted = balance !== null && (reading === "loading" || reading === "failed");
    const unread = uncounted && reading === "loading" && (balance !== "shielded" || shieldedReadable);
    if (reread) subtitle = rereadFailed ? tr("home.shielded.stale") : tr("home.sync.syncing");
    const pendingAmount = balance !== null && !hide ? pendingTo[balance] + arriving[balance] : 0;
    const stalledAmount = balance !== null && !hide && placed ? stalledTo[balance] : 0;
    const transferPending = pendingAmount > 0;
    // A transfer that stopped on its way is pending too: the wallet finishes it, and its notice says what to do.
    if (transferPending || stalledAmount > 0) subtitle = tr("home.core.pending", { amount: f(pendingAmount + stalledAmount) });
    if (!hide && placed && placed.movingTo === pool && placed.moving > 0) subtitle = [subtitle, tr("home.core.moving", { amount: f(placed.moving) })].filter(Boolean).join(tr("home.core.separator"));
    return { subtitle, detail, reread, rereadFailed, uncounted, unread, transferPending };
  };
  // The lone balance's caption under the total, unless the line above the total says it already.
  const pendingFor = (masked: boolean) => {
    if (!single || !balances || (masked && !shown.phone)) return "";
    const said = lone !== "core" ? describe(lone, captionedFor(masked), false) : null;
    return lone === "core" ? coreSubtitle(balances, captionedFor(masked), "", arriving.core) : said && said.subtitle !== syncLine ? said.subtitle : "";
  };
  const singlePending = pendingFor(discreet);
  // A phone's balance sheet: the total and every balance Home shows, each whole, with its name, what
  // its figure holds and its value in the currency; the one tapped marked.
  const exactBalances = (current: Pool) => {
    const exact = markAmounts(shown.phone, (duffs: number) => shown.exact(duffs));
    const counted = rows.length > 0 ? rows : POOL_ROWS.filter((row) => row.pool === "core");
    const whole = home ? rowFigures(home, counted.map((row) => row.pool), extra) : null;
    // A slot the band draws without counting it (zero, "—", a figure the rows leave out) is listed too,
    // with what its read says; a slot still awaiting its first figure is not. The total stays Home's.
    const listed = POOL_ROWS.filter((row) => counted.some((c) => c.pool === row.pool) || slots.some((slot) => slot.pool === row.pool && slot.kind !== "room"));
    const inCoinJoin = (() => {
      const money = coinJoinMoney(coinjoin, shown.phone);
      return money?.inHomeDash ? money.duffs : 0;
    })();
    const entries = listed.map(({ pool, title }) => {
      const said = describe(pool, exact, discreet);
      const lines = [said.subtitle, pool === "core" && balances && !discreet ? coreSubtitle(balances, exact, "", arriving.core) : "", pool === "core" ? "" : said.detail, pool === "core" && inCoinJoin > 0 && !discreet ? inCoinJoinText(exact(inCoinJoin)) : ""];
      const facts = [...new Set(lines.flatMap((line) => line.split(tr("home.core.separator"))).filter(Boolean))];
      const reading = home ? home.pools[pool] : "loading";
      return { pool, title, duffs: whole?.figures[pool] ?? (known(reading) ? reading : null), failed: reading === "failed", facts: discreet ? [] : facts, current: pool === current };
    });
    return { total: home?.total ?? 0, entries, shown, fiat, discreet };
  };
  const heroSub = (masked: boolean) => {
    const pending = pendingFor(masked);
    return (
      <>
        {home && heroShown && <HeroFiat fiat={fiat} duffs={heroShown.duffs} hidden={masked} settling={settling} />}
        {pending && (!opens(lone) ? (
          <span className="hero-pending" data-testid="hero-pending">
            <AmountWords text={pending} unitName={unit} />
          </span>
        ) : (
          <button type="button" className="hero-pending" data-testid="hero-pending" onClick={() => setInfoPool(lone)}>
            <AmountWords text={pending} unitName={unit} />
          </button>
        ))}
      </>
    );
  };
  return (
    <section
      className="hero"
      data-testid="hero"
      aria-label={tr("home.hero.label")}
      data-no-strip={(!!home && slots.length === 0) || undefined}
      data-sync-running={(hero.running && syncLine === HERO_SYNC.syncing) || undefined}
      onPointerMove={(event) => tooltip.track(event.target)}
      onPointerLeave={tooltip.clear}
      onFocus={tooltip.clear}
    >
      <div className="hero-heading">
        <span className="hero-label">{tr("home.hero.label")}</span>
        {network.kind === "mainnet" ? <span className="network-capsule-slot" /> : <NetworkCapsule network={network} testId="hero-capsule" />}
        <span className="hero-caption" role="status" data-testid="hero-sync-line">
          {syncLine}
        </span>
      </div>
      <HeroSyncPill walletId={walletId} line={syncLine} running={hero.running && syncLine === HERO_SYNC.syncing} percent={percent} network={network.kind === "mainnet" ? undefined : network.kind === "devnet" ? network.dirName : tr(`network.${network.kind}`)} />
      {(home && digits) || balancesPending ? (
        <button
          type="button"
          className={settling ? "hero-amount hero-settling" : "hero-amount"}
          data-testid="hero-amount"
          data-settling={settling ? "" : undefined}
          data-provisional={provisional || undefined}
          title={toggleLabel}
          aria-description={exactTotal === null ? undefined : `${exactTotal}. ${toggleLabel}`}
          onPointerDown={(e) => {
            if (!shown.shortens || !opens(lone) || e.pointerType === "mouse") return;
            const state = { fired: false, timer: setTimeout(() => {
              state.fired = true;
              device.haptic("light");
              setInfoPool(lone);
            }, 500) };
            press.current = state;
          }}
          onPointerUp={endPress}
          onPointerLeave={endPress}
          onPointerCancel={endPress}
          onContextMenu={(e) => shown.shortens && e.preventDefault()}
          onClick={() => {
            if (press.current?.fired) {
              press.current = null;
              return;
            }
            device.haptic("selection");
            ui.set({ discreet: !ui.get().discreet });
          }}
        >
          {settling || !home || !digits ? (
            <span className="hero-skeleton" role="img" aria-label={tr("common.loading")} />
          ) : fades && figureDigits ? (
            <HideSwap hidden={discreet} shown={<AmountText text={figureDigits.major} minor={figureDigits.minor} unitName={unit} title={shown.withUnit(home.total)} />} masked={<AmountText text={maskDigits.major} minor={maskDigits.minor} unitName={unit} />} />
          ) : (
            <AmountText text={digits.major} minor={digits.minor} unitName={unit} title={full(home.total)} />
          )}
          {provisional && !settling && <VisuallyHidden>{syncMark(syncLine)}</VisuallyHidden>}
          <EyeIcon hidden={discreet} />
        </button>
      ) : (
        <div className="hero-amount hero-unknown" data-testid="hero-amount" title={tr("home.hero.unavailableTitle")}>
          <span className="amount-number">—</span>
          <span className="hero-unknown-caption">{tr("home.hero.unavailable")}</span>
        </div>
      )}
      {/* The price and what is pending share one line a phone keeps whether or not they show, so
          the first payment moves nothing under the balance. */}
      <div className="hero-sub" data-testid="hero-sub">
        {fades ? <HideSwap hidden={discreet} layer="hero-sub-layer" shown={heroSub(false)} masked={heroSub(true)} /> : heroSub(discreet)}
      </div>
      {home && balances && slots.length > 0 && (
        <div className="hero-breakdown" ref={strip} data-testid="hero-breakdown" data-action-row={(!!coinjoin && (home.pools.mixing !== "absent" || coinjoin.state !== "idle" || !!coinjoin.stopReason)) || undefined}>
          {slots.map((slot, i) => {
            const row = POOL_ROWS.find((r) => r.pool === slot.pool)!;
            if (slot.kind === "room")
              return (
                <Fragment key={slot.pool}>
                  {i > 0 && <span className="breakdown-divider" aria-hidden="true" />}
                  <RoomCell className="breakdown-room" loading />
                </Fragment>
              );
            if (slot.kind !== "row") {
              const reading = home.pools[row.pool];
              const figure = slot.kind === "zero" ? 0 : slot.kind === "figure" && known(reading) ? reading : null;
              return (
                <Fragment key={slot.pool}>
                  {i > 0 && <span className="breakdown-divider" aria-hidden="true" />}
                  <BreakdownCell
                    title={row.title}
                    description={row.subtitle}
                    subtitle=""
                    detail=""
                    hoveredId={tooltip.hoveredId}
                    amount={figure !== null ? fmtFor(discreet && !fades)(figure) : slot.kind === "failed" ? null : undefined}
                    unitName={unit}
                    testId={`breakdown-${row.pool}`}
                    icon={POOL_ICON[row.pool]}
                    fiat={figure !== null && <FiatLine fiat={fiat} duffs={shown.shownDuffs(figure)} hidden={discreet && !fades} className="breakdown-fiat" testId={`breakdown-${row.pool}-fiat`} orZero />}
                    masked={fades ? { hidden: discreet, amount: figure !== null ? shown.masked() : slot.kind === "failed" ? null : undefined, subtitle: "" } : undefined}
                    onOpen={openPool(row.pool)}
                  />
                </Fragment>
              );
            }
            const reading = home.pools[row.pool];
            const maskedCoinJoin = discreet && (row.pool === "mixing" || row.pool === "mixed");
            const { subtitle, detail, reread, rereadFailed, uncounted, unread, transferPending } = describe(row.pool, captioned);
            const part = partOf.get(row.pool);
            const lonePending = !!singlePending && row.pool === lone;
            const figureOf = (masked: boolean) => ((masked && (row.pool === "mixing" || row.pool === "mixed")) || (masked && part) ? shown.masked() : part ? part.text : reading === "failed" ? null : undefined);
            const captionOf = (masked: boolean) => (lonePending ? "" : describe(row.pool, captionedFor(masked), false).subtitle);
            return (
              <Fragment key={row.pool}>
                {i > 0 && <span className="breakdown-divider" aria-hidden="true" />}
                <BreakdownCell
                  title={row.title}
                  description={row.subtitle}
                  subtitle={fades ? captionOf(false) : shown.phone ? captionOf(discreet) : lonePending ? "" : subtitle}
                  detail={detail}
                  hoveredId={tooltip.hoveredId}
                  amount={fades ? figureOf(false) : shown.phone ? figureOf(discreet) : maskedCoinJoin || (discreet && part) ? shown.masked() : part ? part.text : reading === "failed" ? null : undefined}
                  unitName={unit}
                  testId={`breakdown-${row.pool}`}
                  icon={POOL_ICON[row.pool]}
                  syncing={(row.pool === "shielded" && known(reading) && shieldedSyncing && !transferPending) || (reread && !rereadFailed) || unread}
                  syncMark={syncMark(syncLine, !((reread && !rereadFailed) || unread))}
                  provisional={reread && !uncounted}
                  fiat={part && part.duffs > 0 && <FiatLine fiat={fiat} duffs={part.duffs} hidden={discreet && !fades} className="breakdown-fiat" testId={`breakdown-${row.pool}-fiat`} />}
                  masked={fades ? { hidden: discreet, amount: figureOf(true), subtitle: captionOf(true) } : undefined}
                  onOpen={openPool(row.pool)}
                  action={row.pool === "mixing" && resume.resume ? <ResumeTileAction r={resume} onRefused={() => setInfoPool("mixing")} /> : undefined}
                />
              </Fragment>
            );
          })}
          {Array.from({ length: roomLeft }, (_, i) => (
            <RoomCell key={`room-${i}`} className="breakdown-room" />
          ))}
        </div>
      )}
      {roomLeft > 0 && !(home && balances && slots.length > 0) && (
        <div className="hero-breakdown hero-room" data-testid="hero-room" aria-hidden="true">
          {Array.from({ length: roomLeft }, (_, i) => (
            <RoomCell key={i} />
          ))}
        </div>
      )}
      {held && balances && <HeldLine text={held} unitName={unit} walletId={walletId} awaiting={balances.heldAwaiting} />}
      {infoPool && !closed && info && (
        <Sheet title={home && shown.phone && !discreet ? tr("home.poolInfo.balances") : info.title} width="small" testId="balance-info-sheet" slideOut onClose={() => setInfoPool(null)}>
          {home && shown.phone && !discreet && <ExactBalances {...exactBalances(infoPool)} />}
          {home && !shown.phone && !discreet && (
            <p className="field-hint" data-testid="balance-info-exact">
              {tr("home.poolInfo.exact", { amount: known(home.pools[infoPool]) ? shown.withUnit(home.pools[infoPool] as number) : "—" })}
            </p>
          )}
          {infoPool === "mixing" && home && home.pools.mixing !== "absent" && <ResumeSheetPart r={resume} />}
          {infoPool === "core" && <RouteFinishPart walletId={walletId} network={network} onFinishing={() => setInfoPool(null)} />}
          {(infoPool === "shielded" || infoPool === "platform") && <PendingTransfersPart walletId={walletId} network={network} pool={infoPool} onFinishing={() => setInfoPool(null)} />}
          {!shown.phone && detailForPool(infoPool, balances, shieldedHold, shieldedPendingCredits, platformHold, fmt, unit) && (
            <p className="field-hint" data-testid="balance-info-status">
              {detailForPool(infoPool, balances, shieldedHold, shieldedPendingCredits, platformHold, fmt, unit)}
            </p>
          )}
        </Sheet>
      )}
    </section>
  );
}

function detailForPool(pool: "core" | "mixing" | "mixed" | "shielded" | "platform", balances: Balances | null, shieldedHold: ShieldedHold | null, shieldedPendingCredits: string, platformHold: ReturnType<typeof usePlatformHold>, fmt: (duffs: number) => string, unit: string): string {
  if (pool === "mixed" || pool === "mixing") return "";
  if (pool === "core") return balances ? coreDetails(balances, fmt) : "";
  if (pool === "shielded") return shieldedDetails(shieldedHold, (duffs) => `${fmt(duffs)} ${unit}`, shieldedPendingCredits);
  return platformSubtitle(platformHold.activity.data, platformHold.block);
}

/** A row's room in Home's band: a row's own build with nothing in it, so it holds a row's height. */
/** A row's room: as tall as a row, nothing in it; `loading`, a held slot whose balance is still read, draws
 * its divider and two still bars where its label and figure will be, and no words. */
function RoomCell({ className, loading = false }: { className?: string; loading?: boolean }) {
  const fill = loading ? <span className="breakdown-bar" /> : "\u00a0";
  return (
    <div className={className ? `breakdown-cell ${className}` : "breakdown-cell"} data-loading={loading || undefined} aria-hidden="true">
      <VectorIcon name={POOL_ICON.core} size={22} className="compact-only breakdown-icon" />
      <span className="breakdown-title">{fill}</span>
      <span className="breakdown-amounts">
        <span className="breakdown-amount">
          {loading && <span className="breakdown-bar breakdown-bar-centred" />}
          {fill}
        </span>
      </span>
      <span className="breakdown-subtitle">{"\u00a0"}</span>
    </div>
  );
}

/** The balances that have had a figure on Home in this run of the app, by wallet. */
const figuresSeen = new Map<string, Set<Pool>>();

/** Home's band on a phone (`bandLayout`): the balances that have awaited a figure or shown a row keep
 * their slots, and the band its height, while Home is on screen; shown again (a new `visit`: a tab
 * away and back, a page closed over it), it fits its rows anew. Hiding the balances lists the same
 * rows, so it neither takes nor leaves room. */
function useBand(input: { walletId: string; rows: Pool[]; awaited: Pool[]; pools: HomeBalance["pools"]; single: boolean; visit: unknown; shieldedReadable: boolean; stored: { shielded: boolean; platform: boolean } } | null) {
  const held = useRef(new Set<Pool>());
  const kept = useRef(0);
  const visited = useRef<unknown>(null);
  const [, refit] = useState(0);
  useLayoutEffect(
    () => () => {
      held.current = new Set();
      kept.current = 0;
      refit((n) => n + 1);
    },
    [],
  );
  if (!input) return null;
  if (input.visit !== visited.current) {
    visited.current = input.visit;
    held.current = new Set();
    kept.current = 0;
  }
  // A slot is held for a balance this install has never had a figure for, while its first read is
  // out or has failed: one with a kept figure, or one already read in this run, holds none.
  const had = figuresSeen.get(input.walletId) ?? new Set<Pool>();
  figuresSeen.set(input.walletId, had);
  for (const pool of [...input.awaited, ...poolsUnread(input.pools)]) if ((pool === "shielded" || pool === "platform") && !had.has(pool) && !input.stored[pool]) held.current.add(pool);
  for (const pool of POOL_ROWS.map((row) => row.pool)) if (known(input.pools[pool])) had.add(pool);
  // A held balance that turns out not to be this wallet's (no such command, a network or setting
  // without it) or a Shielded account found unreadable (watch-only, until a full unlock) awaits
  // nothing: its slot goes, and with it the height it held.
  for (const pool of [...held.current])
    if (input.pools[pool] === "absent" || (pool === "shielded" && !input.shieldedReadable)) {
      held.current.delete(pool);
      kept.current = 0;
    }
  // A row drawn holds its slot; one balance draws none.
  if (!input.single) for (const pool of input.rows) if (pool === "shielded" || pool === "platform") held.current.add(pool);
  const layout = bandLayout(input.rows, held.current, input.pools, input.single, kept.current);
  kept.current = layout.slots;
  return layout;
}

/** What of Home's band a phone fades as it reaches the bar: each part on its own, so none is ever
 * cut by the bar's edge. The action card under the band fades as one part with them. */
const BAND_PARTS = ".hero > .hero-heading > *, .hero > .hero-sync, .hero-amount, .hero-sub, .hero-breakdown > *, .hero-held";
/** How far before the bar's edge a part of the band starts to fade, in CSS pixels. */
const BAND_FADE_PX = 24;

/** While Home's band passes under the bar: the bar takes the band's colour at its edge
 * (`--ph-band-t`), each part of the band fades out before the edge reaches it, and once the total
 * has gone under, the bar shows it (`setHomeMini`). */
function useBandUnderBar(page: RefObject<HTMLElement | null>) {
  // The phone layout's bar, wherever it is drawn: a narrow window's too.
  const compact = useCompact();
  useLayoutEffect(() => {
    const el = page.current;
    if (!el || !compact) return;
    const root = document.documentElement;
    let frame = 0;
    const update = () => {
      frame = 0;
      const band = el.querySelector<HTMLElement>(".hero-band");
      if (!band) return;
      const edge = el.getBoundingClientRect().top;
      const box = band.getBoundingClientRect();
      const t = Math.min(1, Math.max(0, (edge - box.top) / (box.height * 0.72)));
      root.style.setProperty("--ph-band-t", t.toFixed(4));
      // How far the band's solid part reaches into the scroller: what a pull past the top shows (compact-design.css).
      const overlap = parseFloat(getComputedStyle(el).getPropertyValue("--ph-card-overlap")) || 0;
      el.style.setProperty("--ph-band-solid", `${Math.max(0, Math.floor(box.bottom - overlap - edge))}px`);
      let mini = false;
      const scrolled = Math.max(0, el.scrollTop);
      const left = Math.max(0, el.scrollHeight - el.clientHeight - scrolled);
      const card = el.querySelector<HTMLElement>('[data-testid="shortcut-card"]');
      for (const part of [...band.querySelectorAll<HTMLElement>(BAND_PARTS), ...(card ? [card] : [])]) {
        // A part that rests nearer the edge than the fade fades over the distance it has, so at rest
        // every part is whole; the card, which the end of the scroll can leave short of the edge,
        // fades only if the scroll can take it there.
        const gap = part.getBoundingClientRect().top - edge;
        const span = Math.max(1, Math.min(BAND_FADE_PX, gap + scrolled));
        const parked = part === card && gap - left >= 0;
        const opacity = scrolled === 0 || parked ? 1 : Math.min(1, Math.max(0, gap / span));
        part.style.opacity = opacity >= 1 ? "" : opacity.toFixed(3);
        // A part faded away takes no taps: nothing unseen under the bar acts.
        part.style.pointerEvents = opacity <= 0 ? "none" : "";
        if (part.classList.contains("hero-amount") && opacity <= 0) mini = true;
      }
      setHomeMini(mini);
    };
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(update);
    };
    el.addEventListener("scroll", schedule, { passive: true });
    const resized = new ResizeObserver(schedule);
    resized.observe(el);
    const redrawn = new MutationObserver(schedule);
    redrawn.observe(el, { childList: true, characterData: true, subtree: true });
    update();
    return () => {
      el.removeEventListener("scroll", schedule);
      resized.disconnect();
      redrawn.disconnect();
      cancelAnimationFrame(frame);
      root.style.removeProperty("--ph-band-t");
      el.style.removeProperty("--ph-band-solid");
      // A window widened out of the phone layout keeps its balance whole and pressable.
      for (const part of el.querySelectorAll<HTMLElement>(`${BAND_PARTS}, [data-testid="shortcut-card"]`)) {
        part.style.opacity = "";
        part.style.pointerEvents = "";
      }
      setHomeMini(false);
    };
  }, [page, compact]);
}

/** The hero's fiat line and what is said about prices (MP-01): nothing on a local test network or
 * with prices off, so the band keeps its height there. Discreet mode hides the number, not the note. */
function HeroFiat({ fiat, duffs, hidden, settling }: { fiat: Fiat; duffs: number; hidden: boolean; settling: boolean }) {
  const note = ratesNote(fiat.view);
  const text = hidden ? null : fiat.text(duffs);
  if (text === null && note === null) return null;
  return (
    <p className="hero-fiat" data-testid="hero-fiat-row">
      {text !== null && (settling ? <span className="hero-skeleton hero-skeleton-fiat" /> : <FiatLine fiat={fiat} duffs={duffs} testId="hero-fiat" />)}
      {note && (
        <span className={`hero-fiat-note is-${note.tone}`} data-testid="hero-rates-note" title={note.title}>
          {note.text}
        </span>
      )}
    </p>
  );
}

/** The join offer the user put away: it collapses out of Home. */
const REMOVED_JOIN = "home-join";

/** DP1-08: the DashPay status card (D13), none in the steady state (D2). */
function HomeDashPayCard({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  const b = useBackend();
  const { inputs, retry } = useStatusInputs(walletId, network);
  // A phone says it is looking while the status is still read, so a card or join row takes its place
  // rather than arriving; if the first read resolves to nothing, the Looking row clears without
  // leaving an empty spacer above History.
  const phone = device.info.mobile;
  const [kept, setKept] = useState(() => readHomeCardHint(network.dirName, walletId));
  const [dismissedFor, setDismissedFor] = useState<string | null>(null);
  const joinShown = dismissedFor !== walletId && !joinRowDismissed(walletId);
  // A reopened wallet with a recent discovery result can skip startup, even on a sync snapshot.
  const [absence, setAbsence] = useState<NoIdentityReason | null>();
  const read = homeCard(inputs);
  const statusPending = homeCardPending(inputs) || (absence !== undefined && inputs.syncing === true && read?.state === "notStarted");
  const [answered, setAnswered] = useState(false);
  if (!answered && !statusPending) setAnswered(true);
  const firstPending = !answered && statusPending;
  const checking = statusPending && inputs.status?.kind !== "ready";
  const current = !inputs.statusError && inputs.status?.kind === "noIdentity" ? inputs.status.reason : undefined;
  if (!checking && absence !== current) setAbsence(current);
  let card = read;
  if (checking && absence !== undefined) {
    card = homeCard({ ...inputs, status: { kind: "noIdentity", reason: absence } });
  } else if (phone && (firstPending || checking)) {
    card = firstPending && (kept === "none" || (kept !== "card" && !joinShown)) ? null : (read ?? lookingCard());
  }
  // Behind the network, as at every start, a wallet keeps what it was last seen with: the offer as it is once synced (the
  // step it opens says what to wait for), none of it on a phone where it was put away, or nothing. Only a wallet that
  // showed none of these yet (its first sync) has the card that says to wait. What a start passes through is not kept.
  if (card?.state === "joinWaiting") {
    if (kept === "join" || !joinShown) card = homeCard({ ...inputs, status: { kind: "noIdentity", reason: null } });
    else if (phone && kept === "none") card = null;
  }
  const room = useKeptRoom(phone, card !== null && (!firstPending || card.state !== "looking"), card !== null);
  // DP1-10 D8: "Buy credits" (and the voting card's Top up) opens My Profile with the top-up sheet.
  const onAction = (kind: CardActionKind) => {
    if (identityCardAction(b, walletId, inputs.main, kind, card)) return;
    return defaultCardAction(kind, retry, () => moveToDashWallet(b, walletId));
  };
  const shown: HomeCardHint | null = statusPending || inputs.statusError || inputs.mainFailed || inputs.status?.kind === "startupIncomplete" || read?.state === "joinWaiting" ? null : !read || (read.state === "join" && !joinShown) ? "none" : read.state === "join" ? "join" : "card";
  useEffect(() => {
    if (!shown) return;
    keepHomeCardHint(network.dirName, walletId, shown);
    setKept(shown);
  }, [shown, network.dirName, walletId]);
  if (!card)
    return (
      <>
        {room.mark}
        {room.spacer}
      </>
    );
  // A phone offers joining as one row it can put away, and says it is looking in a row of that same
  // build, so one becomes the other in place; the card stays a window's.
  const join = card.state === "join";
  const looking = card.state === "looking";
  return (
    <>
      {room.mark}
      <DashPayCard card={card} onAction={onAction} className={join || looking ? "regular-only" : undefined} />
      {furtherVoteCards(inputs).map((vote) => (
        <DashPayCard key={vote.title} card={vote} onAction={onAction} />
      ))}
      {looking && <HomeLookingRow title={card.title} />}
      {/* Put away, it collapses where it was; gone any other way (a card, a wallet switch), at once. */}
      <LeavingNotices list={REMOVED_JOIN} rows={join && joinShown ? [{ walletId, title: card.title }] : []} keyOf={(row) => row.walletId}>
        {(row, leave, gone) => (
        <HomeJoinRow
          leave={leave}
          onNotice={gone}
          title={row.title}
          onOpen={() => onAction("join")}
          onDismiss={() => {
            markRemoved(REMOVED_JOIN, walletId);
            dismissJoinRow(walletId);
            setDismissedFor(walletId);
            const seeAll = document.querySelector<HTMLElement>('[data-testid="history-see-all"]');
            if (seeAll) seeAll.focus();
            else requestAnimationFrame(() => focusHomeAfterDismiss());
          }}
        />
        )}
      </LeavingNotices>
    </>
  );
}

/** Holds History where it was while Home is on screen once the DashPay card above it goes (a state
 * resolved to nothing): an empty spacer takes the card's place, sized in the same layout pass so
 * nothing is drawn moved; shown again, Home lets it go. A phone only. */
function useKeptRoom(on: boolean, present: boolean, drawn = present): { mark: ReactNode; spacer: ReactNode } {
  const mark = useRef<HTMLSpanElement>(null);
  const anchor = useRef<number | null>(null);
  const tries = useRef(0);
  const [pad, setPad] = useState(0);
  useLayoutEffect(
    () => () => {
      anchor.current = null;
      tries.current = 0;
      setPad(0);
    },
    [],
  );
  useLayoutEffect(() => {
    const el = mark.current;
    if (!on || !el || typeof el.closest !== "function") return;
    const column = el.closest(".page-column");
    const history = column?.querySelector('[data-testid="history-header"]');
    if (!column || !history) return;
    const offset = history.getBoundingClientRect().top - column.getBoundingClientRect().top;
    if (present) {
      anchor.current = offset;
      tries.current = 0;
      if (pad !== 0) setPad(0);
      return;
    }
    if (drawn) return;
    // A few corrections at most: the spacer's own margins settle in one.
    const diff = anchor.current === null ? 0 : anchor.current - offset;
    if (Math.abs(diff) > 0.5 && tries.current < 3) {
      tries.current += 1;
      setPad((p) => Math.max(0, Math.round(p + diff)));
    }
  });
  return {
    mark: on && <span ref={mark} className="home-kept-mark" aria-hidden="true" />,
    spacer: pad > 0 && <div className="home-kept-room" aria-hidden="true" style={{ blockSize: pad }} />,
  };
}

/** A phone's "Looking for your DashPay account…": the join row's build, with a spinner where its
 * dismiss button is, so the row that follows (join, or nothing) keeps its height. */
function HomeLookingRow({ title }: { title: string }) {
  return (
    <div className="compact-only home-join-row card-l1" data-testid="home-looking-row">
      <div className="home-join-open" role="status">
        <VectorBadge name="person" look="tint" tone="accent" size={32} />
        <span className="home-join-title">{title}</span>
      </div>
      <span className="home-join-dismiss" aria-hidden="true">
        <span className="spinner" />
      </span>
    </div>
  );
}

function HomeJoinRow({ title, onOpen, onDismiss, leave, onNotice }: { title: string; onOpen: () => void; onDismiss: () => void; leave?: LeavingProps; onNotice?: () => void }) {
  const tr = useT();
  const collapsing = leave?.["data-collapsing"] === true;
  // Put away, it is gone once a notice comes into Home's tray: one hides it at once, even before a frame is drawn,
  // and it is never drawn again to collapse anew when that notice goes.
  useLayoutEffect(() => {
    const tray = document.querySelector('[data-testid="home-notices"]');
    if (!collapsing || !onNotice || !tray) return;
    if ([...tray.children].some((notice) => !notice.hasAttribute("data-collapsing"))) return onNotice();
    const arrivals = new MutationObserver((records) => {
      if (records.some((r) => r.addedNodes.length > 0)) flushSync(onNotice);
    });
    arrivals.observe(tray, { childList: true });
    return () => arrivals.disconnect();
  }, [collapsing]);
  return (
    <div className="compact-only home-join-row card-l1" data-testid="home-join-row" {...leave}>
      <button type="button" className="home-join-open" data-testid="home-join-open" onClick={onOpen}>
        <VectorBadge name="person" look="tint" tone="accent" size={32} />
        <span className="home-join-title">{title}</span>
        <VectorIcon name="chevronRight" size={18} className="home-join-chevron" />
      </button>
      <button type="button" className="home-join-dismiss" data-testid="home-join-dismiss" aria-label={tr("components.toast.dismiss")} onClick={onDismiss}>
        <VectorIcon name="close" size={16} />
      </button>
    </div>
  );
}

/** A wallet whose phrase was never backed up (made with "Later"), on a tablet or a computer: one quiet
 * row that opens the phrase and its check. Put away, it comes back in a day while the wallet holds funds; on an empty
 * wallet it stays away until the wallet holds funds. Security keeps the entry until the phrase is checked. */
function PhraseBackupRow({ walletId }: { walletId: string }) {
  const tr = useT();
  const b = useBackend();
  const compact = useCompact();
  const facts = usePhraseBackups();
  const wallets = useWallets();
  const balance = useBalance(walletId);
  const row = usePhraseBackupRowState(walletId);
  const funded = (balance.data?.total ?? 0) > 0;
  const now = b.now().getTime();
  const wallet = wallets.data?.find((w) => w.walletId === walletId);
  // A phone's bar holds the Back up tile instead (HomeShortcuts).
  if (compact || !phraseNotBackedUp(facts, wallet) || !phraseBackupRowShown(row, funded, now)) return null;
  const open = () => ui.set({ dialog: "recoveryPhrase", recoveryWallet: walletId, recoveryBackup: true });
  const dismiss = (
    <button type="button" className="home-join-dismiss" data-testid="home-phrase-backup-dismiss" aria-label={tr("components.toast.dismiss")} onClick={() => putOffPhraseBackupRow(walletId, funded, now)}>
      <VectorIcon name="close" size={16} />
    </button>
  );
  return (
    <section className="platform-card card-l1 transfer-attention phrase-backup" data-testid="home-phrase-backup">
      <p className="platform-card-text transfer-attention-line">
        <span className="transfer-attention-text">{tr("home.phraseBackup.title")}</span>
        <DashButton variant="tintedBlue" size="small" data-testid="home-phrase-backup-action" onClick={open}>
          {tr("home.backupReminder.backup")}
        </DashButton>
        {dismiss}
      </p>
    </section>
  );
}

function BackupReminder({ walletId }: { walletId: string }) {
  const tr = useT();
  const b = useBackend();
  const balance = useBalance(walletId);
  const wallets = useWallets();
  const [revision, setRevision] = useState(0);
  const now = Math.floor(b.now().getTime() / 1000);
  const funded = (balance.data?.total ?? 0) > 0;
  useEffect(() => {
    if (funded) backupReminder(walletId, now, true);
  }, [funded, now, walletId]);
  void revision;
  const wallet = wallets.data?.find((item) => item.walletId === walletId);
  // A phrase never backed up has its own row (PhraseBackupRow); this one is the backup file's.
  const phraseDue = phraseNotBackedUp(usePhraseBackups(), wallet);
  const compact = useCompact();
  // A phone's bar has a Back up tile for a wallet that needs the file to restore its funds (HomeShortcuts);
  // any other wallet's file backup is in Settings ▸ Backups.
  // No file is a backup of a wallet only this phone opens.
  const phraseOnly = usePhraseOnly();
  const due = !compact && phraseOnly === false && !phraseDue && !wallet?.watchOnly && wallet?.hasMnemonic !== false && backupReminder(walletId, now, funded);
  if (!due) return null;
  return (
    <section className="home-backup-reminder card-l1" data-testid="home-backup-reminder">
      <h2 className="home-backup-reminder-title">{tr("home.backupReminder.title")}</h2>
      <p className="home-backup-reminder-text">{tr("home.backupReminder.text")}</p>
      <div className="card-actions">
        <DashButton variant="filledBlue" data-testid="home-backup-reminder-open" onClick={() => navigate("settings", { settingsTab: "backups" })}>{tr("home.backupReminder.backup")}</DashButton>
        <DashButton variant="tintedGray" data-testid="home-backup-reminder-later" onClick={() => { snoozeBackupReminder(walletId, now); setRevision((n) => n + 1); }}>{tr("home.backupReminder.later")}</DashButton>
        <DashButton variant="tintedGray" data-testid="home-backup-reminder-dismiss" onClick={() => { dismissBackupReminder(walletId, now); setRevision((n) => n + 1); }}>{tr("home.backupReminder.dismiss")}</DashButton>
      </div>
    </section>
  );
}

/** The invitation the user dismissed from Home: it collapses out of Home's notices. */
const REMOVED_INVITATION = "home-invitation";

function HomeInvitationCard() {
  const tr = useT();
  const b = useBackend();
  const client = useQueryClient();
  const links = useQuery({ queryKey: SAVED_LINKS_KEY, queryFn: () => b.stashedLinks(), staleTime: 0 });
  const invitation = links.data?.filter((link) => link.kind === "invitation").toSorted((a, z) => z.stashedAt - a.stashedAt)[0];
  type Invitation = NonNullable<typeof invitation>;
  const [dismissBusy, setDismissBusy] = useState(false);
  const [dismissProblem, setDismissProblem] = useState<string | null>(null);
  const compact = useCompact();
  const dismiss = async (link: Invitation, from: Element) => {
    if (dismissBusy) return;
    setDismissBusy(true);
    setDismissProblem(null);
    try {
      await b.dismissStashedLink(link.id);
      // A phone's notice collapses as the re-read drops it (LeavingNotices), and focus is given a place on Home.
      if (compact) {
        markRemoved(REMOVED_INVITATION, link.id);
        focusHomeOnceGone(from);
      }
      void client.invalidateQueries({ queryKey: SAVED_LINKS_KEY });
      void client.invalidateQueries({ queryKey: dashpayKeys.invitation(link.id) });
    } catch (e) {
      setDismissProblem(errorMessage(e));
    } finally {
      setDismissBusy(false);
    }
  };
  const claim = (link: Invitation) => ui.set({ route: "joinDashPay", invitation: { linkId: link.id, entry: "welcome" } });
  if (compact)
    return (
      // Another saved invitation, or the join offer, takes its place at once: it collapses only when nothing does.
      <LeavingNotices list={REMOVED_INVITATION} rows={invitation ? [invitation] : []} keyOf={(link) => link.id} when={() => !invitation && !offerWaits()}>
        {(link, leave) => (
      <NoticeRow
        leave={leave}
        testId="home-invitation-card"
        icon="person"
        tone="accent"
        title={tr("home.invitation.title")}
        onOpen={() => claim(link)}
        openTestId="home-invitation-claim"
        onDismiss={(e) => void dismiss(link, e.currentTarget)}
        dismissTestId="home-invitation-dismiss"
        dismissLabel={tr("home.invitation.dismiss")}
        dismissDisabled={dismissBusy}
        problem={dismissProblem}
        problemTestId="home-invitation-error"
      />
        )}
      </LeavingNotices>
    );
  if (!invitation) return null;
  const state = "saved";
  const inviter: string | null = null;
  return (
    <section className="home-invitation-card card-l1" data-testid="home-invitation-card" data-state={state}>
      <h2 className="home-invitation-title">{tr("home.invitation.title")}</h2>
      {inviter && <p className="home-invitation-inviter">{tr("home.invitation.inviter", { name: inviter })}</p>}
      <p className="home-invitation-text">
        {tr("home.invitation.ready")}
      </p>
      {dismissProblem && <p className="form-problem" role="alert" data-testid="home-invitation-error">{dismissProblem}</p>}
      <div className="card-actions">
        <DashButton variant="filledBlue" data-testid="home-invitation-claim" onClick={() => claim(invitation)}>{tr("home.invitation.claim")}</DashButton>
        <DashButton variant="tintedGray" data-testid="home-invitation-dismiss" disabled={dismissBusy} onClick={(e) => void dismiss(invitation, e.currentTarget)}>{tr("home.invitation.dismiss")}</DashButton>
      </div>
    </section>
  );
}

/** DP3-07 D7: the main identity's frequent contacts (DP3-06's strip); a pick opens Pay with
 * that contact selected, as the contact pane's Pay does. Nothing without an owner. */
function HomeFrequent({ walletId }: { walletId: string }) {
  const { owner } = useContactsOwner(walletId);
  return owner.kind === "identity" && <HomeFrequentOf key={owner.identity} walletId={walletId} identity={owner.identity} />;
}

/** A phone's Home shows the strip from this many contacts: fewer is a card with a lone avatar. */
const PHONE_FREQUENT_MIN = 3;

function HomeFrequentOf({ walletId, identity }: { walletId: string; identity: string }) {
  const frequent = useFrequentContacts(walletId, identity);
  const compact = useCompact();
  const contacts = frequent.data ?? [];
  return (
    <FrequentStrip
      contacts={compact && contacts.length < PHONE_FREQUENT_MIN ? [] : contacts}
      testId="home-frequent"
      className="home-frequent card-l1"
      onPick={(p) => openPayContact({ walletId, identity, contact: p.contact })}
    />
  );
}

/** Recent history with nothing in it yet. Only a caught-up wallet offers Receive. */
function HistoryEmpty({ arrival, recheck, bip39Hint = false }: { arrival: ListArrival; recheck: () => void; bip39Hint?: boolean }) {
  const tr = useT();
  const compact = useCompact();
  const copy = historyEmptyCopy({ arrival, home: true });
  if (compact && arrival === "settled")
    return (
      <div className="history-empty-line" data-testid="history-empty">
        <p>{tr("home.history.none")}</p>
        {bip39Hint && <p data-testid="history-empty-bip39">{tr("home.history.bip39Restored")}</p>}
      </div>
    );
  return (
    <EmptyState
      testId={arrival === "settled" ? "history-empty" : "history-syncing"}
      art={copy.art}
      title={copy.title}
      message={copy.message}
      note={bip39Hint ? { text: tr("home.history.bip39Restored"), testId: "history-empty-bip39" } : undefined}
      action={
        copy.action && (
          <DashButton variant="filledBlue" data-testid={copy.action.testId} onClick={() => (arrival === "settled" ? navigate("receive") : recheck())}>
            {copy.action.label}
          </DashButton>
        )
      }
    />
  );
}

const WHEEL_LINE_PX = 16;

/** Pixel deltas to forward from the notices bar to the scrolling history, or `null` for pinch zoom. */
export function wheelDeltaPixels(
  e: { ctrlKey?: boolean; deltaMode: number; deltaX: number; deltaY: number },
  page: { clientHeight: number; clientWidth: number },
): { top: number; left: number } | null {
  if (e.ctrlKey) return null;
  if (e.deltaMode === 1) return { top: e.deltaY * WHEEL_LINE_PX, left: e.deltaX * WHEEL_LINE_PX };
  if (e.deltaMode === 2) return { top: e.deltaY * page.clientHeight, left: e.deltaX * page.clientWidth };
  return { top: e.deltaY, left: e.deltaX };
}

export function Overview({ walletId, network, onOpen }: { walletId: string; network: NetworkInfo; onOpen: (row: TxRow) => void }) {
  const tr = useT();
  const trezor = useWallets().data?.find((wallet) => wallet.walletId === walletId)?.trezor;
  // The blue band runs under a phone's status bar: its icons go light while Home shows.
  useStatusBarOver("light");
  const balance = useBalance(walletId);
  const pools = usePoolBalances(walletId);
  // While the kept figures are read, a phone keeps the band's rows and everything under the band
  // unseen, so each part first shows where it stays: for as long as the total waits at most
  // (HERO_SETTLE_MS), whatever the read is doing; a later answer may then move them.
  const [keptPending, setKeptPending] = useState(true);
  const [keptWaitOver, setKeptWaitOver] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setKeptWaitOver(true), HERO_SETTLE_MS);
    return () => clearTimeout(timer);
  }, []);
  const [firstReadOver, setFirstReadOver] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setFirstReadOver(true), HERO_FIRST_READ_MS);
    return () => clearTimeout(timer);
  }, []);
  const coinjoin = useCoinJoinStatus(walletId).data;
  const sync = useSyncStatus();
  const { arrival, recheck } = useWalletCatchUp(walletId);
  const hero = useHeroSync(walletId);
  const recent = useHistory(walletId, RECENT_FILTER, RECENT_READ);
  const platform = usePlatformActivity(walletId);
  const shielded = useShieldedHistory(walletId);
  const shieldedStatus = useShieldedStatus(walletId);
  // A pass is running on a ready account, such as the refresh after a confirmed move: the balance may still change.
  const shieldedSync = useShieldedSyncInfo(walletId).data;
  const shieldedSyncing = !!shieldedSync?.active && shieldedSync.established && shieldedSync.syncing;
  const shieldedStale = !!shieldedSync?.active && shieldedSync.established && !shieldedSync.syncing && shieldedSync.lastPassFailed;
  const giftCards = useGiftCardPayments(walletId);
  const dexOrdersQuery = useDexOrders(walletId, network.kind === "mainnet");
  const pendingShields = useMemo(
    () => pendingShieldDispatches(shieldedStatus.data, shieldedStatus.isError),
    [shieldedStatus.data, shieldedStatus.isError],
  );
  // A two-step payment still on its way is one pending row; its step 1 move is part of it.
  const routes = useRouteHistory(walletId);
  const extra = useMemo(() => {
    const held = heldActivities(shieldedStatus.isError ? undefined : shieldedStatus.data);
    const receipts = moveLegRows(shielded.data).receipts;
    const own = [...(platform.data ?? []).filter((a) => !receipts.has(a.id)).map((a, _, all) => platformRow(a, all)), ...(shielded.data ?? []).map((a) => shieldedRow(a, held))];
    return withRoutes(own, routes.list);
  }, [platform.data, shielded.data, shieldedStatus.data, shieldedStatus.isError, routes.key]);
  const discreet = useUi((s) => s.discreet);
  const ctx = useRowContext(network);
  const amountMask = discreet ? ctx.display.masked() : null;
  const dexOrders = useMemo(() => dexOrdersByTxid(dexOrdersQuery.data?.map((o) => orderShown(o, amountMask))), [dexOrdersQuery.data, amountMask]);
  const pages = recent.data?.pages;
  const payouts = usePayoutNames(walletId);
  const coreRows = useMemo(
    () => withPayoutNames(withShieldedLegs(pages?.flatMap((p) => p.rows) ?? [], shielded.data, shieldedStatus.data?.pendingShields), payouts.data ?? new Map()),
    [pages, shielded.data, shieldedStatus.data, payouts.data],
  );
  const more = !!recent.hasNextPage;
  const shieldLocks = useShieldLocks(walletId);
  const arrivals = useArrivalReads(walletId, shieldLocks, coreRows);
  const merged = useMemo(
    () => mergeActivity(withoutRouteLegs(withoutMovePayouts(coreRows, shielded.data), routes.list), more, extra, shieldLocks.locks, shieldLocks.pairUnlinked, arrivals),
    [coreRows, more, extra, shieldLocks, arrivals, routes.key, shielded.data],
  );
  const rows = useMemo(() => firstShownRows(merged, RECENT_COUNT, ctx.now), [merged, ctx.now]);
  const { isFetchingNextPage, isFetchNextPageError, fetchNextPage } = recent;
  const short = more && rows.length === merged.length && (pages?.length ?? 0) < RECENT_PAGES;
  useEffect(() => {
    if (short && !isFetchingNextPage && !isFetchNextPageError) void fetchNextPage();
  }, [short, isFetchingNextPage, isFetchNextPageError, fetchNextPage]);
  const fundsRead = usePendingPlatformFunds(walletId);
  const pendingFunds = useMemo(() => pendingFundTxids(fundsRead.data, fundsRead.isError), [fundsRead.data, fundsRead.isError]);
  // While balances are hidden History says what kind of payment each was, not with whom (DP3-07 D8).
  const shownRows = useMemo(() => (discreet ? rows.map(withoutNames) : rows), [discreet, rows]);
  const withoutRecipient = (decor: RowDecor | undefined) => (discreet && decor ? { title: tr("pay.route.pendingTitle") } : decor);
  const decorate = (row: TxRow) => withoutRecipient(routes.decorate(row)) ?? decorateActivityRow(row, pendingShields, dexOrders, pendingFunds, discreet ? undefined : giftCards);
  const openRow = (row: TxRow) => routes.open(row) || onOpen(row);
  const platformCount = extra.filter((r) => rowSource(r) === "platform").length;
  const shieldedCount = extra.filter((r) => rowSource(r) === "shielded").length;
  type Retryable = { error: unknown; refetch: () => unknown };
  const optional = [
    { query: platform as Retryable, source: optionalHistorySource(platform, platformCount) },
    { query: shielded as Retryable, source: optionalHistorySource(shielded, shieldedCount) },
  ].filter((x): x is { query: Retryable; source: ListSource } => x.source !== null);
  const historyList = listDisplay({
    rowCount: coreRows.length,
    pending: recent.isPending,
    failed: recent.isError,
    hasSnapshot: recent.data !== undefined,
    refreshing: recent.isFetching,
    arrival,
    extras: optional.map((x) => x.source),
  });
  useHomeReady("history", historyList.kind !== "arriving" || historyList.why !== "pending");
  const coreSource: ListSource = { pending: recent.isPending, failed: recent.isError, hasSnapshot: recent.data !== undefined, rowCount: coreRows.length };
  const gaps: Retryable[] = [...(sourceGap(coreSource) ? [recent] : []), ...optional.filter((x) => sourceGap(x.source)).map((x) => x.query)];
  useLogHistoryFailure(gaps[0]?.error);
  const retryGaps = () => {
    for (const q of gaps) void q.refetch();
  };
  const bip39Hint =
    historyList.kind === "empty" &&
    showsBip39EmptyHint(restoredWithBip39(walletId), {
      history: historyList,
      core: balance.data,
      pools: [pools.shielded, pools.platform],
      extras: optional.map((x) => x.source),
    });
  const syncing = !!sync.data && isSyncing(sync.data);
  const percent = sync.data ? syncPercent(sync.data) : null;
  const b = useBackend();
  const transfer = transferFor(b, walletId);
  const platformHold = usePlatformHold(walletId, transfer.flows.move);
  const transferPools = useTransferPools(walletId, network, platformHold);

  const scroller = useRef<HTMLDivElement>(null);
  const page = useRef<HTMLElement>(null);
  useBandUnderBar(page);
  // The page does not scroll, so a wheel over notices that cannot scroll further scrolls the history.
  const wheelPastNotices = (e: WheelEvent<HTMLDivElement>) => {
    const target = scroller.current;
    if (!target) return;
    const delta = wheelDeltaPixels(e, target);
    if (!delta) return;
    const tray = e.currentTarget;
    const room = delta.top > 0 ? tray.scrollHeight - tray.clientHeight - tray.scrollTop : tray.scrollTop;
    if (room < 1) target.scrollBy(delta);
  };

  useEffect(launchReady, []);
  // Cold start (U5): the first frame that shows the balance and history (`mark` is idempotent).
  useEffect(() => {
    if (!balance.isPending && !recent.isPending) mark("first-paint");
  }, [balance.isPending, recent.isPending]);

  const compact = useCompact();
  const shortcuts = (
    <ShortcutCard
      walletId={walletId}
      network={network}
      shieldedActive={transferPools.shielded?.active === true}
      actions={{ transfer: () => transfer.start(defaultRoute(transferPools)), shielded: () => transfer.start("coreToShielded") }}
    />
  );

  return (
    <main className="page page-overview" data-testid="page-home" data-kept-pending={(compact && keptPending && !keptWaitOver) || undefined} ref={page}>
      <h1 className="sr-only">{tr("home.title")}</h1>
      <div className="home-scroll" data-testid="home-scroll" ref={scroller}>
        <div className="hero-band" data-testid="hero-band">
          <BalanceHero
            walletId={walletId}
            balances={balance.data ?? null}
            balancesPending={balance.isPending && !firstReadOver}
            onKeptPending={setKeptPending}
            shielded={pools.shieldedDisplay ?? pools.shielded}
            shieldedFresh={pools.shielded}
            shieldedPendingCredits={pools.shieldedPendingCredits}
            shieldedHold={pools.shieldedHold}
            shieldedSyncing={shieldedSyncing || pools.shieldedEstimating}
            shieldedStale={shieldedStale}
            platform={pools.platform}
            platformHold={platformHold}
            coinjoin={coinjoin}
            network={network}
            hero={hero}
            percent={syncing ? percent : hero.checking ? (sync.raw?.checking?.percent ?? null) : null}
          />
          {!compact && shortcuts}
        </div>
        {/* A phone's card follows the band and laps over its foot by a set amount: the band keeps that
            much clear, so nothing in the hero is ever under the card, whatever the card's height. */}
        {compact && shortcuts}
        <div className="page-column">
          {!trezor && <HomeDashPayCard key={`${network.dirName}:${walletId}`} walletId={walletId} network={network} />}
          {!trezor && <TransferSheet walletId={walletId} network={network} />}
          {/* Who the wallet pays most is payment history: discreet mode hides it too (D8). */}
          {!trezor && !discreet && <HomeFrequent walletId={walletId} />}
          <div className="history-header" data-testid="history-header">
            <h2 className="history-title">{tr("home.history.title")}</h2>
            <span className="history-actions">
              {syncing && !hero.offline && percent !== null && <span className="history-syncing">{tr("home.history.syncing", { percent: wholePercent(percent) })}</span>}
              <DashButton variant="tintedBlue" size="small" className="regular-only" onClick={() => openActivity()}>
                {tr("home.history.filter")}
              </DashButton>
              {historyList.kind !== "empty" && historyList.kind !== "arriving" && <button type="button" className="compact-only history-see-all" data-testid="history-see-all" aria-label={tr("home.history.seeAll")} onClick={() => openActivity()}>
                {tr("home.history.seeAllShort")}
              </button>}
            </span>
          </div>
          {gaps.length > 0 && (
            <EmptyState
              testId="history-error"
              art={compact ? "error" : undefined}
              title={tr("home.history.failed")}
              action={
                <DashButton variant="tintedBlue" data-testid="history-retry" onClick={retryGaps}>
                  {tr("home.history.tryAgain")}
                </DashButton>
              }
            />
          )}
          {historyList.kind === "failed" ? null : historyList.kind === "arriving" && historyList.why === "pending" ? (
            <LoadingState testId="history-loading" text={tr("home.history.loading")} />
          ) : historyList.kind === "arriving" && historyList.why !== "pending" ? (
            <HistoryEmpty arrival={historyList.why} recheck={recheck} />
          ) : historyList.kind === "empty" ? (
            <HistoryEmpty arrival="settled" recheck={recheck} bip39Hint={bip39Hint} />
          ) : (
            <>
              <TxGroups rows={shownRows} ctx={ctx} onOpen={openRow} testIdPrefix="overview" decorate={decorate} />
              <div className="see-all" data-testid="see-all">
                <DashButton variant="tintedBlue" size="medium" onClick={() => openActivity()}>
                  {tr("home.history.seeAll")}
                </DashButton>
              </div>
            </>
          )}
        </div>
      </div>
      <div className="home-notices" data-testid="home-notices" onWheel={wheelPastNotices}>
        <WifiWaitNotice />
        <KeepOnScreenNotice />
        <RestoredBanner />
        <RestoredStatePanel />
        <UpgradeNoticeBanner />
        <HistoryGapNotice />
        {!trezor && <UnsentPaymentNotice walletId={walletId} />}
        {!trezor && <OwnAddressNotice walletId={walletId} />}
        {!trezor && <ShieldedClosedNotice walletId={walletId} />}
        <UpgradeReplayNotice walletId={walletId} />
        <ProtocolAdvisoryBanner network={network} />
        <HomeInvitationCard />
        <DroppedNoticeBanner walletId={walletId} network={network} />
        <KeepFileNotice />
        {!trezor && <PhraseBackupRow walletId={walletId} />}
        {!trezor && <TransferAttention walletId={walletId} network={network} />}
        {!trezor && <RouteSheet walletId={walletId} network={network} />}
        <ExportStagingBanner />
        {!trezor && <BackupReminder walletId={walletId} />}
        {!trezor && <CoinJoinCard walletId={walletId} network={network} />}
      </div>
    </main>
  );
}
