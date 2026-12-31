// Transfers on their way to Shielded or Platform (transfer/pendingFinish.ts, recovery/model.ts). They are
// pending: their amount shows on the destination's balance row, and the wallet finishes them by itself
// (`PendingTransfersDriver`). The balance's sheet lists them, with Finish where only the user can (the
// vault asks for a credential, or a restore found the lock). Home asks for attention only for a transfer
// that failed, one whose outcome is unknown, one past its time, a refused one with value left, and a
// result not seen yet: one line each, one action.

import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useState, type ReactNode } from "react";
import type { NetworkInfo, UnfinishedLock } from "../api/generated/types";
import { keys, useBackend, useKeyless, usePendingPlatformFunds, usePoolBalances, useShieldedMoves, useShieldedStatus, useSyncGoesOn, useUnfinishedTransfers } from "../api/queries";
import { AddressLine } from "../components/AddressLine";
import { DashButton } from "../components/basics";
import { CopyValue } from "../components/detail";
import { grantCapDuffs, QuestionSheet, Sheet } from "../components/sheet";
import { summaryMark, type StepSummary } from "../components/stepSummary";
import { known } from "../format/homeBalance";
import { unreadText } from "../dashpay/registration";
import { tipName } from "../dashpay/tips";
import { creditsToDuffs } from "../api/pending";
import { device } from "../app/device";
import { useCompact } from "../app/layout";
import { useUi } from "../app/ui";
import { isExperimentalEnabled } from "../settings/experimental";
import { t, useT } from "../i18n";
import { useModel } from "../onboarding/model";
import { namedElsewhere } from "../tools/grant";
import { fundFor, FUND_COPY as F, type PlatformFundFlow } from "../platform/fund";
import { moveFor, MOVE_COPY as M } from "../platform/move";
import { platformShieldFor } from "../platform/shield";
import {
  attentionView,
  lockKey,
  lockPool,
  pendingView,
  RECOVERY_COPY as C,
  recoveryFor,
  recoverNoteText,
  resultText,
  restoredPending,
  sheetCopy,
  sheetRows,
  withoutPendingShields,
  type CardAction,
  type RecoveryModel,
} from "../recovery/model";
import { SHIELDED_COPY as S, shieldedErrorText, shieldedFor, type ReceivesNow, type ShieldedFlow } from "../shielded/flow";
import { shieldedSyncing, shieldedWait, shieldedWaitText } from "../shielded/syncing";
import { hidePaymentLine, paymentLineHidden } from "../transfer/hiddenPayments";
import { amountNamed, inFlightDuffs, LATE_MS, paysOther, pendingFinisherFor, type PendingKind, type PendingTransfer, type UserFinish } from "../transfer/pendingFinish";
import { moveFinisherFor } from "../transfer/moveFinish";
import { NoticeRow, useNoticeAmount } from "./HomeNotice";
import { ShieldedMoveNotices } from "./ShieldedMoveNotice";
import { shieldedRoute, transferFor } from "../transfer/model";
import { preparingText } from "../transfer/preparing";
import { usePlatformHold } from "./PlatformMoveSheet";
import { useRouteAttention } from "./RoutePending";
import { ShieldedSheet, useFormats } from "./ShieldedSheet";
import { GrantSheet } from "./tools/common";

type Pool = "shielded" | "platform";

/** While a transfer is on its way its lock's proof lands with no event that reads these lists again. */
const PENDING_POLL_MS = 15_000;

/** Read when drawn, so the labels follow the language in use. */
const actionLabel = (a: CardAction): string => C[a];

/** What a card's action signs with the wallet's keys; the others only read, open or close. */
const needsKeys = (a: CardAction): boolean => a === "finish" || a === "finishAll" || a === "checkAgain" || a === "recover";

const pendingText = (amount: string) => t("home.core.pending", { amount });

const ATTENTION = {
  failed: (kind: PendingKind) => `transfer.pending.failed.${kind}` as const,
  checking: (kind: PendingKind) => `transfer.pending.checking.${kind}` as const,
  late: (kind: PendingKind) => `transfer.pending.late.${kind}` as const,
};

const asksAttention = (p: PendingTransfer): p is PendingTransfer & { state: keyof typeof ATTENTION } => p.state === "failed" || p.state === "checking" || p.state === "late";

/** A name in a sentence: isolated, so a right-to-left language keeps its `@` in place. */
export const nameIn = (name: string) => <bdi className="verbatim" dir="ltr">{name}</bdi>;

/** What to do about a payment nothing confirms, for `who` it names, or the recipient of an address. */
const unconfirmedAdvice = (tr: ReturnType<typeof useT>, name: string | undefined): ReactNode =>
  name ? tr.rich("transfer.pending.unconfirmed.advice", { name: nameIn(name) }) : tr("transfer.pending.unconfirmed.adviceAddress");

function useFlows(walletId: string) {
  const backend = useBackend();
  const shielded = shieldedFor(backend, walletId);
  const fund = fundFor(backend, walletId);
  return { shielded, fund, finisher: pendingFinisherFor(walletId, { shielded, platform: fund }) };
}

