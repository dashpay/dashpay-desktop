// Masternodes ▸ Governance (MG-09, UX-SPEC §4.25.1, §4.25.3): the clock and budget cards, the
// proposal list with search, filters and sort, the detail pane, and Mine. MG-11 adds the tab bar
// with Username voting (NamesTab.tsx, MG-11 D1); MG-10 adds My masternodes to it and keeps the
// open tab in the saved settings (MG-10 D1). The sheets
// (vote, create, numbers) live here, so a list that changes under an open sheet (a filter, a
// re-sort, a resync) keeps it (D31).

import { useId, useMemo, useState } from "react";
import { errorMessage } from "../../api/errorText";
import type { GovernanceInfo, MasternodesTab, NetworkInfo, ProposalRow, VotingMasternode, WalletSummary } from "../../api/generated/types";
import { useBackend } from "../../api/queries";
import { useLaunch } from "../../app/App";
import { useCompact } from "../../app/layout";
import { ui, useUi } from "../../app/ui";
import { useDebounced } from "../../app/useDebounced";
import { AmountText, DashButton, drawsGlyph, Icon } from "../../components/basics";
import { DetailPane } from "../../components/DetailPane";
import { EmptyState, LoadingState } from "../../components/history";
import { SelectMenu } from "../../components/SelectMenu";
import { showToast } from "../../components/toast";
import { useDisplay, type Display } from "../../format/display";
import {
  budgetView,
  clockView,
  createdToast,
  governanceErrorText,
  GovText,
  isEnded,
  listState,
  needsMyVote,
  paymentsSuffix,
  sortRows,
  SORTS,
  statusChip,
  marginText,
  youSummary,
  type ListFilter,
  type SortOrder,
} from "../../governance/model";
import { useGovernanceByDefault, useGovernanceInfo, useGovernanceRefresh, useGovernanceSyncState, useMyProposals, useProposals, useTurnOnGovernance, useVotingByProposal } from "../../governance/queries";
import { useT } from "../../i18n";
import { savePrefs } from "../../settings/prefs";
import { Page, Tabs, type Tab } from "../Routes";
import { MoreMenu, Notice, StatusChip, useNowSecs, VoteBar } from "./common";
import { CreateProposalSheet } from "./CreateProposalSheet";
import { MineList } from "./Mine";
import { MyMasternodes, type MasternodesFlow, WATCH_ONLY_NOTICE_ID } from "./MyMasternodes";
import { RegisterSheet } from "./RegisterSheet";
import type { ProTxOperation } from "../../api/generated/types";
import { NamesTab } from "./NamesTab";
import { NumbersSheet } from "./NumbersSheet";
import { ProposalPane } from "./ProposalPane";
import { SharedSessionSheet, SharedStartSheet, type OpenSession } from "./Shared";
import { VoteSheet } from "./VoteSheet";

const SEARCH_DEBOUNCE_MS = 200;


