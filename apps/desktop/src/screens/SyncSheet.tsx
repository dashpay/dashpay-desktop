// Sync progress (IOS-023, QT-025/QT-027): the status bar's sync item opens this sheet, which lists
// each SPV phase with its own progress (the status bar shows only their mean), the latest block and
// its ChainLock, the connected peers, and how long the sync has gone without progress. A phone shows
// the syncs the wallet waits on and when it last heard of a block; the rest is in Tools ▸ Information.

import { useEffect, useState } from "react";
import { device } from "../app/device";
import { useScreenAwake } from "../app/screenAwake";
import { useCompact } from "../app/layout";
import { CHECK_STUCK_SECS, ENGINE_STALL_SECS } from "../api/generated/commands";
import type { ScanStatus, SyncPhaseStatus, SyncStatus } from "../api/generated/types";
import { useBackend, useSyncStatus } from "../api/queries";
import { useSyncItems } from "../api/syncItems";
import { DashButton } from "../components/basics";
import { DetailRow } from "../components/detail";
import { Sheet } from "../components/sheet";
import { detailDate } from "../format/tx";
import { isSyncing, wholePercent, wholePercentText } from "../format/sync";
import { barSync, itemText } from "../format/syncItems";
import { useT } from "../i18n";
import { useModel } from "../onboarding/model";
import { historyGapModel, HistoryGapText, STUCK_SHEET, type HistoryGapModel } from "../tools/historyGap";
import { ResetConfirm, useSyncedEnds } from "./HistoryGapNotice";

/** A stall the sheet calls out: no progress for this long while not caught up. */
export const STALL_SECS = 60;

type Translate = ReturnType<typeof useT>;

/** A look through past blocks that has run this long is said to be a long one. */
export const LONG_SCAN_SECS = 60;

/** What to say of a look through past blocks: that it began again further back, and that it is long.
 * `sinceReading` as in `stalledMinutes`. Nothing while it stalls: the warning says that. */
export function scanNotes(s: SyncStatus, sinceReading = 0): { wentBack: boolean; long: boolean } {
  const scan = isSyncing(s) && stalledMinutes(s, sinceReading) === null ? s.scan : null;
  return { wentBack: !!scan?.wentBack, long: !!scan && scan.runningSecs + sinceReading >= LONG_SCAN_SECS };
}

/** One phase's line: done, waiting for a target, or "current of target (percent)". The filters' percent
 * is left out while the wallet's blocks are looked through (`scan`): it counts from block 0, and the
 * percent above from where the look began. */
export function phaseText(t: Translate, p: SyncPhaseStatus, locale: string | undefined, scan: ScanStatus | null = null): string {
  if (p.done) return t("shell.sync.done");
  if (p.targetHeight === null || p.targetHeight <= 0) return t("shell.sync.waiting");
  const current = Math.min(p.currentHeight ?? 0, p.targetHeight);
  const n = new Intl.NumberFormat(locale);
  if (scan && p.phase === "filters") return t("shell.sync.scanAt", { current: n.format(current), target: n.format(p.targetHeight) });
  const percent = wholePercentText(Math.min(current / p.targetHeight, 0.999) * 100, locale);
  return t("shell.sync.progress", { current: n.format(current), target: n.format(p.targetHeight), percent });
}

/** Minutes without progress worth saying, or `null`. `sinceReading`: seconds since this reading
 * arrived, added to its own count, as the engine reports a quiet stall once and then nothing. */
export function stalledMinutes(s: SyncStatus, sinceReading = 0): number | null {
  if (!s.running || s.caughtUp || s.secondsSinceProgress === null || s.secondsSinceProgress < ENGINE_STALL_SECS) return null;
  const secs = s.secondsSinceProgress + sinceReading;
  return secs < STALL_SECS ? null : Math.floor(secs / 60);
}

/** The check of the stored blocks before a sync comes further with every file, and has not for long: it hangs.
 * `sinceReading` as in `stalledMinutes`. */