/** The wallet's own finish of its transfers: mounted with the wallet, whatever screen shows. */
export function PendingTransfersDriver({ walletId }: { walletId: string }) {
  const client = useQueryClient();
  const { finisher, shielded } = useFlows(walletId);
  useModel(finisher);
  const mover = moveFinisherFor(walletId, shielded);
  useModel(mover);
  const moves = useShieldedMoves(walletId);
  const status = useShieldedStatus(walletId);
  const fundsRead = usePendingPlatformFunds(walletId);
  const s = status.isError ? null : (status.data ?? null);
  const shields = s ? s.pendingShields : null;
  const funds = fundsRead.isError ? null : (fundsRead.data ?? null);
  const shieldReady = s !== null && s.active && s.ready && !shieldedSyncing(s);
  useEffect(() => finisher.update({ shields, funds, shieldReady }), [finisher, shields, funds, shieldReady]);
  // A move out of Shielded left unfinished runs the rest by itself.
  // Not while a payment of unknown outcome lost its record: the engine refuses the finish then. Nor while a phone's
  // sync waits for Wi-Fi, or may: the Dash wallet would not see the Dash come in.
  const goesOn = useSyncGoesOn((moves.data?.length ?? 0) > 0);
  const moverReady = shieldReady && goesOn;
  const unrecorded = (s?.unrecordedSpends.length ?? 0) > 0;
  useEffect(() => mover.update(moves.isError ? null : moves.data, moverReady, unrecorded), [mover, moves.data, moves.isError, moverReady, unrecorded]);
  // Only a transfer still on its way changes by itself: one that failed, waits for the user or is
  // Checking waits for an action, and the events of that action read the lists again.
  const waiting = finisher.transfers.some((p) => p.state === "pending");
  useEffect(() => {
    if (!waiting) return;
    const id = setInterval(() => {
      void client.invalidateQueries({ queryKey: keys.shieldedStatus(walletId) });
      void client.invalidateQueries({ queryKey: keys.pendingPlatformFunds(walletId) });
    }, PENDING_POLL_MS);
    return () => clearInterval(id);
  }, [client, walletId, waiting]);
  return null;
}

/** This install's transfers and a restore's, as the balance rows and sheets show them. */
function usePending(walletId: string) {
  const flows = useFlows(walletId);
  useModel(flows.finisher);
  useModel(flows.shielded);
  useModel(flows.fund);
  const status = useShieldedStatus(walletId);
  const query = useUnfinishedTransfers(walletId);
  const restored = query.isSuccess ? withoutPendingShields(query.data, status.data?.pendingShields) : null;
  return { ...flows, transfers: flows.finisher.transfers, restored };
}

/** What is on its way to each balance, in duffs, for its row's caption: what goes on by itself or waits
 * for the user's Finish. What failed, may already have landed, or is late says so on Home instead.
 * `present`: any transfer to that balance at all, so a quiet row shows for as long as one is listed.
 * `inFlight`: what Home's total keeps, out of the Dash wallet and in no balance yet: this device's locks
 * proved on the chain, and a restore's the chain shows ready or confirming; never one still being
 * checked, which a balance may already hold. */
export function usePendingAmounts(walletId: string): { amounts: Record<Pool, number>; present: Record<Pool, boolean>; inFlight: number; inFlightTo: Record<Pool, number>; stalledTo: Record<Pool, number> } {
  const { transfers, restored } = usePending(walletId);
  const amounts: Record<Pool, number> = { shielded: 0, platform: 0 };
  const present: Record<Pool, boolean> = { shielded: false, platform: false };
  for (const p of transfers) {
    present[p.kind] = true;
    // A payment to someone else keeps the row (its Finish is there) but is never this wallet's money.
    if (paysOther(p)) continue;
    if (p.state === "pending" || p.state === "needsUser") amounts[p.kind] += p.duffs;
  }
  const locks = restoredPending(restored);
  for (const l of locks) {
    present[lockPool(l.kind)] = true;
    amounts[lockPool(l.kind)] += l.duffs;
  }
  const to = (pool: Pool) =>
    inFlightDuffs(
      transfers.filter((p) => p.kind === pool),
      locks.filter((l) => lockPool(l.kind) === pool),
    );
  const inFlightTo = { shielded: to("shielded"), platform: to("platform") };
  // Out of the Dash wallet but stopped on the way (failed, late): in the total, said on Home's card.
  const stalledTo: Record<Pool, number> = { shielded: 0, platform: 0 };
  for (const p of transfers) if (p.proved && (p.state === "failed" || p.state === "late") && !paysOther(p)) stalledTo[p.kind] += p.duffs;
  return { amounts, present, inFlight: inFlightDuffs(transfers, locks), inFlightTo, stalledTo };
}

/** Why a Finish the user taps can't run now: the wallet's keys are not here, the flow runs another call, holds a result not seen yet
 * (a finish would replace it), or Shielded is still syncing. `null` when it can. */
function finishWhy({ kind, txid }: Pick<PendingTransfer, "kind" | "txid">, shielded: ShieldedFlow, fund: PlatformFundFlow, syncing: string | null, keyless: boolean): string | null {
  if (keyless) return t("home.keysFirst");
  const flow = kind === "shielded" ? shielded : fund;
  const looksUpAnother = kind === "shielded" && shielded.looking !== null && shielded.looking !== txid;
  if (flow.running || flow.quietRunning || looksUpAnother) return kind === "shielded" ? S.card.why.busy : F.card.busy;
  if (flow.unseen) return kind === "shielded" ? S.unseen : F.unseen;
  return kind === "shielded" ? syncing : null;
}