export function MasternodesPage({ wallet, network }: { wallet: WalletSummary; network: NetworkInfo }) {
  const t = useT();
  const compact = useCompact();
  useGovernanceByDefault(network.dirName);
  const backend = useBackend();
  const launch = useLaunch();
  const tabs: Tab<MasternodesTab>[] = [
    { id: "myMasternodes", title: t("masternodes.myMasternodes.tab") },
    { id: "governance", title: t("masternodes.governance.tab") },
    { id: "names", title: t("masternodes.names.tab") },
  ];
  const saved = useUi((s) => s.prefs.masternodesTab);
  // Shown at once; the setting follows (a failed save keeps the page on the chosen tab this time).
  const [tab, setShownTab] = useState<MasternodesTab>(saved);
  const setTab = (t: MasternodesTab) => {
    setShownTab(t);
    void savePrefs(backend, launch, { masternodesTab: t }).catch(() => undefined);
  };
  const [showEnded, setShowEnded] = useState(false);
  const [filter, setFilter] = useState<ListFilter>("all");
  const [sheet, setSheet] = useState<"create" | "numbers" | null>(null);
  const [tracking, setTracking] = useState(false);
  const [flow, setFlow] = useState<MasternodesFlow | null>(null);
  /** The registration wizard: new, or reopened at Prove on a saved External registration. */
  const [register, setRegister] = useState<{ resume?: ProTxOperation } | null>(null);
  /** The proposal the vote sheet is open on, as it was when Vote was pressed. */
  const [voteOn, setVoteOn] = useState<ProposalRow | null>(null);
  const [shared, setShared] = useState<OpenSession | "start" | null>(null);
  const walletId = wallet.walletId;
  const sync = useGovernanceSyncState();
  const info = useGovernanceInfo();
  const mine = useMyProposals(walletId);
  const { turnOn, busy: turningOn } = useTurnOnGovernance(network.dirName);
  const refresh = useGovernanceRefresh();
  const shown = useDisplay(network);
  const state = sync.data ? listState(sync.data) : null;
  // Once a run reached `synced` the engine keeps answering reads, so a later resync or a lost
  // peer keeps the list under its notice (D36).
  const listed = state?.kind === "ready" || (state !== null && state.kind !== "disabled" && sync.data?.lastSyncedAt != null);

  // Without the list (governance off, syncing or failed) Mine still shows below (D32).
  const mineBelow = (mine.data?.length ?? 0) > 0 && <MineList walletId={walletId} network={network} mine={mine.data!} heading />;
  let body;
  if (sync.isPending || info.isPending) body = <LoadingState testId="governance-loading" text={t("masternodes.governance.page.loading")} />;
  else if (sync.isError || info.isError) {
    const error = sync.error ?? info.error;
    body = <EmptyState testId="governance-error" title={t("masternodes.governance.page.readFailed")} message={governanceErrorText(error) ?? errorMessage(error)} />;
  } else if (state?.kind === "disabled")
    body = (
      <>
        <Notice
          tone="info"
          testId="governance-disabled"
          action={
            <DashButton variant="filledBlue" size="small" data-testid="governance-turn-on" disabled={turningOn} onClick={turnOn}>
              {GovText.turnOn}
            </DashButton>
          }
        >
          <strong>{GovText.disabled}</strong>
        </Notice>
        {mineBelow}
      </>
    );
  else
    body = (
      <>
        <ClockCard info={info.data!} shown={shown} synced={listed} />
        {wallet.watchOnly && (
          <Notice tone="info" testId="governance-notice-watch-only">
            <strong>{GovText.watchOnly}</strong> {GovText.watchOnlyText}
          </Notice>
        )}
        {state?.kind === "syncing" && (
          <section className="card-l1 mg-loading" data-testid="governance-syncing">
            <LoadingState testId="governance-syncing-progress" text={t("masternodes.governance.sync.loading", { line: state.line })} />
          </section>
        )}
        {state?.kind === "failed" && (
          <Notice
            tone="warning"
            testId="governance-failed"
            action={
              <DashButton
                variant="filledBlue"
                size="small"
                data-testid="governance-retry"
                onClick={() => void backend.governanceResync().catch(() => undefined).then(() => refresh())}
              >
                {GovText.tryAgain}
              </DashButton>
            }
          >
            {state.text}
          </Notice>
        )}
        {listed ? (
          <ProposalsView wallet={wallet} network={network} info={info.data!} showEnded={showEnded} filter={filter} setFilter={setFilter} onVote={setVoteOn} />
        ) : (
          mineBelow
        )}
      </>
    );

  let actions;
  if (tab === "myMasternodes") {
    actions = (
      <>
        <MoreMenu
          testId="mn-page-more"
          items={[
            { id: "track", title: t("masternodes.myMasternodes.track.menu"), onSelect: () => setTracking(true) },
            { id: "import", title: t("masternodes.myMasternodes.importKeys.menu"), onSelect: () => setFlow("import") },
            ...(wallet.watchOnly ? [] : [{ id: "withdrawAll", title: t("masternodes.withdrawAll.menu"), onSelect: () => setFlow("withdrawAll") }]),
            { id: "keys", title: t("masternodes.keys.open"), onSelect: () => ui.set({ dialog: "mnKeys", mnKeysRole: null }) },
            ...(wallet.watchOnly ? [] : [{ id: "shared", title: t("masternodes.shared.headerButton"), onSelect: () => setShared("start"), compactOnly: true }]),
          ]}
        />
        <DashButton
          variant="filledBlue"
          size="small"
          data-testid="mn-set-up"
          disabled={wallet.watchOnly}
          why={wallet.watchOnly ? t("masternodes.register.watchOnly") : undefined}
          whyId={wallet.watchOnly ? WATCH_ONLY_NOTICE_ID : undefined}
          onClick={() => setRegister({})}
        >
          {t("masternodes.register.setUp")}
        </DashButton>
        {!wallet.watchOnly && (
          <DashButton variant="tintedBlue" size="small" data-testid="mn-shared" onClick={() => setShared("start")}>
            {t("masternodes.shared.headerButton")}
          </DashButton>
        )}
      </>
    );
  } else if (tab === "governance") {
    actions = (
      <>
        <MoreMenu
          testId="governance-more"
          items={[
            { id: "ended", title: showEnded ? GovText.hideEnded : GovText.showEnded, onSelect: () => setShowEnded((s) => !s) },
            ...(info.data ? [{ id: "numbers", title: GovText.numbers, onSelect: () => setSheet("numbers") }] : []),
          ]}
        />
        <DashButton
          variant="filledBlue"
          size="small"
          data-testid="governance-create"
          disabled={wallet.watchOnly}
          title={wallet.watchOnly ? GovText.createWatchOnly : undefined}
          onClick={() => setSheet("create")}
        >
          {GovText.create}
        </DashButton>
      </>
    );
  }

  const actionsTestId = tab === "governance" ? "governance-actions" : "mn-actions";
  return (
    <Page route="masternodes" title={GovText.title} actions={compact ? undefined : actions} actionsTestId={actionsTestId}>
      <Tabs
        label={GovText.title}
        tabs={tabs}
        current={tab}
        onSelect={setTab}
        testId="masternodes-tabs"
        head={
          // A phone reads the tabs first, then the open tab's own actions (audit C-04).
          compact &&
          actions && (
            <div className="top-intro mg-tab-head">
              <div className="top-intro-actions" data-testid={actionsTestId}>
                {actions}
              </div>
            </div>
          )
        }
      >
        {tab === "myMasternodes" ? (
          <MyMasternodes
            wallet={wallet}
            network={network}
            tracking={tracking}
            onTrackClose={() => setTracking(false)}
            onTrack={() => setTracking(true)}
            flow={flow}
            onFlow={setFlow}
            onVote={() => {
              setFilter("needsVote");
              setTab("governance");
            }}
            onOpenSession={setShared}
            onContinue={(op) => setRegister({ resume: op })}
          />
        ) : tab === "governance" ? (
          body
        ) : (
          <NamesTab wallet={wallet} network={network} />
        )}
      </Tabs>
      {sheet === "numbers" && info.data && <NumbersSheet info={info.data} network={network} onClose={() => setSheet(null)} />}
      {sheet === "create" && (
        <CreateProposalSheet
          wallet={wallet}
          network={network}
          onClose={() => setSheet(null)}
          onCreated={(p) => {
            setSheet(null);
            setFilter("mine");
            showToast(createdToast(p));
          }}
          onShowMine={() => {
            setSheet(null);
            setFilter("mine");
          }}
        />
      )}
      {register && <RegisterSheet wallet={wallet} network={network} resume={register.resume} onClose={() => setRegister(null)} />}
      {voteOn && <VoteSheet row={voteOn} wallet={wallet} network={network} onClose={() => setVoteOn(null)} />}
      {shared === "start" && <SharedStartSheet wallet={wallet} network={network} onClose={() => setShared(null)} onOpen={setShared} />}
      {shared && shared !== "start" && <SharedSessionSheet key={shared.id} wallet={wallet} network={network} open={shared} onClose={() => setShared(null)} />}
    </Page>
  );
}

