// Masternodes ▸ My masternodes (MG-10 §1.2): the summary, the groups with In progress (S2), the
// pane with Release collateral / Lock it again (S2), Change keys or payout (S3) and the operator
// explanation sheet, Track, Add keys, Keys you added and Stop tracking (tracking.tsx), and the
// page's states. A shared masternode's pane reads its shares instead of the 30-day payouts, with
// its maintenance (§2.4, S6).

import { Fragment, useEffect, useState, type ReactNode } from "react";
import type { MasternodeDetail, MasternodeRow, NetworkInfo, WalletSummary } from "../../api/generated/types";
import { useBackend } from "../../api/queries";
import { useCompact } from "../../app/layout";
import { openActivity, ui, useUi } from "../../app/ui";
import { AmountText, DashButton } from "../../components/basics";
import { DetailPane } from "../../components/DetailPane";
import { CopyIconButton } from "../../components/copy";
import { LoadingState } from "../../components/history";
import { Sheet } from "../../components/sheet";
import { Leaving, useLeavingRows } from "../../components/leavingRows";
import { copyWithToast } from "../../components/toast";
import { useDisplay, type Display } from "../../format/display";
import { shortAddress, shortDate, shortHash } from "../../governance/model";
import {
  activityChip,
  GROUP_TITLE,
  groups,
  heldRoles,
  isEmpty,
  kindText,
  lastPayoutTitle,
  MnText,
  mnErrorText,
  offersAddKey,
  operatorShare,
  payoutGroups,
  registrarLine,
  rowMeta,
  rowName,
  rowSub,
  sharesPayoutAddress,
  statusChip,
  summary,
  voteBlocked,
} from "../../masternodes/model";
import { useMasternode, useMasternodePayouts, useMasternodes, useMasternodesRefresh, useMasternodeOperations } from "../../masternodes/queries";
import { conflicted, inProgress } from "../../masternodes/operations";
import type { ProTxOperation } from "../../api/generated/types";
import { InProgressGroup, useInProgressActions, type InProgressActions } from "./InProgress";
import { registrationCalls, registrationSends } from "../../masternodes/registration";
import { collateralErrorText, ReleaseSheet } from "./ReleaseSheet";
import { isSharedRow, percentText } from "../../masternodes/shared";
import { useT } from "../../i18n";
import { ChangeKeysSheet, OperatorSheet } from "./ChangeKeysSheet";
import { MoreMenu, Notice, StatusChip } from "./common";
import type { OpenSession } from "./Shared";
import { SharedSection } from "./SharedPane";
import { Rewards } from "./Rewards";
import { AddKeySheet, KeysYouAdded, MAX_LABEL, REMOVED_MASTERNODES, SheetFooter, TrackSheet, UntrackSheet } from "./tracking";
import { ImportKeysSheet } from "./ImportKeysSheet";
import { WithdrawAllSheet } from "./WithdrawAllSheet";
import { holdsRewards, offersWithdrawAll } from "../../masternodes/withdrawAll";

const DAY = 86_400;

interface MyMasternodesProps {
  wallet: WalletSummary;
  network: NetworkInfo;
  onVote: () => void;
  onContinue: (op: ProTxOperation) => void;
  /** Opens a shared masternode's session sheet (§2.4). */
  onOpenSession: (s: OpenSession) => void;
  /** Track a masternode… was chosen in the page's header. */
  tracking: boolean;
  onTrackClose: () => void;
  /** Opens Track a masternode (the empty list's one action). */
  onTrack?: () => void;
  /** Import keys or Withdraw all rewards is open (the page's header, the summary, the empty list). */
  flow?: MasternodesFlow | null;
  onFlow?: (flow: MasternodesFlow | null) => void;
}

/** The page's two sheets over every masternode: Import keys, and Withdraw all rewards. */
export type MasternodesFlow = "import" | "withdrawAll";

