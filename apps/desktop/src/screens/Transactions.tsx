// Activity (UX-SPEC §4.9, U-03 D12/D13): search, the iOS type chips, dash-qt's date filter and
// minimum amount; List mode (day-group cards, the default) or Table mode (dash-qt's columns,
// sorted by the engine); pages of 200 records loaded as the list scrolls.

import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import type { HistorySortName, NetworkInfo, TxCategoryName, TxNote, TxRow } from "../api/generated/types";
import { useBackend, useDexOrders, useGiftCardPaymentsRead, useHistory, useLockStatus, usePendingPlatformFunds, usePlatformActivity, useShieldedHistory, useShieldedStatus, useWalletCatchUp, type HistoryFilter } from "../api/queries";
import { fileErrorText } from "../app/files";
import { useLocalDay } from "../app/localDay";
import { navigate, ui, useUi, type ActivityFilter } from "../app/ui";
import { useDebounced } from "../app/useDebounced";
import { useCompact } from "../app/layout";
import { usePageStack } from "../app/navigation";
import { t as tNow, useT } from "../i18n";
import { VectorIcon } from "../components/icons/vector";
import { SearchField } from "../components/SearchField";
import { SelectMenu } from "../components/SelectMenu";
import { ActiveFilters, FilterButton, FilterSheet, type ActiveFilter } from "./ActivityFilters";
import { DashButton, Icon } from "../components/basics";
import { TopBarEnd } from "../components/compactShell";
import { activityFiltersApplied, EMPTY, historyEmptyCopy, listDisplay, listShowsCount, optionalHistorySource, sourceGap, type ListSource } from "../components/emptyStates";
import { EmptyState, focusWhenIdle, LoadingState, TxGroups, TxTable, useLogHistoryFailure, useRowContext, type RowDecor } from "../components/history";
import { clearAlert, showAlert, showToast } from "../components/toast";
import { UNIT_LABEL, useDisplay } from "../format/display";
import { exportHistory } from "../history/exportCsv";
import { exportTax } from "../history/taxCsv";
import { TAX_CATEGORIES, taxClassOf, taxClassTitle, useTxNotes, type TaxClass } from "../history/taxCategory";
import { ExportHistorySheet, type ExportFormat } from "./ExportHistorySheet";
import { dexOrdersByTxid, orderShown } from "../dex/link";
import { RouteSheet, useRouteHistory } from "./RoutePending";
import { withoutRouteLegs, withRoutes } from "../transfer/routePending";
import { activityList, decorateActivityRow, giftCardTitle, heldActivities, pendingFundTxids, pendingShieldDispatches, platformRow, rowSource, shieldedRow, withPayoutNames, withShieldedLegs } from "../history/sourceRows";
import { moveLegRows, withoutMovePayouts } from "../history/shieldedMoves";
import { usePayoutNames } from "../history/payoutNames";
import { useShieldLocks } from "../history/shieldLocks";
import { useArrivalReads } from "../history/arrivals";
import { DATE_CHOICES, dateRange, type DateChoice } from "../format/tx";
import { Page } from "./Routes";
import { ownShieldedRows, typesSeen, useOfferedTypes } from "../history/activityTypes";
import { useCoinJoinStatus } from "../coinjoin/queries";
import { historySearchTooLong } from "../history/filter";
import { giftCardTxids } from "../history/giftCardSearch";

const PAGE_SIZE = 200;
const SEARCH_DEBOUNCE_MS = 250;

// "Shielded" lists every Shielded record alone: no Core row.
const CATEGORIES: { id: string; readonly title: string; categories: TxCategoryName[]; shielded?: true }[] = [
  { id: "all", get title() { return tNow("activity.list.categories.all"); }, categories: [] },
  { id: "sent", get title() { return tNow("activity.list.categories.sent"); }, categories: ["sent", "internalTransfer"] },
  { id: "received", get title() { return tNow("activity.list.categories.received"); }, categories: ["received"] },
  { id: "shielded", get title() { return tNow("activity.list.categories.shielded"); }, categories: [], shielded: true },
  { id: "mixing", get title() { return tNow("activity.list.categories.mixing"); }, categories: ["coinJoin"] },
  { id: "rewards", get title() { return tNow("activity.list.categories.rewards"); }, categories: ["reward"] },
];