/** §4.25.3's two cards: the cycle with the estimated cutoff, and the budget. */
function ClockCard({ info, shown, synced }: { info: GovernanceInfo; shown: Display; synced: boolean }) {
  const t = useT();
  const now = useNowSecs();
  // The list's own query (the current proposals, no search): the over-budget part is summed from it.
  const rows = useProposals("current", "", synced).data;
  const clock = clockView(info, now);
  const budget = budgetView(info, synced ? rows : undefined);
  const amount = (duffs: number) => <AmountText text={shown.brief(duffs)} unitName={shown.name} />;
  return (
    <section className="mg-clock card-l1" data-testid="governance-clock">
      <div>
        <h2 className="mg-clock-title" data-testid="governance-clock-title">
          {clock.title}
        </h2>
        {clock.sub && <p className="mg-clock-sub">{clock.sub}</p>}
        <div className="mg-cycle" aria-hidden="true">
          <div className="mg-cycle-done" style={{ width: `${clock.done}%` }} />
          <span className="mg-cycle-mark" style={{ left: `${clock.cutoff}%` }} />
        </div>
        <div className="mg-cycle-labels">
          {clock.labels.map((l) => (
            <span key={l}>{l}</span>
          ))}
        </div>
      </div>
      <div data-testid="governance-budget">
        <div className="mg-spread mg-small">
          <strong>{budget.title}</strong>
        </div>
        <div className="mg-budget-bar" aria-hidden="true">
          {budget.synced && (
            <>
              <span className="mg-budget-passing" style={{ width: `${budget.synced.passingPct}%` }} />
              <span className="mg-budget-over" style={{ width: `${budget.synced.overPct}%` }} />
            </>
          )}
        </div>
        {budget.synced ? (
          <>
            <div className="mg-small">
              {t.rich("masternodes.governance.budget.passing", { allocated: amount(budget.synced.allocated), budget: amount(budget.budget), count: budget.synced.passing })}
            </div>
            {budget.synced.overCount > 0 && (
              <div className="mg-muted mg-small">
                {t.rich("masternodes.governance.budget.over", { count: budget.synced.overCount, amount: amount(budget.synced.overAmount) })}
              </div>
            )}
          </>
        ) : (
          <>
            <div className="mg-small">{t.rich("masternodes.governance.budget.available", { amount: amount(budget.budget) })}</div>
            <div className="mg-muted mg-small">{t("masternodes.governance.budget.afterSync")}</div>
          </>
        )}
      </div>
    </section>
  );
}