/** The watch-only notice, which also gives Set up a masternode its reason (MasternodesPage). */
export const WATCH_ONLY_NOTICE_ID = "mn-watch-only-reason";

/** In progress's open sheet lives here, beside the list's layouts: a list read that switches them
 * (failed to loaded, or back) keeps it open. So do Track and Add key. */
export function MyMasternodes(props: MyMasternodesProps) {
  const { wallet, tracking, onTrackClose, flow, onFlow } = props;
  const actions = useInProgressActions(props.wallet, props.network, props.onContinue);
  const list = useMasternodes(wallet.walletId);
  const [selected, setSelected] = useState<string | null>(null);
  const [addingKey, setAddingKey] = useState<string | null>(null);
  const rows = list.data?.masternodes ?? [];
  const keyRow = rows.find((r) => r.proTxHash === addingKey && r.tracked);
  // After the Add key sheet has released its layer: a dialog asked for behind a sheet is dropped (App).
  const [unlockNext, setUnlockNext] = useState(false);
  useEffect(() => {
    if (!unlockNext) return;
    setUnlockNext(false);
    ui.set({ dialog: "unlock" });
  }, [unlockNext]);
  const unlockFromFlow = () => {
    onFlow?.(null);
    setUnlockNext(true);
  };
  return (
    <>
      <MyMasternodesBody {...props} actions={actions} selected={selected} setSelected={setSelected} onAddKey={setAddingKey} />
      {actions.sheets}
      {tracking && (
        <TrackSheet
          rows={rows}
          onClose={onTrackClose}
          onTracked={(hash) => {
            onTrackClose();
            setSelected(hash);
            setAddingKey(hash);
          }}
        />
      )}
      {keyRow && (
        <AddKeySheet
          row={keyRow}
          onClose={() => setAddingKey(null)}
          onUnlock={() => {
            setAddingKey(null);
            setUnlockNext(true);
          }}
        />
      )}
      {flow === "import" && (
        <ImportKeysSheet
          onClose={() => onFlow?.(null)}
          onUnlock={unlockFromFlow}
          onShow={setSelected}
          onWithdraw={() => onFlow?.("withdrawAll")}
        />
      )}
      {flow === "withdrawAll" && (
        <WithdrawAllSheet
          wallet={wallet}
          network={props.network}
          onClose={() => onFlow?.(null)}
          onUnlock={unlockFromFlow}
          onImport={() => onFlow?.("import")}
        />
      )}
    </>
  );
}