export function checkStuck(s: SyncStatus, sinceReading = 0): boolean {
  return !s.running && !!s.checking && s.secondsSinceProgress !== null && s.secondsSinceProgress + sinceReading >= CHECK_STUCK_SECS;
}

/** The status bar holds a synced wallet at "Up to date" while a new block is processed, but the
 * phase rows are the engine's own: say why one is still short of done. */
export function processingBlock(s: SyncStatus): boolean {
  return s.running && s.caughtUp && s.phases.some((p) => !p.done && p.targetHeight !== null && p.targetHeight > 0);
}

/** The sheet's first line: while the wallet syncs, the same whole percentage as Home's pill. */
function stateLine(t: Translate, sync: SyncStatus | undefined, items: Parameters<typeof barSync>[1], locale: string | undefined): string {
  const bar = barSync(sync, items);
  if (bar.percent === null) return bar.text;
  if (sync?.checking) return `${bar.text} ${wholePercentText(bar.percent, locale)}`;
  return sync && isSyncing(sync) ? t("home.history.syncing", { percent: wholePercent(bar.percent) }) : bar.text;
}

/** Seconds since `reading` arrived, ticking while the sheet is open. */
function useSecondsSince(reading: unknown): number {
  const [since, setSince] = useState(() => ({ reading, at: Date.now() }));
  const [, tick] = useState(0);
  if (since.reading !== reading) setSince({ reading, at: Date.now() });
  useEffect(() => {
    const id = window.setInterval(() => tick((n) => n + 1), 5_000);
    return () => window.clearInterval(id);
  }, []);
  return since.reading === reading ? Math.floor((Date.now() - since.at) / 1000) : 0;
}

/** What Home's notice says and offers, also after its "Not now". */
function StuckSync({ model }: { model: HistoryGapModel }) {
  const t = useT();
  const { state } = model;
  useEffect(() => () => model.leave(STUCK_SHEET), [model]);
  return (
    <>
      <p className="sheet-warning" role="note" data-testid="sync-sheet-stuck">
        {t("home.syncStuck.text")}
      </p>
      {state.kind === "failed" && model.asks(STUCK_SHEET) && (
        <p className="field-error" role="alert" data-testid="sync-sheet-stuck-error">
          {state.text}
        </p>
      )}
      <div className="sheet-actions">
        <DashButton variant="tintedBlue" size="large" data-testid="sync-sheet-stuck-reset" disabled={state.kind === "working"} onClick={() => model.ask(STUCK_SHEET)}>
          {HistoryGapText.reset}
        </DashButton>
      </div>
      {state.kind === "confirming" && model.asks(STUCK_SHEET) && <ResetConfirm model={model} testId="sync-sheet-stuck" />}
    </>
  );
}