const FILTERS: { id: ListFilter; key: "masternodes.governance.page.all" | "masternodes.governance.page.needsVote" | "masternodes.governance.mine.title" }[] = [
  { id: "all", key: "masternodes.governance.page.all" },
  { id: "needsVote", key: "masternodes.governance.page.needsVote" },
  { id: "mine", key: "masternodes.governance.mine.title" },
];

/** The synced list: search, filter, sort, rows and the selected proposal's pane. */
function ProposalsView({
  wallet,
  network,
  info,
  showEnded,
  filter,
  setFilter,
  onVote,
}: {
  wallet: WalletSummary;
  network: NetworkInfo;
  info: GovernanceInfo;
  showEnded: boolean;
  filter: ListFilter;
  setFilter: (f: ListFilter) => void;
  onVote: (row: ProposalRow) => void;
}) {
  const t = useT();
  const sortLabel = useId();
  const walletId = wallet.walletId;
  const shown = useDisplay(network);
  const [search, setSearch] = useState("");
  const text = useDebounced(search.trim(), SEARCH_DEBOUNCE_MS);
  const [sort, setSort] = useState<SortOrder>("closest");
  const [selected, setSelected] = useState<string | null>(null);
  const proposals = useProposals(showEnded ? "all" : "current", text, true);
  const mine = useMyProposals(walletId);
  const rows = useMemo(() => proposals.data ?? [], [proposals.data]);
  const hashes = useMemo(() => rows.map((r) => r.hash), [rows]);
  const voting = useVotingByProposal(walletId, hashes, true);

  const needs = rows.filter((r) => needsMyVote(r, voting.get(r.hash)));
  const listed = sortRows(filter === "needsVote" ? needs : rows, sort);
  const current = listed.find((r) => r.hash === selected) ?? listed[0] ?? null;
  const noKeys = hashes.length > 0 && hashes.every((h) => voting.get(h)?.length === 0);
  const count = { all: rows.length, needsVote: needs.length, mine: mine.data?.length ?? 0 };

  let list;
  if (filter === "mine") list = <MineList walletId={walletId} network={network} mine={mine.data ?? []} />;
  else if (proposals.isPending) list = <LoadingState testId="proposals-loading" text={t("masternodes.governance.page.proposalsLoading")} />;
  else if (proposals.isError) list = <EmptyState testId="proposals-error" title={t("masternodes.governance.page.proposalsFailed")} message={errorMessage(proposals.error)} />;
  else if (listed.length === 0)
    list = (
      <EmptyState
        testId="proposals-empty"
        title={
          text !== ""
            ? t("masternodes.governance.page.noMatch", { text })
            : filter === "needsVote"
              ? GovText.emptyNeedsVote
              : t("masternodes.governance.page.noneThisCycle")
        }
      />
    );
  else
    list = (
      <div className="contacts-split">
        <div className="contacts-list">
          <section className="tx-group card-l1">
            <ul className="mg-list" data-testid="proposal-list">
              {listed.map((r) => (
                <li key={r.hash}>
                  <ProposalRowButton row={r} nodes={voting.get(r.hash)} info={info} shown={shown} current={r.hash === current?.hash} onSelect={() => setSelected(r.hash)} />
                </li>
              ))}
            </ul>
          </section>
        </div>
        {current && (
          <DetailPane chosen={selected === current.hash} title={current.name} testId="proposal-detail-sheet" onClose={() => setSelected(null)}>
            <ProposalPane
              row={current}
              nodes={voting.get(current.hash)}
              info={info}
              wallet={wallet}
              network={network}
              onVote={() => {
                setSelected(current.hash);
                onVote(current);
              }}
            />
          </DetailPane>
        )}
      </div>
    );

  return (
    <>
      {noKeys && !wallet.watchOnly && (
        <Notice tone="info" testId="governance-browsing-only">
          <strong>{GovText.browsingOnly}</strong> {GovText.browsingOnlyText}
        </Notice>
      )}
      <div className="tx-filter-bar mg-toolbar" data-testid="governance-toolbar">
        <label className="search-field" data-testid="governance-search">
          <Icon id="searchMagnifyingGlass" size={16} className="search-icon" />
          <input
            type="search"
            value={search}
            placeholder={GovText.search}
            aria-label={GovText.search}
            onChange={(e) => setSearch(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape" && search !== "") {
                e.preventDefault();
                setSearch("");
              }
            }}
          />
        </label>
        <div className="mg-toolbar-controls">
          <div className="segmented" role="group" aria-label={t("masternodes.governance.page.show")} data-testid="governance-filter">
            {FILTERS.map((f) => (
              <button key={f.id} type="button" className="segment" aria-pressed={filter === f.id} data-testid={`governance-filter-${f.id}`} onClick={() => setFilter(f.id)}>
                {t(f.key)} {count[f.id]}
              </button>
            ))}
          </div>
          {filter !== "mine" && (
            <div className="filter-select">
              <span id={sortLabel}>{GovText.sortBy}</span>
              <SelectMenu testId="governance-sort" label={GovText.sortBy} labelledBy={sortLabel} align="end" value={sort} options={SORTS.map((s) => ({ value: s.id, label: s.title }))} onChange={setSort} />
            </div>
          )}
        </div>
      </div>
      {list}
    </>
  );
}