function MyMasternodesBody({
  wallet,
  network,
  onVote,
  actions,
  selected,
  setSelected,
  onAddKey,
  onOpenSession,
  onTrack,
  onFlow,
}: MyMasternodesProps & {
  actions: InProgressActions;
  selected: string | null;
  setSelected: (hash: string | null) => void;
  onAddKey: (hash: string) => void;
}) {
  const list = useMasternodes(wallet.walletId);
  const ops = useMasternodeOperations(wallet.walletId);
  const refresh = useMasternodesRefresh();
  const t = useT();
  const shown = useDisplay(network);
  const [retiredOpen, setRetiredOpen] = useState(false);
  // A group whose every row the user untracked collapses as one, its title with it.
  const groupsShown = useLeavingRows("mn-groups", list.data ? groups(list.data.masternodes) : [], (g) => g.id, { marks: (g) => g.rows.map((r) => [REMOVED_MASTERNODES, r.proTxHash] as const) });

  const work = ops.data ?? [];
  // A failed or pending read is not an empty one: saved work stays named until the read answers.
  const progress = (
    <>
      {ops.isError && (
        <Notice
          tone="warning"
          testId="mn-ops-failed"
          action={
            <DashButton variant="filledBlue" size="small" data-testid="mn-ops-retry" onClick={() => void ops.refetch()}>
              {MnText.tryAgain}
            </DashButton>
          }
        >
          <strong>{MnText.opsFailed}</strong> {mnErrorText(ops.error)}
        </Notice>
      )}
      {ops.isPending ? <LoadingState testId="mn-ops-loading" text={MnText.opsLoading} /> : <InProgressGroup ops={work} wallet={wallet} network={network} actions={actions} />}
    </>
  );
  // Shown in every state: it also gives Set up a masternode its reason (MasternodesPage).
  const watchNotice = wallet.watchOnly && (
    <Notice tone="info" testId="mn-notice-watch-only" id={WATCH_ONLY_NOTICE_ID}>
      <strong>{MnText.watchOnly}</strong> {MnText.watchOnlyText}
    </Notice>
  );
  if (list.isPending)
    return (
      <>
        {watchNotice}
        <LoadingState testId="mn-loading" text={MnText.loading} />
      </>
    );
  if (list.isError)
    return (
      <>
        {watchNotice}
        <Notice
          tone="warning"
          testId="mn-list-failed"
          action={
            <DashButton variant="filledBlue" size="small" data-testid="mn-retry" onClick={() => void refresh()}>
              {MnText.tryAgain}
            </DashButton>
          }
        >
          <strong>{MnText.failed}</strong> {mnErrorText(list.error)}
        </Notice>
        {progress}
      </>
    );
  const o = list.data;
  if (isEmpty(o) && inProgress(work).length === 0 && conflicted(work).length === 0)
    return (
      <>
        {watchNotice}
        {!ops.isSuccess && progress}
        <section className="mg-empty card-l1" data-testid="mn-empty">
          <h2>{MnText.emptyTitle}</h2>
          {o.collateralCoins.length > 0 ? <p data-testid="mn-empty-coin">{MnText.emptyCoin}</p> : <p data-testid="mn-empty-line">{MnText.emptyLine}</p>}
          {(onTrack || onFlow) && (
            <span className="mg-actions">
              {onTrack && (
                <DashButton variant="tintedBlue" size="small" data-testid="mn-empty-track" onClick={onTrack}>
                  {t("masternodes.myMasternodes.track.menu")}
                </DashButton>
              )}
              {onFlow && (
                <DashButton variant="tintedBlue" size="small" data-testid="mn-empty-import" onClick={() => onFlow("import")}>
                  {t("masternodes.myMasternodes.importKeys.menu")}
                </DashButton>
              )}
            </span>
          )}
        </section>
      </>
    );

  const synced = o.list.synced;
  const all = groups(o.masternodes);
  const visible = all.flatMap((g) => (g.id === "retired" && !retiredOpen ? [] : g.rows));
  const current = visible.find((r) => r.proTxHash === selected) ?? visible[0] ?? null;
  const s = summary(o);
  const amount = (duffs: number) => <AmountText text={shown.brief(duffs)} unitName={shown.name} />;
  return (
    <>
      {watchNotice}
      {!synced && <LoadingState testId="mn-syncing" text={MnText.loading} />}
      <div className="mg-summary card-l1" data-testid="mn-summary">
        <div>
          <span className="mg-summary-label">{t("masternodes.myMasternodes.summary.label")}</span>
          <span className="mg-summary-value">{t.rich("masternodes.myMasternodes.summary.yours", { count: s.count, muted: (c) => <span className="mg-muted mg-small">{c}</span> })}</span>
          <span className="mg-summary-note">{s.countNote}</span>
        </div>
        <div data-testid="mn-summary-payouts">
          <span className="mg-summary-label">{t("masternodes.myMasternodes.summary.payoutsLabel")}</span>
          <span className="mg-summary-value">{amount(s.payouts)}</span>
          {s.unattributed !== null && (
            <>
              <span className="mg-summary-value" data-testid="mn-summary-unattributed">
                {amount(s.unattributed)}
              </span>
              <span className="mg-summary-note">{t("masternodes.myMasternodes.summary.unattributedNote", { note: s.unattributedNote ?? "" })}</span>
              <DashButton variant="tintedBlue" size="small" data-testid="mn-summary-activity" onClick={() => openActivity({ activityFilter: { kind: "generated" } })}>
                {MnText.seeInActivity}
              </DashButton>
            </>
          )}
        </div>
        {onFlow && !wallet.watchOnly && offersWithdrawAll(o.masternodes) && (
          <div className="mg-summary-action">
            <DashButton variant="tintedBlue" size="small" data-testid="mn-summary-withdraw-all" onClick={() => onFlow("withdrawAll")}>
              {t("masternodes.withdrawAll.menu")}
            </DashButton>
          </div>
        )}
      </div>
      <div className="contacts-split">
        <div className="contacts-list">
          {placeInProgress(
            groupsShown.shown.map(({ row: g, key, leaving: going }) => (
              <Leaving key={key} leaving={going} onGone={() => groupsShown.done(key)}>
                {(leave) => (
                  <section className="tx-group card-l1" data-testid={`mn-group-${g.id}`} {...leave}>
                    <h2 className="contacts-group-title">
                      {g.id === "retired" ? (
                        <button type="button" className="contacts-disclosure" aria-expanded={retiredOpen} data-testid="mn-retired-toggle" onClick={() => setRetiredOpen((v) => !v)}>
                          {t("masternodes.myMasternodes.retiredCount", { count: g.rows.length })}
                        </button>
                      ) : (
                        GROUP_TITLE[g.id]
                      )}
                    </h2>
                    {(g.id !== "retired" || retiredOpen) && <MasternodeRows rows={g.rows} current={current?.proTxHash} synced={synced} onSelect={setSelected} />}
                  </section>
                )}
              </Leaving>
            )),
            groupsShown.shown.findIndex((s) => s.row.id !== "attention"),
            progress,
          )}
        </div>
        {current && (
          <DetailPane chosen={selected === current.proTxHash} title={rowName(current)} testId="mn-detail-sheet" onClose={() => setSelected(null)}>
            <MasternodePane key={current.proTxHash} row={current} rows={o.masternodes} wallet={wallet} network={network} shown={shown} onVote={onVote} onAddKey={() => onAddKey(current.proTxHash)} onOpenSession={onOpenSession} />
          </DetailPane>
        )}
      </div>
    </>
  );
}