/** The visible flow's run of a finish, as the finisher records it: `null` when the user cancelled. */
/** Who a pending payment pays, as its review named them: the username Send paid, never its address. */
const recipientName = (p: PendingTransfer): string | undefined => (p.recipientUser ? tipName(p.recipientUser) : undefined);

/** What a pending transfer's Finish approves: its amount, and its recipient where it pays one. */
const pendingWords = (p: PendingTransfer, exact: (duffs: number) => string): StepSummary => {
  const duffs = amountNamed(p);
  return {
    head: duffs === undefined ? t("pay.earlier.finishGo") : t("components.pinStep.finish", { amount: exact(duffs) }),
    tail: p.recipient ? t("components.pinStep.tail.send", { who: recipientName(p) ?? p.recipient }) : "",
  };
};

async function visibleFinish(pressed: PendingTransfer, { shielded, fund, finisher }: ReturnType<typeof useFlows>, words: (p: PendingTransfer) => StepSummary, opens?: () => void): Promise<UserFinish | null> {
  const { kind, txid } = pressed;
  const flow = kind === "shielded" ? shielded : fund;
  if (flow.running) return null;
  shielded.stopLooking();
  let receives: ReceivesNow | undefined;
  if (kind === "shielded" && pressed.recipient && pressed.recipientUser) {
    const now = await shielded.lookUp(txid, pressed.recipientUser, pressed.recipient);
    if (now === "dropped" || flow.running) return null;
    if (now !== "same") receives = now;
  }
  // As it is listed now: another payment to them may have been made meanwhile.
  const listed = finisher.transfers.find((x) => x.kind === kind && x.txid === txid);
  // Gone, for good or for a moment: nothing to ask about it, and nothing is sent unasked.
  if (!listed && receives) return null;
  const p = listed ?? pressed;
  // Whom it pays can't be read any more: its row says so.
  if (p.recipient !== pressed.recipient) return null;
  opens?.();
  const said = words(p);
  // Pressed on a row of another sheet (a balance's, Home's): the request names that row's transfer.
  flow.grants.name(namedElsewhere(said));
  if (kind === "shielded") await shielded.resume(txid, p.recipient ?? undefined, p.paymentPlan ?? undefined, recipientName(p), { duffs: amountNamed(p) ?? null, since: p.paidSince, ...(p.recipientUser && { user: p.recipientUser }), receives, named: namedElsewhere(said) });
  else await fund.resume(txid);
  if (flow.step === "refused") return { kind: "refused", error: flow.error, ran: true };
  if (flow.step !== "done") return null;
  if (kind === "shielded") return shielded.result?.kind === "shield" ? { kind: "ran", outcome: shielded.result.outcome } : null;
  return fund.outcome ? { kind: "ran", outcome: fund.outcome } : null;
}

/** A Finish still looking up where its recipient receives ends with the sheet or page it was pressed in. */
function useLookUpEnds(shielded: ShieldedFlow) {
  useEffect(() => () => shielded.stopLooking(), [shielded]);
}

/** The user's Finish of the open payment `txid` from another screen that hosts the Shielded sheet, and why it
 * can't run now. */
export function useFinishPayment(walletId: string, network: NetworkInfo) {
  const { shielded, fund, finisher, transfers } = usePending(walletId);
  useLookUpEnds(shielded);
  const clear = useFormats(network, "exact", true);
  const syncing = shieldedWaitText(useShieldedStatus(walletId).data);
  const keyless = useKeyless(walletId);
  const of = (txid: string) => transfers.find((p) => p.kind === "shielded" && p.txid === txid);
  return {
    /** Its Finish first shows that the recipient was paid again since, and pays the address `to`. */
    reviews: (txid: string, to: string | null) => !!of(txid)?.paidSince && of(txid)?.recipient === to,
    why: (txid: string) => (of(txid) ? finishWhy({ kind: "shielded", txid }, shielded, fund, syncing, keyless) : t("pay.earlier.checking")),
    busy: (txid: string) => shielded.looking === txid,
    /** `opens`: its sheet opens now. */
    run: (txid: string, opens?: () => void) => {
      const p = of(txid);
      if (p) void finisher.byUser(p.kind, p.txid, () => visibleFinish(p, { shielded, fund, finisher }, (now) => pendingWords(now, clear.duffs), opens));
    },
  };
}

/** One the user said arrived is listed no more, unless they correct that in its details. */
const listedToFinish = (p: PendingTransfer) => !asksAttention(p) && !p.said?.arrived;

/** Whether `PendingTransfersPart` lists something for each balance. */
export function usePendingListed(walletId: string): Record<Pool, boolean> {
  const { transfers, restored } = usePending(walletId);
  const model = useModel(recoveryFor(useBackend(), walletId));
  const listed = (pool: Pool) => transfers.some((p) => p.kind === pool && listedToFinish(p)) || pendingView(restored, model.state, pool, () => "") !== null;
  return { shielded: listed("shielded"), platform: listed("platform") };
}