function ProposalRowButton({
  row,
  nodes,
  info,
  shown,
  current,
  onSelect,
}: {
  row: ProposalRow;
  nodes: VotingMasternode[] | undefined;
  info: GovernanceInfo;
  shown: Display;
  current: boolean;
  onSelect: () => void;
}) {
  const t = useT();
  const compact = useCompact();
  const you = youSummary(nodes);
  const ask = { amount: <AmountText text={shown.brief(row.paymentAmount)} unitName={shown.name} glyph={drawsGlyph(shown.name)} />, payments: paymentsSuffix(row.paymentsRequested) };
  const margin = marginText(row, info.passingThreshold);
  return (
    <button type="button" className="mg-row mg-row-wide" aria-current={current ? "true" : undefined} data-testid={`proposal-row-${row.name}`} onClick={onSelect}>
      <span className="mg-row-text">
        <span className="mg-row-title">{row.name}</span>
        {compact ? (
          // A phone sets your vote opposite the ask; when both do not fit, it moves under it whole,
          // never leaving a word behind (audit C-34).
          <span className="mg-row-line">
            <span className="mg-row-sub">{t.rich("masternodes.governance.ask", ask)}</span>
            {you && <span className="mg-row-you">{you}</span>}
          </span>
        ) : (
          <span className="mg-row-sub">{you ? t.rich("masternodes.governance.withYou", { ...ask, you }) : t.rich("masternodes.governance.ask", ask)}</span>
        )}
        {!isEnded(row) && <VoteBar tally={row.tally} threshold={info.passingThreshold} weight={info.validWeight} />}
      </span>
      <span className="mg-row-trailing">
        <StatusChip chip={statusChip(row.status, row.closeCall)} />
        {margin && <span className="mg-row-meta">{margin}</span>}
      </span>
    </button>
  );
}