/** The groups with In progress before the first one past Needs attention (`at`), else after them all: one place
 * in one list, so it is drawn once and kept as a group before it collapses out. */
function placeInProgress(groups: ReactNode[], at: number, progress: ReactNode): ReactNode[] {
  const all = [...groups];
  all.splice(at < 0 ? all.length : at, 0, <Fragment key="in-progress">{progress}</Fragment>);
  return all;
}

/** A group's rows, each one the user untracked collapsing out (components/leavingRows.tsx). */
function MasternodeRows({ rows, current, synced, onSelect }: { rows: MasternodeRow[]; current: string | undefined; synced: boolean; onSelect: (proTxHash: string) => void }) {
  const leaving = useLeavingRows(REMOVED_MASTERNODES, rows, (r) => r.proTxHash);
  return (
    <ul className="mg-list">
      {leaving.shown.map(({ row: r, key, leaving: going }) => (
        <Leaving key={key} leaving={going} onGone={() => leaving.done(key)}>
          {(leave) => (
            <li {...leave}>
              <button type="button" className="mg-row mg-row-wide" aria-current={r.proTxHash === current ? "true" : undefined} data-testid={`mn-row-${r.proTxHash}`} onClick={() => onSelect(r.proTxHash)}>
                <span className="mg-row-text">
                  <span className="mg-row-title">{rowName(r)}</span>
                  <span className="mg-row-sub">{rowSub(r)}</span>
                </span>
                <span className="mg-row-trailing">
                  <StatusChip chip={statusChip(r.status)} />
                  {rowMeta(r, synced) && <span className="mg-row-meta">{rowMeta(r, synced)}</span>}
                </span>
              </button>
            </li>
          )}
        </Leaving>
      ))}
    </ul>
  );
}