/** A balance's sheet: what is on its way to it, with Finish where only the user can finish it. */
export function PendingTransfersPart({ walletId, network, pool, onFinishing }: { walletId: string; network: NetworkInfo; pool: Pool; onFinishing: () => void }) {
  const compact = useCompact();
  const tr = useT();
  const { shielded, fund, finisher, transfers, restored } = usePending(walletId);
  useLookUpEnds(shielded);
  const model = recoveryFor(useBackend(), walletId);
  useModel(model);
  useRecoveryWords(model, network);
  const fmt = useFormats(network);
  const clear = useFormats(network, "exact", true);
  const status = useShieldedStatus(walletId);
  const errorText = (e: unknown) => shieldedErrorText(e, fmt.credits, fmt.duffs, undefined, shieldedWait(status.data), false, false, false, { chain: fmt.shown.chain, balance: fmt.mask });
  const syncing = shieldedWaitText(status.data);
  const keyless = useKeyless(walletId);
  const [details, setDetails] = useState(false);
  const [review, setReview] = useState<UnfinishedLock[] | null>(null);
  const own = transfers.filter((p) => p.kind === pool && listedToFinish(p));
  const view = pendingView(restored, model.state, pool, errorText);
  if (own.length === 0 && !view) return null;
  // A restore's lock with a recovery plan pays its leftover to this wallet: the user confirms that first.
  const reviewed = (locks: UnfinishedLock[], go: () => void) => (locks.some((l) => l.recoveryPlan) ? setReview(locks) : go());
  const finishOwn = (p: PendingTransfer) => void finisher.byUser(p.kind, p.txid, () => visibleFinish(p, { shielded, fund, finisher }, (now) => pendingWords(now, clear.duffs), onFinishing));
  const run: Partial<Record<CardAction, () => void>> = {
    finish: () => view?.lock && reviewed([view.lock], () => view.lock && void model.finish(view.lock).then(() => model.state.kind === "idle" && device.haptic("success"))),
    finishAll: () => {
      const ready = view?.locks.filter((l) => l.state === "ready") ?? [];
      return view && reviewed(ready, () => void model.finishAll());
    },
    checkAgain: () => view && reviewed(view.unanswered, () => void model.checkAgain(view.unanswered)),
    details: () => setDetails(true),
    retry: () => void model.retry(),
    dismiss: () => model.dismiss(),
  };
  // One lock to finish and nothing else to do: its Finish sits on its row.
  const inlineFinish = view !== null && view.actions.length === 1 && view.actions[0] === "finish" && view.lock !== null;
  return (
    <div className="pending-transfers" data-testid={`pending-${pool}`}>
      {own.map((p) => {
        const why = finishWhy(p, shielded, fund, syncing, keyless);
        const busy = shielded.looking === p.txid;
        return (
          <p
            key={p.txid}
            className="pending-transfer-row"
            data-testid="pending-row"
            data-state={p.state}
            {...summaryMark(pendingWords(p, fmt.duffs).head, pendingWords(p, fmt.duffs).tail)}
          >
            {p.recipientUnavailable ? (
              <span className="pending-transfer-amount">{t("pay.route.recipientUnavailable")}</span>
            ) : p.recipient ? (
              <span className="pending-transfer-amount">
                {tr.rich(p.state === "unconfirmed" ? "transfer.pending.unconfirmed.to" : "pay.route.pendingTo", {
                  recipient: recipientName(p) ? <bdi className="verbatim pending-transfer-name" dir="ltr">{recipientName(p)}</bdi> : compact ? <AddressLine address={p.recipient} /> : <bdi className="withdraw-to" dir="ltr">{p.recipient}</bdi>,
                })}
              </span>
            ) : (
              <bdi dir="ltr" className="pending-transfer-amount">
                {pendingText(fmt.duffs(p.duffs))}
              </bdi>
            )}
            {(p.state === "needsUser" || (p.recipient && p.state === "pending")) && !p.recipientUnavailable && !p.said && (
              <DashButton variant="tintedBlue" size="small" className="asks-network" data-testid="pending-finish" arm busy={busy} disabled={busy || why !== null} why={why} onClick={() => finishOwn(p)}>
                <span>{p.recipient ? t("pay.route.card.finish") : S.card.finish}</span>
              </DashButton>
            )}
            {p.state === "unconfirmed" && (
              <span className="pending-transfer-unconfirmed" data-testid="pending-unconfirmed-note">
                <strong>{t("transfer.pending.unconfirmed.status")}</strong> {p.said ? tr("pay.earlier.saidNotArrived") : unconfirmedAdvice(tr, recipientName(p))}
              </span>
            )}
          </p>
        );
      })}
      {view?.locks.filter((l) => !view.unanswered.includes(l)).map((l) => (
        <p key={lockKey(l)} className="pending-transfer-row" data-testid="pending-restored-row" data-state={l.state}>
          <bdi dir="ltr" className="pending-transfer-amount">
            {pendingText(fmt.duffs(l.duffs))}
          </bdi>
          {inlineFinish && l === view.lock && (
            <DashButton variant="tintedBlue" size="small" data-testid="unfinished-finish" arm disabled={keyless} why={keyless ? t("home.keysFirst") : null} onClick={run.finish}>
              {actionLabel("finish")}
            </DashButton>
          )}
        </p>
      ))}
      {view?.line && (
        <p className={view.line.problem ? "form-problem" : "field-hint"} role={view.line.problem ? "alert" : "status"} data-testid="pending-restored-line">
          {view.line.text}
        </p>
      )}
      {model.running && model.preparing.shown && (
        <p className="field-hint" role="status" data-testid="transfer-preparing">
          {preparingText()}
        </p>
      )}
      {view && view.actions.length > 0 && !inlineFinish && (
        <div className="pending-transfer-actions">
          {view.actions.map((a) => (
            <DashButton key={a} variant="tintedBlue" size="small" data-testid={`unfinished-${a}`} arm disabled={keyless && needsKeys(a)} why={keyless && needsKeys(a) ? t("home.keysFirst") : null} onClick={run[a]}>
              {actionLabel(a)}
            </DashButton>
          ))}
        </div>
      )}
      {details && <PendingTransfersSheet model={model} walletId={walletId} network={network} onClose={() => setDetails(false)} />}
      {review && <RestoreDestination locks={review} model={model} format={clear.duffs} close={() => setReview(null)} />}
    </div>
  );
}