/** Sync progress for the open wallet (`walletId`): the syncs it waits on, then the network's phases. */
export function SyncSheet({ walletId, onClose }: { walletId: string | null; onClose: () => void }) {
  const t = useT();
  const { locale } = useBackend();
  const sync = useSyncStatus().data;
  const items = useSyncItems(walletId);
  const n = new Intl.NumberFormat(locale);
  const since = useSecondsSince(sync);
  const stalled = sync ? stalledMinutes(sync, since) : null;
  const stuck = !!sync && checkStuck(sync, since);
  const notes = sync ? scanNotes(sync, since) : null;
  const compact = useCompact();
  // A phone (not a narrow window): Tools ▸ Information there carries the phases.
  const phone = device.info.mobile;
  const awake = useScreenAwake();
  const model = useModel(historyGapModel(useBackend()));
  useSyncedEnds(model, sync?.caughtUp ?? false);
  return (
    <Sheet title={t("shell.status.syncProgress")} width="small" testId="sync-sheet" slideOut onClose={onClose}>
      <p className="sheet-text" data-testid="sync-sheet-state">
        {stateLine(t, sync, items, locale)}
      </p>
      {notes?.wentBack && (
        <p className="sheet-text mg-muted" data-testid="sync-sheet-went-back">
          {t("shell.sync.scanWentBack")}
        </p>
      )}
      {/* The long look's own text asks for the same. */}
      {awake && !notes?.long && (
        <p className="sheet-text mg-muted" data-testid="sync-sheet-keep-open">
          {t("shell.sync.keepOpen")}
        </p>
      )}
      {notes?.long && (
        <p className="sheet-text mg-muted" data-testid="sync-sheet-scan">
          {t("shell.sync.scanLong")}
        </p>
      )}
      {items.filter(Boolean).length > 1 && (
        <section aria-labelledby={compact ? undefined : "sync-items-title"} aria-label={compact ? t("shell.sync.items.title") : undefined}>
          {!compact && (
            <h3 id="sync-items-title" className="mg-section-title">
              {t("shell.sync.items.title")}
            </h3>
          )}
          <dl className="detail-list card-l1" data-testid="sync-items">
            {items.map(
              (i) =>
                i && (
                  <DetailRow key={i.name} label={t(`shell.sync.items.${i.name}`)} testId={`sync-item-${i.name}`}>
                    <span data-state={i.state}>{itemText(i, (p) => wholePercentText(p, locale))}</span>
                  </DetailRow>
                ),
            )}
          </dl>
        </section>
      )}
      {sync && processingBlock(sync) && (
        <p className="sheet-text mg-muted" data-testid="sync-sheet-processing">
          {t("shell.sync.processingBlock")}
        </p>
      )}
      {sync?.stuck || model.asks(STUCK_SHEET) ? (
        <StuckSync model={model} />
      ) : (
        stalled !== null && (
          <p className="sheet-warning" role="note" data-testid="sync-sheet-stalled">
            {t("shell.sync.stalled", { count: stalled })}
          </p>
        )
      )}
      {stuck && (
        <p className="sheet-warning" role="note" data-testid="sync-sheet-check-stuck">
          {t("shell.sync.checkStuck")}
        </p>
      )}
      {sync && phone && sync.tipHeight !== null && (
        // A phone says when the wallet last heard of a block; the phases, ChainLock and peers are in
        // Tools ▸ Information.
        <dl className="detail-list card-l1" data-testid="sync-sheet-latest">
          <DetailRow label={t("shell.sync.latestBlock")} testId="sync-tip">
            {sync.tipTime !== null ? detailDate(new Date(sync.tipTime * 1000), locale) : n.format(sync.tipHeight)}
          </DetailRow>
        </dl>
      )}
      {sync && !phone && (
        <dl className="detail-list card-l1" data-testid="sync-sheet-phases">
          {sync.phases.map((p) => (
            <DetailRow key={p.phase} label={t(`shell.sync.phase.${p.phase}`)} testId={`sync-phase-${p.phase}`}>
              <span className={sync.activePhase === p.phase && !p.done ? "sync-phase-active" : undefined}>{phaseText(t, p, locale, sync.scan)}</span>
            </DetailRow>
          ))}
          {sync.scan && (
            <DetailRow label={t("shell.sync.blocksRead")} testId="sync-blocks-read">
              {n.format(sync.scan.blocksRead)}
            </DetailRow>
          )}
          {sync.tipHeight !== null && (
            <DetailRow label={t("shell.sync.latestBlock")} testId="sync-tip">
              {sync.tipTime !== null
                ? t("shell.sync.latestBlockValue", { height: n.format(sync.tipHeight), time: detailDate(new Date(sync.tipTime * 1000), locale) })
                : n.format(sync.tipHeight)}
            </DetailRow>
          )}
          {sync.chainlockHeight !== null && (
            <DetailRow label={t("shell.sync.chainlock")} testId="sync-chainlock">
              {n.format(sync.chainlockHeight)}
            </DetailRow>
          )}
          <DetailRow label={t("shell.sync.peers")} testId="sync-peers">
            {n.format(sync.connectedPeers)}
          </DetailRow>
        </dl>
      )}
    </Sheet>
  );
}