export function MasternodePane({
  row,
  rows,
  wallet,
  network,
  shown,
  onVote,
  onAddKey,
  onOpenSession,
}: {
  row: MasternodeRow;
  rows: MasternodeRow[];
  wallet: WalletSummary;
  network: NetworkInfo;
  shown: Display;
  onVote: () => void;
  onAddKey: () => void;
  onOpenSession: (s: OpenSession) => void;
}) {
  const t = useT();
  const detail = useMasternode(wallet.walletId, row.proTxHash);
  const backend = useBackend();
  const [since] = useState(() => Math.floor(backend.now().getTime() / 1000) - 30 * DAY);
  const payouts = useMasternodePayouts(wallet.walletId, row.proTxHash, since, row.mine && !isSharedRow(row));
  const refresh = useMasternodesRefresh();
  const [renaming, setRenaming] = useState(false);
  const [releasing, setReleasing] = useState(false);
  const [lockError, setLockError] = useState<string | null>(null);
  const prefs = useUi((s) => s.prefs);
  const sends = registrationSends(network, prefs);
  const holdsCollateral = row.mine && row.roles.collateral && row.status !== "removed" && !wallet.watchOnly;
  const lockAgain = async () => {
    setLockError(null);
    try {
      await registrationCalls(backend, sends).mnLockCollateral(wallet.walletId, row.proTxHash);
    } catch (e) {
      setLockError(collateralErrorText(e, t));
    }
    void refresh();
  };
  const [sheet, setSheet] = useState<"change-keys" | "operator" | "untrack" | null>(null);
  const d = detail.isError ? undefined : detail.data;
  const compact = useCompact();
  const name = rowName(row);
  const blocked = voteBlocked(row, wallet.watchOnly);
  const outpoint = row.collateral.kind === "known" ? row.collateral.outpoint : null;
  const line = d ? registrarLine(d) : null;
  const offersChange = d?.registrar.kind === "available" && !wallet.watchOnly && row.status !== "removed";
  const changeBlocked =
    row.status === "unconfirmed" ? t("masternodes.myMasternodes.changeKeys.registering") : d?.list === null ? t("masternodes.myMasternodes.changeKeys.unlisted") : null;
  const canChange = offersChange && changeBlocked === null;
  const mayChange = detail.isPending && !wallet.watchOnly && row.status !== "removed";
  return (
    <aside className="contacts-pane" aria-label={t("masternodes.myMasternodes.pane")} aria-busy={detail.isLoading || payouts.isLoading || undefined} data-testid="mn-pane">
      <section className="mg-pane card-l1">
        <div>
          <h2 className="mg-pane-title" data-testid="mn-pane-title">
            {name}
          </h2>
          <div className="chip-row mg-pane-chip">
            <StatusChip chip={statusChip(row.status)} testId="mn-pane-chip" />
            <span className="chip chip-neutral">{kindText(row.kind)}</span>
            {row.shares && (
              <span className="chip chip-neutral" data-testid="mn-pane-shares">
                {t("masternodes.shared.detail.held", { held: row.shares.held, of: row.shares.of })}
              </span>
            )}
          </div>
        </div>
        <div className="mg-pane-actions">
          <div className="mg-actions">
            {/* A phone leads with the banned notice, which says why it cannot vote (audit C-32). */}
            {(row.mine || row.tracked) && !(compact && row.status === "pose_banned") && (
              <DashButton variant="tintedBlue" size="small" data-testid="mn-vote" disabled={blocked !== null} why={blocked} onClick={onVote}>
                {MnText.vote}
              </DashButton>
            )}
            {canChange ? (
              <DashButton variant="tintedBlue" size="small" data-testid="mn-change-keys" onClick={() => setSheet("change-keys")}>
                {t("masternodes.myMasternodes.changeKeys.action")}
              </DashButton>
            ) : offersChange ? (
              <DashButton variant="tintedBlue" size="small" data-testid="mn-change-keys" disabled why={changeBlocked}>
                {t("masternodes.myMasternodes.changeKeys.action")}
              </DashButton>
            ) : (
              mayChange && (
                <DashButton variant="tintedBlue" size="small" className="mg-reserved" aria-hidden tabIndex={-1} disabled>
                  {t("masternodes.myMasternodes.changeKeys.action")}
                </DashButton>
              )
            )}
          </div>
          <MoreMenu
            testId="mn-more"
            items={[
              { id: "rename", title: MnText.rename, onSelect: () => setRenaming(true) },
              { id: "copy-hash", title: MnText.copyHash, onSelect: () => void copyWithToast(row.proTxHash) },
              ...(outpoint ? [{ id: "copy-outpoint", title: MnText.copyOutpoint, onSelect: () => void copyWithToast(outpoint) }] : []),
              ...(holdsCollateral && sends
                ? [
                    row.collateralReleased
                      ? { id: "lock-again", title: t("masternodes.release.lockAgain"), onSelect: () => void lockAgain() }
                      : { id: "release", title: t("masternodes.release.action"), onSelect: () => setReleasing(true) },
                  ]
                : []),
              ...(row.status !== "removed" ? [{ id: "operator", title: t("masternodes.myMasternodes.operatorSheet.menu"), onSelect: () => setSheet("operator") }] : []),
              ...(offersAddKey(row) ? [{ id: "add-keys", title: t("masternodes.myMasternodes.keys.menu"), onSelect: onAddKey }] : []),
              ...(row.tracked ? [{ id: "untrack", title: t("masternodes.myMasternodes.untrack.menu"), onSelect: () => setSheet("untrack") }] : []),
            ]}
          />
        </div>
        {row.status === "pose_banned" && (
          <p className="mg-notice mg-notice-danger mn-banned-notice" data-testid="mn-banned">
            <strong>{MnText.banned}</strong> {MnText.bannedText(row.bannedSeenAt === null ? null : shortDate(row.bannedSeenAt))}
          </p>
        )}
        {detail.isError && <p className="mg-field-error" data-testid="mn-detail-failed">{mnErrorText(detail.error)}</p>}
        {holdsCollateral && row.collateralReleased && (
          <p className="mg-notice mg-notice-warning mg-notice-row" data-testid="mn-released">
            <span>{t("masternodes.release.released")}</span>
            {sends && (
              <DashButton variant="tintedBlue" size="small" data-testid="mn-lock-again" onClick={() => void lockAgain()}>
                {t("masternodes.release.lockAgain")}
              </DashButton>
            )}
          </p>
        )}
        {lockError && (
          <p className="mg-field-error" role="alert" data-testid="mn-lock-error">
            {lockError}
          </p>
        )}
        <dl className="mg-facts" data-testid="mn-facts">
          <Facts row={row} detail={d} shown={shown} />
        </dl>
        {!row.sharedUnsupported && !row.shares && holdsRewards(row) && (
          <Rewards key={wallet.walletId} row={row} wallet={wallet} shown={shown} />
        )}
        {isSharedRow(row) ? <SharedSection wallet={wallet} network={network} row={row} shown={shown} operatorReward={d?.registration?.operatorReward ?? null} onOpenSession={onOpenSession} /> : <Payouts payouts={payouts} row={row} rows={rows} name={name} shown={shown} />}
        <div>
          <h3 className="mg-section-title">{t("masternodes.myMasternodes.inWallet")}</h3>
          <ul className="mg-roles" data-testid="mn-roles">
            {heldRoles(row, wallet.watchOnly).map((h) => (
              <li key={h.id} className={h.held ? "mg-held" : "mg-elsewhere"}>
                {h.text}
              </li>
            ))}
          </ul>
        </div>
        {/* The registrar line's Unlock covers a locked vault's keys too. */}
        {row.tracked && !line?.unlock && <KeysYouAdded row={row} />}
        {line && (
          <p className="mg-small mg-muted mg-notice-row" data-testid="mn-registrar-line">
            <span>{line.text}</span>
            {line.unlock && (
              <DashButton variant="tintedBlue" size="small" data-testid="mn-unlock" onClick={() => ui.set({ dialog: "unlock" })}>
                {MnText.unlock}
              </DashButton>
            )}
          </p>
        )}
      </section>
      {renaming && <RenameSheet row={row} onClose={() => setRenaming(false)} />}
      {releasing && <ReleaseSheet row={row} wallet={wallet} network={network} onClose={() => setReleasing(false)} />}
      {sheet === "change-keys" && d && canChange && <ChangeKeysSheet wallet={wallet} network={network} row={row} detail={d} onClose={() => setSheet(null)} />}
      {sheet === "operator" && <OperatorSheet row={row} detail={d} onChangeKeys={canChange ? () => setSheet("change-keys") : null} onClose={() => setSheet(null)} />}
      {sheet === "untrack" && <UntrackSheet row={row} onClose={() => setSheet(null)} />}
    </aside>
  );
}