interface AttentionLine {
  /** React's key: unique per line. */
  key: string;
  id: string;
  text: ReactNode;
  action: string;
  disabled?: boolean;
  why?: string | null;
  busy?: boolean;
  run: () => void;
}

/** Lines that only say where something is (on its way, a result not seen yet): the transfer disc. Every
 * other line is something that failed, can't be confirmed or is late: the warning disc. */
const CALM_LINES = new Set(["route-waiting", "shielded-unseen", "platform-fund-unseen", "platform-move-unseen"]);

/** Draws again when the first of `times` (ms) passes. */
function useLateTick(times: number[]) {
  const [, tick] = useState(0);
  const next = Math.min(...times.filter((t) => t > Date.now()));
  useEffect(() => {
    if (!Number.isFinite(next)) return;
    const id = setTimeout(() => tick((n) => n + 1), next - Date.now());
    return () => clearTimeout(id);
  }, [next]);
}

/** What a lock's Finish takes: what is left of it, else its whole value. */
const lockDuffs = (l: UnfinishedLock) => (l.remainingCredits !== null ? creditsToDuffs(l.remainingCredits) : l.duffs);

/** What each of the recovery's requests approves, in this screen's amounts: a lock with a recovery
 * plan is recovered to the wallet's own Shielded balance; one without is finished; a recover moves the
 * credits its question showed. One lock per request, so each PIN step names its own amount. */
function useRecoveryWords(model: RecoveryModel, network: NetworkInfo) {
  const tr = useT();
  const exact = useFormats(network, "exact", true);
  model.describe = (ask) =>
    ask.kind === "all"
      ? { head: tr("components.pinStep.finishTransfers", { amount: exact.duffs(Number(grantCapDuffs([{ kind: "platformOp", ...ask.cap }]))) }), tail: "" }
      : ask.kind === "recover"
      ? { head: tr("components.pinStep.recover", { amount: exact.duffs(creditsToDuffs(ask.credits)) }), tail: tr("components.pinStep.recoverToPlatform") }
      : ask.lock.recoveryPlan
        ? { head: tr("components.pinStep.recover", { amount: exact.duffs(ask.lock.duffs) }), tail: tr("components.pinStep.recoverTo") }
        : { head: tr("components.pinStep.finish", { amount: exact.duffs(lockDuffs(ask.lock)) }), tail: "" };
}