type Mode = "list" | "table";

/** Masternodes' filter (MG-10 §1.9) over the loaded Core rows; the pages keep loading under it. */
const routeFilterTitle = (f: ActivityFilter) => (f.kind === "generated" ? tNow("activity.list.coinbaseIncome") : f.title);
function keepRow(f: ActivityFilter): (r: TxRow) => boolean {
  if (f.kind === "generated") return (r) => r.txType === "generated";
  const txids = new Set(f.txids);
  return (r) => txids.has(r.txid);
}

export function Transactions({ walletId, network, onOpen }: { walletId: string; network: NetworkInfo; onOpen: (row: TxRow) => void }) {
  const backend = useBackend();
  const t = useT();
  const [chosenMode, setMode] = useState<Mode>("list");
  // A phone shows the list: the table is the desktop's Core view, and its toggle is not drawn there.
  const compact = useCompact();
  const mode: Mode = compact ? "list" : chosenMode;
  const [sheetTypes, setSheetTypes] = useState<typeof CATEGORIES | null>(null);
  const [category, setCategory] = useState(CATEGORIES[0]);
  const [search, setSearch] = useState("");
  const [date, setDate] = useState<DateChoice>("all");
  const [minText, setMinText] = useState("");
  const [sort, setSort] = useState<HistorySortName>("newestFirst");
  const [tax, setTax] = useState<TaxClass | "all">("all");
  const filterId = useId();
  const text = useDebounced(search.trim(), SEARCH_DEBOUNCE_MS);
  const searchTooLong = historySearchTooLong(text);
  const min = useDebounced(minText.trim(), SEARCH_DEBOUNCE_MS);
  const shown = useDisplay(network);
  const parsedMin = useQuery({
    queryKey: ["parseAmount", shown.unit, min],
    queryFn: () => backend.parseAmount(min, shown.unit),
    enabled: min !== "",
    staleTime: Infinity,
  });
  const minAmount = min !== "" && typeof parsedMin.data === "number" && parsedMin.data > 0 ? parsedMin.data : undefined;
  const minError = min !== "" && parsedMin.data === null;
  // The date bounds come from the backend's clock (fixed in fixtures), taken again when the choice
  // changes and when the local day does (midnight, or the window coming back: D25).
  const clock = useCallback(() => backend.now(), [backend]);
  const day = useLocalDay(clock);
  const range = useMemo(() => dateRange(date, clock()), [date, clock, day]);
  // List mode always shows the newest first (it groups by day); Table mode sorts.
  const order = mode === "table" ? sort : "newestFirst";
  const cardsRead = useGiftCardPaymentsRead(walletId);
  const giftCards = cardsRead.data;
  const textTxids = useMemo(() => giftCardTxids(giftCards, text), [giftCards, text]);
  // Query keys are hashed structurally, so a fresh filter object per render is fine.
  const filter: HistoryFilter = { categories: category.categories, text: text || null, ...(textTxids.length > 0 ? { textTxids } : {}), sort: order, ...range, ...(minAmount ? { minAmount } : {}) };
  // "Shielded" lists Shielded's own records alone: it reads no Core page.
  const shieldedOnly = category.shielded;
  const history = useHistory(walletId, filter, PAGE_SIZE, !shieldedOnly);
  const routeFilter = useUi((s) => s.activityFilter);
  const notes = useTxNotes(walletId);
  const keepTax = (r: TxRow, n: ReadonlyMap<string, TxNote> | undefined = notes.data) => tax === "all" || taxClassOf(r, n) === tax;
  const platform = usePlatformActivity(walletId);
  const shielded = useShieldedHistory(walletId);
  const shieldedStatus = useShieldedStatus(walletId);
  const payouts = usePayoutNames(walletId);
  const coreRows = useMemo(() => {
    if (shieldedOnly) return [];
    const legs = withShieldedLegs(history.data?.pages.flatMap((p) => p.rows) ?? [], shielded.data, shieldedStatus.data?.pendingShields);
    const all = withPayoutNames(legs, payouts.data ?? new Map());
    const routed = routeFilter ? all.filter(keepRow(routeFilter)) : all;
    return tax === "all" ? routed : routed.filter((r) => keepTax(r));
  }, [shieldedOnly, history.data, routeFilter, shielded.data, shieldedStatus.data, payouts.data, tax, notes.data]);
  const dexOrdersQuery = useDexOrders(walletId, network.kind === "mainnet");
  const amountMask = useUi((s) => s.discreet) ? shown.masked() : null;
  const dexOrders = useMemo(() => dexOrdersByTxid(dexOrdersQuery.data?.map((o) => orderShown(o, amountMask))), [dexOrdersQuery.data, amountMask]);
  const pendingShields = useMemo(
    () => pendingShieldDispatches(shieldedStatus.data, shieldedStatus.isError),
    [shieldedStatus.data, shieldedStatus.isError],
  );
  const fundsRead = usePendingPlatformFunds(walletId);
  const pendingFunds = useMemo(() => pendingFundTxids(fundsRead.data, fundsRead.isError), [fundsRead.data, fundsRead.isError]);
  // A two-step payment still on its way is one pending row; its step 1 move is part of it.
  const routes = useRouteHistory(walletId);
  const decorate = (row: TxRow): RowDecor => routes.decorate(row) ?? decorateActivityRow(row, pendingShields, dexOrders, pendingFunds, giftCards);
  const storeOf = (row: TxRow) => {
    const card = giftCards?.get(row.txid);
    return card ? giftCardTitle(card, row.label) : null;
  };
  const openRow = (row: TxRow) => routes.open(row) || onOpen(row);
  // The filters only the renderer applies, over the loaded pages while the rest keep loading.
  const localFilter = routeFilter !== null || tax !== "all";
  // Platform-address and Shielded activity join the list with no search text (they have nothing to
  // search): all of it under "All", Shielded receipts under "Received", every Shielded record under
  // "Shielded"; Table mode is the Core columns.
  const listSources = mode === "list" && !text && !localFilter;
  const showAll = listSources && category.id === "all";
  const showReceipts = listSources && category.id === "received";
  const showShielded = listSources && !!shieldedOnly;
  // Shielded chosen where the view or a filter cannot show Shielded records: one card that says so.
  const shieldedHidden = !!shieldedOnly && !listSources;
  const loaded = history.data?.pages;
  // Every Platform and Shielded record, which gives an own lock its figure in every view; the list shows them only
  // under "All" (and Shielded receipts under "Received", every Shielded record under "Shielded").
  const { sources, extra, own: ownShielded } = useMemo(() => {
    const held = heldActivities(shieldedStatus.isError ? undefined : shieldedStatus.data);
    const records = shielded.data ?? [];
    const pool = records.map((record) => shieldedRow(record, held));
    // A payment the Dash wallet made to someone else's Shielded address is its Core row: not Shielded's own.
    const ownPool = ownShieldedRows(records, pool);
    // A move out of Shielded of several transitions is its one row: not its transitions' receipts too.
    const receipts = moveLegRows(shielded.data).receipts;
    const own = (platform.data ?? []).filter((a) => !receipts.has(a.id));
    const all = withRoutes([...own.map((a, _, every) => platformRow(a, every)), ...pool], routes.list);
    if (showReceipts || showShielded) {
      const picked = showShielded ? ownPool : pool.filter((row) => row.category === "received");
      return { sources: picked, extra: picked, own: ownPool };
    }
    return { sources: all, extra: showAll ? all : [], own: ownPool };
  }, [showAll, showReceipts, showShielded, platform.data, shielded.data, shieldedStatus.data, shieldedStatus.isError, routes.key]);
  // A phone offers a type once this wallet is seen to have it (activityTypes.ts); the sheet's list is
  // taken as it opens, so nothing joins it while it is open.
  const coinjoin = useCoinJoinStatus(walletId, compact && history.data !== undefined);
  const seen = useMemo(() => typesSeen(loaded?.flatMap((p) => p.rows) ?? [], ownShielded, coinjoin.data), [loaded, ownShielded, coinjoin.data]);
  const offered = useOfferedTypes(seen);
  const shieldLocks = useShieldLocks(walletId);
  const arrivals = useArrivalReads(walletId, shieldLocks, coreRows);
  // A move's payouts and a route's legs are part of their one row: not rows of their own, nor counted.
  const shownCore = useMemo(() => (showAll ? withoutRouteLegs(withoutMovePayouts(coreRows, shielded.data), routes.list) : coreRows), [showAll, coreRows, shielded.data, routes.key]);
  const hasNextPage = !shieldedOnly && !!history.hasNextPage;
  const { rows, extraShown } = useMemo(
    () => activityList(shownCore, hasNextPage, extra, { dateFrom: range.dateFrom, dateTo: range.dateTo, minAmount }, { sources, competing: shieldLocks.locks, pairUnlinked: shieldLocks.pairUnlinked, reads: arrivals }),
    [shownCore, hasNextPage, extra, sources, shieldLocks, arrivals, range.dateFrom, range.dateTo, minAmount],
  );
  const filtered = activityFiltersApplied({ categoryId: category.id, text, date, minAmount }) || localFilter;
  const routeLoading = localFilter && rows.length === 0 && hasNextPage && !history.isFetchNextPageError;
  const searchRef = useRef<HTMLInputElement>(null);
  // The sheet's filters; the empty state's Clear filters also clears the search.
  const resetFilters = () => {
    setCategory(CATEGORIES[0]);
    setDate("all");
    setMinText("");
    setTax("all");
    ui.set({ activityFilter: null });
  };
  // Shielded's records where they show: List view, with no search, tax category or masternode filter.
  const showShieldedRecords = () => {
    setMode("list");
    setSearch("");
    setTax("all");
    ui.set({ activityFilter: null });
    focusWhenIdle(searchRef);
  };
  const clearFilters = () => {
    resetFilters();
    setSearch("");
    focusWhenIdle(searchRef);
  };
  const active: ActiveFilter[] = [
    ...(category.id !== "all" ? [{ label: category.title, onRemove: () => setCategory(CATEGORIES[0]), testId: "tx-active-type" }] : []),
    ...(date !== "all" ? [{ label: DATE_CHOICES.find((c) => c.id === date)?.title ?? date, onRemove: () => setDate("all"), testId: "tx-active-date" }] : []),
    ...(minAmount ? [{ label: t("activity.list.minAmountChip", { amount: `${min} ${shown.name}` }), onRemove: () => setMinText(""), testId: "tx-active-min" }] : []),
    ...(tax !== "all" ? [{ label: taxClassTitle(tax), onRemove: () => setTax("all"), testId: "tx-active-tax" }] : []),
    ...(routeFilter
      ? [{ label: routeFilterTitle(routeFilter), onRemove: () => ui.set({ activityFilter: null }), testId: "tx-active-route", data: { "data-txids": routeFilter.kind === "txids" ? routeFilter.txids.join(",") : undefined } }]
      : []),
  ];
  const taxChoices = [{ id: "all", title: t("activity.list.allCategories") }, ...[...TAX_CATEGORIES, "internal" as const].map((c) => ({ id: c, title: taxClassTitle(c) }))];
  // The engine's own reading, not the display's hold, plus this wallet's filter checkpoint;
  // `settled` (the smoothed sync status) keeps the count footer steady across an ordinary new block.
  const { arrival, settled, recheck } = useWalletCatchUp(walletId);
  const platformCount = extraShown.filter((r) => rowSource(r) === "platform").length;
  const shieldedCount = extraShown.filter((r) => rowSource(r) === "shielded").length;
  type Retryable = { error: unknown; refetch: () => unknown };
  // A search is whole once the gift cards it may name a payment by are read. A wallet that can't open its orders
  // (watch-only, unlocked for mixing only) names no store in its list either.
  const lock = useLockStatus().data?.state;
  const searchesStores = text !== "" && !searchTooLong && (lock === "unlocked" || lock === "unencrypted");
  const cardsSource: ListSource = { pending: cardsRead.isPending, failed: cardsRead.isError && !giftCards, hasSnapshot: giftCards !== undefined, rowCount: 0 };
  const optional = showAll || showReceipts
    ? ([
        { query: platform as Retryable, source: showAll ? optionalHistorySource(platform, platformCount) : null },
        { query: shielded as Retryable, source: optionalHistorySource(shielded, shieldedCount) },
      ].filter((x): x is { query: Retryable; source: ListSource } => x.source !== null))
    : searchesStores
      ? [{ query: cardsRead as Retryable, source: cardsSource }]
      : [];
  // Under "Shielded" its history is the list's one source; a build without it lists nothing.
  const shieldedSource: ListSource = optionalHistorySource(shielded, shieldedCount) ?? { pending: false, failed: false, hasSnapshot: true, rowCount: 0 };
  const coreSource: ListSource = searchTooLong
    ? { pending: false, failed: false, hasSnapshot: true, rowCount: 0 }
    : { pending: history.isPending, failed: history.isError, hasSnapshot: history.data !== undefined, rowCount: coreRows.length, refreshing: history.isFetching };
  const historyList = listDisplay({ ...(shieldedOnly ? shieldedSource : coreSource), arrival, settled, extras: optional.map((x) => x.source) });
  const gaps: Retryable[] = shieldedOnly
    ? sourceGap(shieldedSource) ? [shielded as Retryable] : []
    : [...(sourceGap(coreSource) ? [history] : []), ...optional.filter((x) => sourceGap(x.source)).map((x) => x.query)];
  useLogHistoryFailure(gaps[0]?.error);
  const retryGaps = () => {
    for (const q of gaps) void q.refetch();
  };
  // A phone's search with no filter set says what was searched and offers to clear the search.
  const searchOnly = text !== "" && !activityFiltersApplied({ categoryId: category.id, text: "", date, minAmount }) && !localFilter;
  const emptyTitle = compact && historyList.kind === "empty" && searchOnly && [...text].length <= 64 ? t("components.empty.activitySearch.title", { query: text }) : null;
  const empty = historyList.kind === "empty" && filtered ? EMPTY.activityFiltered : historyEmptyCopy({ arrival: historyList.kind === "arriving" && historyList.why !== "pending" ? historyList.why : "settled", home: false });
  const coreTotal = shieldedOnly ? 0 : searchTooLong ? 0 : (history.data?.pages[0]?.totalMatching ?? null);
  // Every extra row the filters keep counts, loaded or not; Export is the Core history only.
  const total = localFilter ? (hasNextPage ? null : coreRows.length) : coreTotal === null ? null : coreTotal - (coreRows.length - shownCore.length) + extraShown.length;
  const ctx = useRowContext(network);

  // Export (QT-093): the records the filters select, all pages, as Dash Core's CSV or a tax format.
  const [exporting, setExporting] = useState(false);
  const [exportOpen, setExportOpen] = useState(false);
  const exportCsv = async (format: ExportFormat) => {
    const key = `history-export:${walletId}`;
    setExportOpen(false);
    setExporting(true);
    clearAlert(key);
    try {
      const path =
        format === "core"
          ? await exportHistory(backend, walletId, filter, shown.unit, backend.now())
          : await exportTax(backend, walletId, filter, format, backend.now(), keepTax);
      if (path !== null) showToast(t("activity.export.exported", { path }));
    } catch (e) {
      showAlert(t("activity.export.failed", { reason: fileErrorText(e) }), key);
    } finally {
      setExporting(false);
    }
  };

  // Load the next page when the end of the list scrolls into view. After a failed page the
  // observer stays off until the user retries, so a persistent error cannot loop.
  const sentinel = useRef<HTMLDivElement>(null);
  // "Shielded" reads no Core page: All's next-page reading and failure are not its list's.
  const isFetchingNextPage = !shieldedOnly && history.isFetchingNextPage;
  const isFetchNextPageError = !shieldedOnly && history.isFetchNextPageError;
  const { fetchNextPage } = history;
  useLogHistoryFailure(isFetchNextPageError ? history.error : null);
  useEffect(() => {
    const el = sentinel.current;
    if (!el || !hasNextPage || isFetchNextPageError) return;
    const io = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting) && !isFetchingNextPage) void fetchNextPage();
    });
    io.observe(el);
    return () => io.disconnect();
  }, [hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage]);

  // A wallet with no transactions yet already says so in the empty card. A filter that matches
  // nothing still explains why Export is off, and still counts the zero, but only once every
  // source has answered: until then the list is still arriving.
  const counted = listShowsCount(historyList, filtered);
  const exportWhy = exporting
    ? t("activity.list.exporting")
    : shieldedOnly
      ? t("activity.list.exportShielded")
      : counted && !coreTotal
        ? t("activity.list.exportEmpty")
        : routeFilter
          ? t("activity.list.exportRemoveRouteFilter")
          : null;
  const exportOff = exporting || !coreTotal || routeFilter !== null;
  const stack = usePageStack();
  const onTop = stack[stack.length - 1] === "activity";
  return (
    <Page
      route="activity"
      title={t("activity.list.title")}
      actions={
        <>
          <DashButton variant="tintedGray" size="small" data-testid="tx-export-csv" disabled={exportOff} why={exportWhy} whyId="tx-export-why" onClick={() => setExportOpen(true)}>
            {t("activity.list.exportCsv")}
          </DashButton>
          <div className="segmented" role="group" aria-label={t("activity.list.view")} data-testid="tx-mode">
            {(["list", "table"] as const).map((m) => (
              <button key={m} type="button" className="segment" aria-pressed={chosenMode === m} data-testid={`tx-mode-${m}`} onClick={() => setMode(m)}>
                {m === "list" ? t("activity.list.modeList") : t("activity.list.modeTable")}
              </button>
            ))}
          </div>
        </>
      }
    >
      {/* A phone's Export sits in the bar beside the bell, so the title row holds the title alone. */}
      {compact && onTop && (
        <TopBarEnd>
          <button
            type="button"
            className="compact-icon-button"
            aria-label={t("activity.list.exportCsv")}
            aria-haspopup="dialog"
            aria-disabled={exportOff || undefined}
            data-testid="tx-export-open"
            onClick={() => {
              if (!exportOff) setExportOpen(true);
              else if (exportWhy) showToast(exportWhy);
            }}
          >
            <VectorIcon name="fileOut" size={24} />
          </button>
        </TopBarEnd>
      )}
      <div className="tx-filter-bar" data-testid="tx-filter-bar">
        <div className="tx-filter-row">
          {compact ? (
            <SearchField ref={searchRef} className="verbatim" testId="tx-search" label={t("activity.list.search")} aria-label={t("activity.list.searchLabel")} value={search} onChange={setSearch} />
          ) : (
            <label className="search-field" data-testid="tx-search">
              <Icon id="searchMagnifyingGlass" size={16} className="search-icon" />
              <input
                ref={searchRef}
                className="verbatim"
                type="search"
                value={search}
                placeholder={t("activity.list.search")}
                aria-label={t("activity.list.searchLabel")}
                onChange={(e) => setSearch(e.target.value)}
              />
            </label>
          )}
          <FilterButton count={active.length} onOpen={() => setSheetTypes(CATEGORIES.filter((c) => offered.has(c.id) || c === category))} />
          <div className="filter-select">
            <span id={`${filterId}-date`}>{t("activity.list.date")}</span>
            <SelectMenu label={t("activity.list.date")} labelledBy={`${filterId}-date`} testId="tx-date" value={date} options={DATE_CHOICES.map((c) => ({ value: c.id, label: c.title }))} onChange={setDate} />
          </div>
          <div className="filter-select">
            <span id={`${filterId}-tax`}>{t("activity.list.taxCategory")}</span>
            <SelectMenu
              label={t("activity.list.taxCategory")}
              labelledBy={`${filterId}-tax`}
              testId="tx-tax"
              value={tax}
              options={taxChoices.map((c) => ({ value: c.id as TaxClass | "all", label: c.title }))}
              onChange={setTax}
            />
          </div>
          <label className="filter-select">
            <span>{t("activity.list.minAmountShort")}</span>
            <input
              data-testid="tx-min-amount"
              className="filter-amount"
              value={minText}
              inputMode="decimal"
              placeholder={shown.placeholder}
              aria-invalid={minError}
              aria-describedby={minError ? "tx-min-amount-error" : undefined}
              onChange={(e) => setMinText(e.target.value)}
            />
          </label>
        </div>
        <div className="tx-filter-notes">
          {exportWhy && <span className="field-hint" id="tx-export-why" data-testid="tx-export-why">{exportWhy}</span>}
          {minError && (
            <span id="tx-min-amount-error" className="field-error" data-testid="tx-min-amount-error">
              {t("activity.list.minAmountInvalid", { unit: UNIT_LABEL[shown.unit] })}
            </span>
          )}
        </div>
        <ActiveFilters filters={active} onClearAll={resetFilters} />
        <div className="filter-chips" role="group" aria-label={t("activity.list.transactionType")} data-testid="tx-categories">
          {CATEGORIES.map((c) => (
            <button
              key={c.id}
              type="button"
              aria-pressed={category === c}
              className={`filter-chip ${category === c ? "is-selected" : ""}`}
              data-testid={`tx-category-${c.id}`}
              onClick={() => setCategory(c)}
            >
              {c.title}
            </button>
          ))}
          {routeFilter && (
            <button
              type="button"
              className="filter-chip is-selected"
              aria-label={t("activity.list.removeFilter", { name: routeFilterTitle(routeFilter) })}
              data-testid="tx-route-filter"
              data-txids={routeFilter.kind === "txids" ? routeFilter.txids.join(",") : undefined}
              onClick={() => ui.set({ activityFilter: null })}
            >
              {routeFilterTitle(routeFilter)} <span aria-hidden="true">×</span>
            </button>
          )}
        </div>
      </div>
      {sheetTypes && (
        <FilterSheet
          types={sheetTypes}
          type={category.id}
          onType={(id) => setCategory(CATEGORIES.find((c) => c.id === id) ?? CATEGORIES[0])}
          dates={DATE_CHOICES}
          date={date}
          onDate={(id) => setDate(id as DateChoice)}
          taxes={taxChoices}
          tax={tax}
          onTax={(id) => setTax(id as TaxClass | "all")}
          minAmount={
            <>
              <span className="filter-sheet-amount-field">
                <input
                  data-testid="tx-filter-min"
                  className="filter-amount filter-sheet-amount"
                  value={minText}
                  inputMode="decimal"
                  enterKeyHint="done"
                  autoComplete="off"
                  placeholder={shown.placeholder}
                  aria-label={t("activity.list.minAmount")}
                  aria-invalid={minError}
                  aria-describedby={minError ? "tx-filter-min-note" : undefined}
                  onChange={(e) => setMinText(e.target.value)}
                />
                {/* The network's own unit word, as the sheet's amounts read (tDASH on testnet; A-70). */}
                <span className="filter-sheet-unit" aria-hidden="true">
                  {shown.name}
                </span>
              </span>
              {/* The line keeps its room; with no error it is not in the accessibility tree. */}
              <span id="tx-filter-min-note" className="field-error filter-sheet-note" data-testid="tx-filter-min-note" aria-hidden={!minError || undefined}>
                {minError ? t("activity.list.minAmountInvalid", { unit: shown.name }) : ""}
              </span>
            </>
          }
          moreOn={(tax !== "all" ? 1 : 0) + (minAmount ? 1 : 0)}
          moreOpen={tax !== "all" || minText.trim() !== ""}
          count={!shieldedHidden && (historyList.kind === "rows" || historyList.kind === "empty") ? total : null}
          canClear={active.length > 0}
          onClear={resetFilters}
          onClose={() => setSheetTypes(null)}
        />
      )}
      {exportOpen && (
        <ExportHistorySheet
          coreWhy={tax !== "all" ? t("activity.export.coreFiltered") : null}
          onExport={(format) => void exportCsv(format)}
          onClose={() => setExportOpen(false)}
        />
      )}
      {gaps.length > 0 && (
        <EmptyState
          testId="tx-error"
          art={compact ? "error" : undefined}
          title={t("activity.list.loadFailed")}
          action={
            <DashButton variant="tintedBlue" data-testid="tx-retry" onClick={retryGaps}>
              {t("app.tryAgain")}
            </DashButton>
          }
        />
      )}
      {shieldedHidden ? (
        <EmptyState
          testId="tx-shielded-hidden"
          art={EMPTY.activityFiltered.art}
          title={t("activity.list.shieldedHidden")}
          action={
            <DashButton variant="filledBlue" data-testid="tx-show-shielded" onClick={showShieldedRecords}>
              {t("activity.list.showShielded")}
            </DashButton>
          }
        />
      ) : historyList.kind === "arriving" && historyList.why === "pending" ? (
        <LoadingState testId="tx-loading" text={t("activity.list.loading")} />
      ) : routeLoading ? (
        <LoadingState testId="tx-loading" text={t("activity.list.loading")} />
      ) : historyList.kind === "rows" && mode === "list" ? (
        <div data-testid="tx-list">
          <TxGroups rows={rows} ctx={ctx} onOpen={openRow} testIdPrefix="tx" decorate={decorate} />
        </div>
      ) : historyList.kind === "rows" ? (
        <TxTable rows={rows} ctx={ctx} onOpen={openRow} sort={sort} onSort={setSort} party={storeOf} />
      ) : historyList.kind === "failed" ? null : (
        <EmptyState
          testId={historyList.kind === "empty" ? "tx-empty" : "tx-syncing"}
          art={empty.art}
          title={emptyTitle ?? empty.title}
          action={
            empty.action && (
              <DashButton variant="filledBlue" data-testid={empty.action.testId} onClick={() => (historyList.kind !== "empty" ? recheck() : filtered ? clearFilters() : navigate("receive"))}>
                {emptyTitle ? t("components.empty.action.clearSearch") : empty.action.label}
              </DashButton>
            )
          }
        />
      )}
      <RouteSheet walletId={walletId} network={network} />
      <div ref={sentinel} className="tx-sentinel">
        {isFetchingNextPage && <LoadingState testId="tx-loading-more" text={t("activity.list.loadingMore")} />}
        {isFetchNextPageError && !isFetchingNextPage && (
          <p key={history.errorUpdateCount} className="tx-more-error" role="alert">
            {t("activity.list.loadMoreFailed")}{" "}
            <DashButton variant="tintedBlue" size="small" onClick={() => void fetchNextPage()}>
              {t("app.tryAgain")}
            </DashButton>
          </p>
        )}
      </div>
      {/* A phone counts only what the list does not already say: not none (the empty card says so), not one row. */}
      {total !== null && counted && !shieldedHidden && !(compact && total < 2) && (
        <footer className="tx-footer" data-testid="tx-footer">
          {t("activity.list.countFooter", { count: total })}
        </footer>
      )}
    </Page>
  );
}