function Facts({ row, detail, shown }: { row: MasternodeRow; detail: MasternodeDetail | undefined; shown: Display }) {
  const t = useT();
  const list = detail?.list ?? null;
  const reg = detail?.registration ?? null;
  const fact = (id: string, title: string, value: React.ReactNode) => [
    <dt key={`${id}-t`}>{title}</dt>,
    <dd key={`${id}-d`} data-testid={`mn-fact-${id}`}>
      {value}
    </dd>,
  ];
  const last = row.lastPayout;
  return (
    <>
      {row.service && fact("service", t("masternodes.myMasternodes.fact.service"), row.service)}
      {reg?.registeredHeight != null && fact("registered", t("masternodes.myMasternodes.fact.registered"), t("masternodes.myMasternodes.fact.registeredValue", { height: reg.registeredHeight }))}
      {row.mine && reg?.payoutAddress && fact("payout", t("masternodes.myMasternodes.fact.payout"), <>
        <span className="mono">{shortAddress(reg.payoutAddress)}</span>
      </>)}
      {reg?.operatorReward ? fact("operator-share", t("masternodes.myMasternodes.fact.operatorShare"), isSharedRow(row) ? t("masternodes.shared.session.operatorShareValue", { share: percentText(reg.operatorReward / 100) }) : operatorShare(reg.operatorReward)) : null}
      {list && fact("voting", t("masternodes.myMasternodes.fact.voting"), <span className="mono">{shortAddress(list.votingAddress)}</span>)}
      {list?.platformNodeId &&
        fact(
          "platform",
          t("masternodes.myMasternodes.fact.platform"),
          <span className="mono">
            {list.platformHttpPort
              ? t("masternodes.myMasternodes.fact.platformValuePort", { node: shortHash(list.platformNodeId), port: String(list.platformHttpPort) })
              : t("masternodes.myMasternodes.fact.platformValue", { node: shortHash(list.platformNodeId) })}
          </span>,
        )}
      {last &&
        fact(
          "last-payout",
          lastPayoutTitle(last),
          last.unattributed ? (
            last.timestamp !== null && shortDate(last.timestamp)
          ) : last.timestamp !== null ? (
            t.rich("masternodes.myMasternodes.fact.lastPayoutValue", { amount: <AmountText text={shown.brief(last.amount)} unitName={shown.name} />, date: shortDate(last.timestamp) })
          ) : (
            <AmountText text={shown.brief(last.amount)} unitName={shown.name} />
          ),
        )}
      {fact("pose", t("masternodes.myMasternodes.fact.pose"), <>
        — <span className="mg-muted">{MnText.poseScore}</span>
      </>)}
      {reg?.revoked && fact("revoked", t("masternodes.myMasternodes.fact.revoked"), t("masternodes.myMasternodes.fact.yes"))}
      {fact("hash", t("masternodes.myMasternodes.fact.hash"), (
        <span className="copy-value">
          <span className="mono">{`${row.proTxHash.slice(0, 4)}…${row.proTxHash.slice(-4)}`}</span>
          <CopyIconButton text={row.proTxHash} label={MnText.copyHash} />
        </span>
      ))}
    </>
  );
}