/** Home's lines for what needs the user, and the sheets their actions open. */
export function TransferAttention({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  const tr = useT();
  const compact = useCompact();
  const amountOf = useNoticeAmount(network);
  const backend = useBackend();
  const { shielded, fund, finisher, transfers, restored } = usePending(walletId);
  useLookUpEnds(shielded);
  const keyless = useKeyless(walletId);
  const model = recoveryFor(backend, walletId);
  useModel(model);
  useRecoveryWords(model, network);
  const brief = useFormats(network, "brief");
  const fmt = useFormats(network);
  const clear = useFormats(network, "exact", true);
  const [details, setDetails] = useState(false);
  const [, setHidden] = useState(0);
  const [review, setReview] = useState<UnfinishedLock[] | null>(null);
  const reviewed = (locks: UnfinishedLock[], go: () => void) => (locks.some((l) => l.recoveryPlan) ? setReview(locks) : go());
  const status = useShieldedStatus(walletId);
  const errorText = (e: unknown) => shieldedErrorText(e, fmt.credits, fmt.duffs, undefined, shieldedWait(status.data), false, false, false, { chain: fmt.shown.chain, balance: fmt.mask });
  useEffect(() => model.settle(restored), [model, restored]);
  const move = moveFor(backend, walletId);
  const transfer = transferFor(backend, walletId);
  const { activity, block } = usePlatformHold(walletId, move);
  // Activity settles a retained `pending` move: when it changes, when a move turns pending (the rows
  // read may already have shown it settled) and when the sheet closes.
  useEffect(() => move.settle(activity.data), [move, activity.data, move.pending, move.open]);
  // The same for a retained `pending` move into Shielded.
  const platformShield = platformShieldFor(backend, walletId);
  useModel(platformShield);
  useEffect(() => platformShield.settle(activity.data), [platformShield, activity.data, platformShield.pending, platformShield.open]);
  const platformKnown = known(usePoolBalances(walletId).platform);
  const s = status.data ?? null;
  const checkFailed = platformKnown && block === "failed" && !move.running;
  const showRoute = shieldedRoute(shielded.kind);
  const routeLines = useRouteAttention(walletId, network);
  const mover = moveFinisherFor(walletId, shielded);
  useModel(mover);

  const lines: AttentionLine[] = [];
  const syncing = shieldedWaitText(s);
  for (const p of transfers) {
    if (p.state === "unconfirmed" && !p.said && !paymentLineHidden(walletId, p.txid)) {
      const name = recipientName(p);
      const who = name ? nameIn(name) : null;
      const amount = p.delivers === undefined ? null : amountOf(p.delivers);
      const cannotConfirm = () => (who ? tr.rich("transfer.pending.unconfirmed.line", { name: who, amount }) : tr.rich("transfer.pending.unconfirmed.lineAddress", { amount }));
      lines.push({
        key: `unconfirmed:${p.txid}`,
        id: "pending-unconfirmed",
        text: amount ? cannotConfirm() : <><strong>{t("transfer.pending.unconfirmed.status")}</strong> {unconfirmedAdvice(tr, name)}</>,
        action: t("transfer.pending.unconfirmed.hide"),
        run: () => {
          hidePaymentLine(walletId, p.txid);
          setHidden((n) => n + 1);
        },
      });
    }
    if (!asksAttention(p)) continue;
    const why = finishWhy(p, shielded, fund, syncing, keyless);
    const busy = shielded.looking === p.txid;
    const named = amountNamed(p);
    lines.push({
      key: `${p.kind}:${p.txid}`,
      id: `pending-${p.state}`,
      text: named === undefined ? tr("transfer.shielded.unrecorded.title") : tr.rich(ATTENTION[p.state](p.kind), { amount: amountOf(named) }),
      action: p.state === "failed" ? t("transfer.pending.tryAgain") : p.state === "checking" ? S.card.checkAgain : S.card.finish,
      busy,
      disabled: busy || why !== null || p.recipientUnavailable === true || !!p.said,
      why: p.recipientUnavailable ? t("pay.route.recipientUnavailable") : p.said ? t("pay.earlier.saidNotArrived") : why,
      run: () => void finisher.byUser(p.kind, p.txid, () => visibleFinish(p, { shielded, fund, finisher }, (now) => pendingWords(now, clear.duffs))),
    });
  }
  const prefs = useUi((s) => s.prefs);
  const recoverOff = !isExperimentalEnabled(prefs, network, "shieldedRemainderRecover");
  const restoredLine = attentionView(restored, model.state, brief.duffs, errorText, recoverOff);
  if (restoredLine) {
    const checking = restored?.locks.filter((l) => l.origin === "restored" && l.state === "checking") ?? [];
    const run: Partial<Record<CardAction, () => void>> = {
      retry: () => void model.retry(),
      checkAgain: () => reviewed(checking, () => void model.checkAgain(checking)),
      recover: () => restoredLine.lock && void model.askRecover(restoredLine.lock, fmt.duffs),
      details: () => setDetails(true),
    };
    lines.push({ key: `restored-${restoredLine.kind}`, id: `restored-${restoredLine.kind}`, text: restoredLine.text, action: actionLabel(restoredLine.action), disabled: model.running || (keyless && needsKeys(restoredLine.action)), why: keyless && needsKeys(restoredLine.action) ? t("home.keysFirst") : null, run: run[restoredLine.action] ?? (() => undefined) });
  }
  // A restore's transfer the user left unfinished past its time: Home asks once, with Finish (Details for several).
  const readyRestored = restoredPending(restored).filter((l) => l.state === "ready");
  const lateAt = (l: UnfinishedLock) => finisher.seenAt(`restored:${lockKey(l)}`) + LATE_MS;
  const late = readyRestored.filter((l) => Date.now() >= lateAt(l));
  useLateTick(readyRestored.map(lateAt));
  if (late.length > 0 && !restoredLine) {
    const total = late.reduce((n, l) => n + l.duffs, 0);
    const kind: PendingKind = late.every((l) => lockPool(l.kind) === "platform") ? "platform" : "shielded";
    lines.push({
      key: "restored-late",
      id: "restored-late",
      text: tr.rich(ATTENTION.late(kind), { amount: amountOf(total) }),
      action: late.length === 1 ? actionLabel("finish") : actionLabel("details"),
      disabled: model.running || (keyless && late.length === 1),
      why: keyless && late.length === 1 ? t("home.keysFirst") : null,
      run: () => (late.length === 1 ? reviewed(late, () => void model.finish(late[0])) : setDetails(true)),
    });
  }
  lines.push(...routeLines);
  if (shielded.unseen) lines.push({ key: "shielded-unseen", id: "shielded-unseen", text: S.unseen, action: S.show, run: () => (showRoute === "send" ? shielded.begin("send") : transfer.start(showRoute)) });
  if (fund.unseen) lines.push({ key: "platform-fund-unseen", id: "platform-fund-unseen", text: F.unseen, action: F.show, run: () => transfer.start("coreToPlatform") });
  if (move.unseen) lines.push({ key: "platform-move-unseen", id: "platform-move-unseen", text: M.unseen, action: M.show, run: () => transfer.start("platformToCore") });
  if (checkFailed) lines.push({ key: "platform-move-why", id: "platform-move-why", text: M.check.failed, action: M.check.again, run: () => void activity.refetch() });

  return (
    <>
      <GrantSheet grants={model.grants} />
      <ShieldedSheet flow={shielded} walletId={walletId} network={network} status={s} />
      <ShieldedMoveNotices mover={mover} flow={shielded} network={network} keyless={keyless} />
      {/* A phone: a notice row for each line. Each action may sign or send at once, so it is its own
          button and the row itself opens nothing. */}
      {compact &&
        lines.map((l) => (
          <NoticeRow
            key={l.key}
            testId={l.id}
            icon={CALM_LINES.has(l.id) ? "transfer" : "warning"}
            tone={CALM_LINES.has(l.id) ? "accent" : "reward"}
            title={l.text}
            action={{ label: l.action, testId: `${l.id}-action`, run: l.run, busy: l.busy, disabled: l.disabled, why: l.why }}
            transferAttention
          />
        ))}
      {!compact && lines.length > 0 && (
        <section className="platform-card card-l1 transfer-attention" data-testid="transfer-attention">
          {lines.map((l) => (
            <p key={l.key} className="platform-card-text transfer-attention-line" data-testid={l.id} role="status">
              <span className="transfer-attention-text">{l.text}</span>
              <DashButton variant="tintedBlue" size="small" className="asks-network" data-testid={`${l.id}-action`} busy={l.busy} disabled={l.disabled} why={l.why ?? null} onClick={l.run}>
                <span>{l.action}</span>
              </DashButton>
            </p>
          ))}
        </section>
      )}
      {details && <PendingTransfersSheet model={model} walletId={walletId} network={network} onClose={() => setDetails(false)} />}
      {review && <RestoreDestination locks={review} model={model} format={clear.duffs} close={() => setReview(null)} />}
      <RecoverConfirmSheet model={model} format={clear.duffs} />
    </>
  );
}

export function PendingTransfersSheet({ model, walletId, network, onClose }: { model: RecoveryModel; walletId: string; network: NetworkInfo; onClose: () => void }) {
  const discreet = useUi((s) => s.discreet);
  const [review, setReview] = useState<UnfinishedLock[] | null>(null);
  const tr = useT();
  useModel(model);
  useRecoveryWords(model, network);
  const query = useUnfinishedTransfers(walletId);
  const keyless = useKeyless(walletId);
  const fmt = useFormats(network);
  const clear = useFormats(network, "exact", true);
  const status = useShieldedStatus(walletId);
  const errorText = (e: unknown) => shieldedErrorText(e, fmt.credits, fmt.duffs, undefined, shieldedWait(status.data), false, false, false, { chain: fmt.shown.chain, balance: fmt.mask });
  const prefs = useUi((s) => s.prefs);
  const recoverOff = !isExperimentalEnabled(prefs, network, "shieldedRemainderRecover");
  const rows = sheetRows(query.isSuccess ? withoutPendingShields(query.data, status.data?.pendingShields) : null, model.results);
  const failed = model.state.kind === "failed" ? model.state.error : null;
  const copy = sheetCopy(
    rows.map((r) => r.lock),
    recoverOff,
    network.kind === "mainnet",
  );
  // With balances hidden the rows don't say their amounts: a request then opens as a sheet of its own, which does.
  return (
    <Sheet title={C.sheet.title} width="medium" testId="unfinished-sheet" grants={discreet ? undefined : model.grants} onClose={onClose}>
      {review && <RestoreDestination locks={review} model={model} format={clear.duffs} close={() => setReview(null)} />}
      {copy.intros.map((l) => (
        <p key={l.kind} className="sheet-text" data-testid="unfinished-intro-recover">
          {l.text}
        </p>
      ))}
      {query.data && query.data.unread.length > 0 && (
        <p className="field-hint" role="status" data-testid="unfinished-unread">
          {unreadText(query.data.unread)}
        </p>
      )}
      <dl className="detail-list card-l1" data-testid="unfinished-rows">
        {rows.map(({ lock, result }) => {
          const key = lockKey(lock);
          const recovered = model.results.get(key)?.recovered === true;
          const note = model.notes.get(key);
          const finished = result?.kind === "applied" || result?.kind === "reportedUsed" ? result.kind : null;
          const offHere = lock.state === "recoverable" && recoverOff;
          const action = finished ? null : lock.state === "ready" ? "finish" : lock.state === "checking" ? "checkAgain" : lock.state === "recoverable" && !recoverOff ? "recover" : null;
          const left = note?.kind === "tooSmall" ? note.credits : lock.state === "tooSmall" ? lock.remainingCredits : null;
          return (
            <div
              className="detail-row"
              key={key}
              data-testid="unfinished-row"
              data-state={finished ?? lock.state}
              // A Finish or Check again without a question first: its PIN step names this row's transfer.
              {...(action === "finish" || action === "checkAgain" ? summaryMark(tr("components.pinStep.finish", { amount: fmt.duffs(lockDuffs(lock)) })) : {})}
            >
              <dt className="detail-label">{C.sheet.kind[lock.kind]}</dt>
              <dd className="detail-value unfinished-row-value">
                <span>
                  {lock.remainingCredits !== null ? (
                    // What is left of the full value: the text follows the language, each amount left to right.
                    <span data-testid="unfinished-row-amount">
                      {tr.rich("onboarding.unfinished.sheet.rowLeft", {
                        left: <bdi dir="ltr">{fmt.duffs(creditsToDuffs(lock.remainingCredits))}</bdi>,
                        amount: <bdi dir="ltr">{fmt.duffs(lock.duffs)}</bdi>,
                      })}
                    </span>
                  ) : (
                    <bdi dir="ltr" data-testid="unfinished-row-amount">
                      {fmt.duffs(lock.duffs)}
                    </bdi>
                  )}{" "}
                  <span className="chip" data-testid="unfinished-row-state">
                    {offHere ? (network.kind === "mainnet" ? C.sheet.testNetworksOnly : tr("settings.experimental.disabledShort")) : C.sheet.state[lock.state]}
                  </span>
                </span>
                <CopyValue value={lock.txid} action={tr("home.unfinished.copyTxid")} mono truncate />
                {result && (
                  <p className={result.kind === "notApplied" ? "form-problem" : "field-hint"} role="status" data-testid="unfinished-row-result">
                    {resultText(result, errorText, recovered ? "platformAddress" : lock.kind)}
                  </p>
                )}
                {!finished && left !== null && (
                  <p className="field-hint" role="status" data-testid="unfinished-row-too-small">
                    {C.sheet.recoverTooSmall(fmt.duffs(creditsToDuffs(left)))}
                  </p>
                )}
                {!finished && note && note.kind !== "tooSmall" && (
                  <p className={note.kind === "failed" ? "form-problem" : "field-hint"} role="status" data-testid={`unfinished-row-recover-${note.kind}`}>
                    {recoverNoteText(note, fmt.duffs, network.kind === "mainnet")}
                  </p>
                )}
                {action && (
                  <div>
                    <DashButton
                      variant="tintedBlue"
                      size="small"
                      data-testid={`unfinished-row-${action}`} arm
                      disabled={model.running || keyless}
                      why={keyless ? tr("home.keysFirst") : null}
                      onClick={() => void (action === "recover" ? model.askRecover(lock, fmt.duffs, network.kind === "mainnet") : lock.recoveryPlan ? setReview([lock]) : model.finish(lock))}
                    >
                      {action === "finish" ? C.finish : action === "recover" ? C.recover : C.checkAgain}
                    </DashButton>
                  </div>
                )}
              </dd>
            </div>
          );
        })}
      </dl>
      {model.running && model.preparing.shown && (
        <p className="field-hint" role="status" data-testid="transfer-preparing">
          {preparingText()}
        </p>
      )}
      {failed !== null && rows.every((r) => r.result?.kind !== "notApplied") && (
        <p className="form-problem" role="alert" data-testid="unfinished-sheet-error">
          {errorText(failed)}
        </p>
      )}
      {copy.footers.map((l) => (
        <p key={l.kind} className="field-hint" data-testid="unfinished-footer-recover">
          {l.text}
        </p>
      ))}
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" data-testid="unfinished-close" onClick={onClose}>
          {C.sheet.close}
        </DashButton>
      </div>
    </Sheet>
  );
}

function RestoreDestination({ locks, model, format, close }: { locks: UnfinishedLock[]; model: RecoveryModel; format: (duffs: number) => string; close: () => void }) {
  const tr = useT();
  const amount = format(locks.filter((lock) => lock.recoveryPlan).reduce((total, lock) => total + lock.duffs, 0));
  // Each lock's request names its own recovery (`useRecoveryWords`), after the question has closed.
  return <QuestionSheet title={tr("pay.route.restoreTitle")} text={tr("pay.route.restoreText", { amount })} confirm={tr("pay.route.restoreConfirm")} testId="restore-destination" confirmTestId="restore-to-self" arm onClose={close} onConfirm={() => { close(); void model.checkAgain(locks); }} />;
}

/** MG's confirmation of a recover: the amount Platform's proved state showed left just now. */
function RecoverConfirmSheet({ model, format }: { model: RecoveryModel; format: (duffs: number) => string }) {
  useModel(model);
  const ask = model.asking;
  if (!ask) return null;
  return (
    <Sheet title={C.recoverConfirm.title} width="small" testId="recover-confirm" onClose={() => model.cancelRecover()}>
      <p className="sheet-text" data-testid="recover-confirm-text">
        {C.recoverConfirm.body(format(creditsToDuffs(ask.credits)))}
      </p>
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" data-testid="recover-confirm-cancel" onClick={() => model.cancelRecover()}>
          {C.recoverConfirm.cancel}
        </DashButton>
        <DashButton variant="tintedBlue" size="large" data-testid="recover-confirm-ok" arm onClick={() => void model.confirmRecover()}>
          {C.recoverConfirm.confirm}
        </DashButton>
      </div>
    </Sheet>
  );
}