function Payouts({ payouts, row, rows, name, shown }: { payouts: ReturnType<typeof useMasternodePayouts>; row: MasternodeRow; rows: MasternodeRow[]; name: string; shown: Display }) {
  const t = useT();
  if (payouts.isError)
    return (
      <p className="mg-small mg-notice-row" data-testid="mn-payouts-failed">
        <span className="mg-field-error">{t("masternodes.myMasternodes.payoutsFailedWith", { reason: mnErrorText(payouts.error) })}</span>
        <DashButton variant="tintedBlue" size="small" data-testid="mn-payouts-retry" onClick={() => void payouts.refetch()}>
          {MnText.tryAgain}
        </DashButton>
      </p>
    );
  const list = payoutGroups(payouts.data ?? []);
  if (list.length === 0) return null;
  return (
    <div data-testid="mn-payouts">
      {list.map((g) => (
        <div key={g.heading} data-testid={g.flagged ? "mn-payouts-flagged" : "mn-payouts-attributed"}>
          <h3 className="mg-section-title">{g.heading}</h3>
          <p className="mg-small">
            {t.rich("masternodes.myMasternodes.payoutsIn", { amount: <AmountText text={shown.brief(g.total)} unitName={shown.name} />, count: g.count })} ·{" "}
            <DashButton
              variant="tintedBlue"
              size="small"
              data-testid={g.flagged ? "mn-flagged-activity" : "mn-payouts-activity"}
              onClick={() => openActivity({ activityFilter: { kind: "txids", title: activityChip(name, g.flagged), txids: g.txids } })}
            >
              {MnText.seeInActivity}
            </DashButton>
          </p>
        </div>
      ))}
      {sharesPayoutAddress(row, rows) && <p className="mg-small mg-muted" data-testid="mn-shared-payout">{MnText.sharedPayout}</p>}
    </div>
  );
}

function RenameSheet({ row, onClose }: { row: MasternodeRow; onClose: () => void }) {
  const t = useT();
  const backend = useBackend();
  const refresh = useMasternodesRefresh();
  const [label, setLabel] = useState(row.label ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const save = async () => {
    setBusy(true);
    try {
      await backend.mnSetLabel(row.proTxHash, label.trim() || null);
      await refresh();
      onClose();
    } catch (e) {
      setError(mnErrorText(e));
      setBusy(false);
    }
  };
  return (
    <Sheet title={MnText.renameTitle} width="small" testId="mn-rename-sheet" onClose={onClose}>
      <form
        className="mg-sheet-body form-stack"
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        <label className={`mg-field ${error ? "has-error" : ""}`}>
          {t("masternodes.myMasternodes.renameName")}
          <input data-testid="mn-rename-input" value={label} maxLength={MAX_LABEL} placeholder={rowName({ ...row, label: null })} autoComplete="off" data-autofocus onChange={(e) => setLabel(e.target.value)} />
          {error && (
            <span className="mg-field-error" role="alert" data-testid="mn-rename-error">
              {error}
            </span>
          )}
        </label>
        <SheetFooter onCancel={onClose}>
          <DashButton type="submit" variant="filledBlue" size="medium" data-testid="mn-rename-save" disabled={busy}>
            {t("masternodes.myMasternodes.save")}
          </DashButton>
        </SheetFooter>
      </form>
    </Sheet>
  );
}

