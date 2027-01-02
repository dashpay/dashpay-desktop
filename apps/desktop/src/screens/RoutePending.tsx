// A two-step payment on Home and in Activity (transfer/routePending.ts): one pending row To the
// recipient, its own sheet (Finish where only the user can, Cancel, Dismiss once it ended), the Dash
// balance sheet's Finish for one waiting on the user, and Home's one line for one in trouble.

import { sendWords } from "../components/sendWords";
import { summaryMark } from "../components/stepSummary";
import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { NetworkInfo, SendRouteView } from "../api/generated/types";
import { isAppError } from "../api/backend";
import { keys, useBackend, useKeyless, useLockStatus, useSendRoutes } from "../api/queries";
import { device } from "../app/device";
import { useCompact } from "../app/layout";
import { useUi } from "../app/ui";
import { AddressLine } from "../components/AddressLine";
import { DashButton } from "../components/basics";
import type { RowDecor } from "../components/history";
import { QuestionSheet, Sheet } from "../components/sheet";
import type { ActivityRow } from "../history/sourceRows";
import { t, useT } from "../i18n";
import { isAnswered, useAbandonedPayments, usePaymentSync } from "../api/queries";
import { useModel } from "../onboarding/model";
import { routeAttention, routeChip, routeIdOf, routeLateAt, routeNeedsUser, type RouteAttention } from "../transfer/routePending";
import { ArrivalSeen, arrivedAfterAll } from "./pay/ArrivalSeen";
import { EarlierWarning } from "./pay/EarlierPayment";
import { syncOffOf } from "./pay/paymentSync";
import { routeOpen } from "../api/pending";
import { useCancelWaits } from "./pay/cancelWaits";
import { autoRefusalText, finishCap, refusalAdds, resumeRefusalText, routeCancellable, routeErrorText, routeResumable, routeText, routeWaitsForSync, sendRouteFor, withRoute, type SendRouteFlow } from "./pay/sendRouteFlow";
import { useFormats } from "./ShieldedSheet";
import { GrantSheet } from "./tools/common";
import type { ReactNode } from "react";

const ATTENTION_TEXT: Record<RouteAttention, (amount: string) => string> = {
  notMoved: (amount) => t("pay.route.pending.notMoved", { amount }),
  refused: (amount) => t("pay.route.pending.refused", { amount }),
  unknown: (amount) => t("pay.route.pending.unknown", { amount }),
  waiting: (amount) => t("pay.route.pending.waiting", { amount }),
  short: (amount) => t("pay.route.pending.short", { amount }),
  late: (amount) => t("pay.route.pending.late", { amount }),
};

function useRoutes(walletId: string) {
  const b = useBackend();
  const flow = useModel(sendRouteFor(b, walletId));
  // A route Send's own sheet is showing on its way, or one being forgotten after its Done, stays out
  // of the lines and sheets until that sheet lets go.
  const routes = useSendRoutes(walletId).data?.filter((v) => v.id !== flow.watched && v.id !== flow.forgetting) ?? null;
  const now = b.now().getTime();
  const e = flow.error?.call === "finish" ? flow.error : null;
  const code = e && isAppError(e.error) ? e.error.code : e ? "unknown" : null;
  return { flow, routes, now, refused: (v: SendRouteView): string | null => (e?.id === v.id ? code : null) };
}

/** "To <recipient>", the address on one line; `whole`: beside an action that pays it, a window shows every character. */
function ToRecipient({ address, whole = false }: { address: string; whole?: boolean }) {
  const tr = useT();
  const compact = useCompact();
  return (
    <span className="route-to">
      <span className="route-to-word">{tr("pay.route.pending.to")}</span> {whole && !compact ? <bdi className="withdraw-to" dir="ltr">{address}</bdi> : <AddressLine address={address} />}
    </span>
  );
}

/** The route whose row this is: its own, or once it was handed over and no answer came, its transaction's. */
const routeOf = (routes: readonly SendRouteView[] | null, row: { txid: string }): SendRouteView | undefined =>
  routes?.find((r) => `route:${r.id}` === row.txid || (r.state.kind === "unknown" && r.state.txid === row.txid));

/** History's side of the open payments: the routes (for `withRoutes`), a route row's decor, and the
 * sheet a route row opens. */
export function useRouteHistory(walletId: string) {
  const { flow, routes } = useRoutes(walletId);
  return {
    list: routes,
    /** Changes whenever what the routes show changes (a read may hand back the same objects). */
    key: (routes ?? []).map((v) => `${v.id}:${v.state.kind}:${v.auto.kind}`).join(","),
    decorate: (row: ActivityRow): RowDecor | undefined => {
      const v = routeOf(routes, row);
      if (!v) return undefined;
      const chip = routeChip(v);
      return {
        title: `${t("pay.route.pending.to")} ${v.recipient}`,
        titleNode: <ToRecipient address={v.recipient} />,
        note: chip === null ? undefined : t(chip === "notSent" ? "pay.route.pending.chipNotSent" : "pay.route.pending.chipUnknown"),
      };
    },
    /** Opens the payment's sheet for a route row, and for the transaction of one without an answer; `false` for any
     * other row. */
    open: (row: { txid: string }): boolean => {
      const id = routeIdOf(row) ?? routeOf(routes, row)?.id ?? null;
      if (id === null) return false;
      flow.show(id);
      return true;
    },
  };
}

/** Home's lines for payments in trouble: what happened, and Details (the payment's sheet).
 * `waitingNow`: a payment only the user's Finish sends asks as soon as it is ready (Pay). */
export function useRouteAttention(walletId: string, network: NetworkInfo, waitingNow = false) {
  const { flow, routes, now, refused } = useRoutes(walletId);
  const fmt = useFormats(network, "brief");
  // Draws again when the next payment turns late: nothing else may redraw Home then.
  const [, tick] = useState(0);
  const next = Math.min(...(routes ?? []).map(routeLateAt).filter((at): at is number => at !== null && at > now));
  useEffect(() => {
    if (!Number.isFinite(next)) return;
    const id = setTimeout(() => tick((n) => n + 1), next - now);
    return () => clearTimeout(id);
  }, [next, now]);
  return (routes ?? []).flatMap((v) => {
    const kind = routeAttention(v, now, refused(v)) ?? (waitingNow && routeNeedsUser(v, now, refused(v)) ? "waiting" : null);
    if (!kind) return [];
    return [{ key: `route:${v.id}`, id: `route-${kind}`, text: ATTENTION_TEXT[kind](fmt.duffs(v.amountDuffs)), action: t("activity.invalidSource.details"), run: () => flow.show(v.id) }];
  });
}

/** Whether `RouteFinishPart` lists a payment. */
export function useRouteFinishListed(walletId: string): boolean {
  const { routes, now, refused } = useRoutes(walletId);
  return (routes ?? []).some((v) => routeNeedsUser(v, now, refused(v)));
}

/** The Dash balance's sheet: payments whose step 2 only the user can send, each with Finish. */
export function RouteFinishPart({ walletId, network, onFinishing }: { walletId: string; network: NetworkInfo; onFinishing: () => void }) {
  const tr = useT();
  const client = useQueryClient();
  const { flow, routes, now, refused } = useRoutes(walletId);
  const fmt = useFormats(network);
  const clear = useFormats(network, "exact", true);
  const keyless = useKeyless(walletId);
  const waiting = (routes ?? []).filter((v) => routeNeedsUser(v, now, refused(v)));
  if (waiting.length === 0) return null;
  return (
    <div className="pending-transfers" data-testid="route-finish-part">
      {waiting.map((v) => (
        <p key={v.id} className="pending-transfer-row" data-testid="route-finish-row">
          <span className="route-finish-what">
            <ToRecipient address={v.recipient} whole />
            <bdi dir="ltr" className="route-finish-amount">
              {fmt.duffs(v.amountDuffs)}
            </bdi>
          </span>
          <DashButton
            variant="tintedBlue"
            size="small"
            data-testid="route-finish"
            disabled={flow.busy !== null || keyless}
            why={keyless ? tr("home.keysFirst") : null}
            onClick={() => {
              onFinishing();
              // This row is not the flow's review: its PIN step says what the row does.
              void flow.finish(v, sendWords(clear.duffs(v.amountDuffs), v.recipient)).then((done) => {
                if (done) device.haptic("success");
                return client.invalidateQueries({ queryKey: keys.sendRoutes(walletId) });
              });
            }}
          >
            {tr("pay.route.card.finish")}
          </DashButton>
        </p>
      ))}
    </div>
  );
}

/** Pay's one line per payment that needs the user: Home's lines, and one waiting on Finish at once. */
export function RouteLines({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  const lines = useRouteAttention(walletId, network, true);
  if (lines.length === 0) return null;
  return (
    <section className="platform-card card-l1 transfer-attention pay-route-lines" data-testid="pay-route-lines">
      {lines.map((l) => (
        <p key={l.key} className="platform-card-text transfer-attention-line" data-testid={l.id} role="status">
          <span className="transfer-attention-text">{l.text}</span>
          <DashButton variant="tintedBlue" size="small" data-testid={`${l.id}-action`} onClick={l.run}>
            {l.action}
          </DashButton>
        </p>
      ))}
    </section>
  );
}

/** The open payment's sheet, and the route flow's grant prompt: mounted on Home, Activity and Pay. */
export function RouteSheet({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  const { flow, routes } = useRoutes(walletId);
  const v = flow.shown === null ? null : (routes?.find((r) => r.id === flow.shown) ?? null);
  useEffect(() => flow.host(), [flow]);
  return (
    <>
      {v && <RouteSheetBody view={v} flow={flow} walletId={walletId} network={network} />}
      {flow.asking && <RouteWarning asking={flow.asking} walletId={walletId} network={network} />}
      <GrantSheet grants={flow.grants} />
    </>
  );
}

/** Before Finish: what may still go through to the recipient, abandoned since Start or without an answer. Once none
 * of it does any more the question goes, and nothing is paid until the user presses again. */
function RouteWarning({ asking: { view, warns: asked, answer }, walletId, network }: { asking: NonNullable<SendRouteFlow["asking"]>; walletId: string; network: NetworkInfo }) {
  const fmt = useFormats(network);
  const hidden = useUi((s) => s.discreet);
  const goes = useRef(false);
  const now = useAbandonedPayments(walletId, [view.recipient], null);
  /** As the last look that ended left them; a later one brings none back. */
  const standing = useRef(asked);
  if (isAnswered(now)) standing.current = standing.current.filter(({ txid }) => now.data!.some((p) => p.txid === txid && !p.arrived));
  const warns = standing.current;
  const over = warns.length === 0;
  useEffect(() => {
    if (over) answer(false);
  }, [over, answer]);
  if (over) return null;
  return (
    <EarlierWarning
      warns={warns.map((p) => ({ ...p, state: "warn" as const }))}
      waits={false}
      several={warns.every((p) => p.to !== null)}
      to={null}
      walletId={walletId}
      network={network}
      who={undefined}
      amount={(duffs) => <bdi dir="ltr">{fmt.duffs(duffs)}</bdi>}
      hidden={hidden}
      onGo={() => (goes.current = true, answer(true))}
      onClose={() => queueMicrotask(() => goes.current || answer(false))}
    />
  );
}

/** Before a payment without an answer is cancelled, or put away once its transaction is gone (`gone`): what Activity
 * says before an Abandon. */
export function UnknownAsk({ gone = false, onClose, onConfirm }: { gone?: boolean; onClose: () => void; onConfirm: () => void }) {
  const tr = useT();
  return (
    <QuestionSheet
      title={tr(gone ? "pay.route.cancelAsk.dismissTitle" : "pay.route.cancelAsk.title")}
      text={tr("pay.route.cancelAsk.mayGo")}
      confirm={tr(gone ? "pay.route.card.dismiss" : "pay.route.cancelAsk.confirm")}
      back={tr("pay.route.cancelAsk.keep")}
      testId="pay-route-cancel-ask"
      destructive
      confirmTestId="pay-route-cancel-yes"
      onConfirm={onConfirm}
      onClose={onClose}
    />
  );
}

function RouteSheetBody({ view: v, flow, walletId, network }: { view: SendRouteView; flow: SendRouteFlow; walletId: string; network: NetworkInfo }) {
  const compact = useCompact();
  const tr = useT();
  const client = useQueryClient();
  const fmt = useFormats(network, "exact", true);
  /** The payment as it stood when its Cancel or Dismiss asked. */
  const [asking, setAsking] = useState<SendRouteView | null>(null);
  const keyless = useKeyless(walletId);
  const encrypted = useLockStatus().data?.encrypted !== false;
  const masked = useFormats(network);
  const format = { credits: masked.credits, duffs: masked.duffs, chain: fmt.shown.chain, unit: fmt.shown.amountUnit };
  const unknown = v.state.kind === "unknown";
  // A refusal of this payment's last call, or of the engine's own step 2, while it is not settled.
  const last = flow.refusalOf(v.id);
  const own = last !== null && (routeOpen(v) || unknown) && refusalAdds(v, last.error) ? routeErrorText(last.error, last.call, format) : null;
  const refusal = own ?? resumeRefusalText(v, format) ?? autoRefusalText(v, format);
  const syncOff = syncOffOf(usePaymentSync(walletId, routeWaitsForSync(v)).data);
  // It may have been paid since the last read, and "Not paid yet" is not said of that.
  useEffect(() => {
    if (syncOff) void client.invalidateQueries({ queryKey: keys.sendRoutes(walletId) });
  }, [syncOff, client, walletId]);
  // On its way: no words but Pending. Otherwise what is known of the money.
  // One that waits for Resume, or for an unlock with the passphrase, says so instead.
  const onItsWay = v.state.kind === "sending" || (routeOpen(v) && refusal === null && !(v.state.kind === "ready" && (v.arrivedDuffs < v.amountDuffs || v.auto.kind !== "armed")) && v.auto.kind !== "awaitingPassphrase" && !syncOff);
  const text = onItsWay ? null : routeText(v, fmt.duffs, encrypted, syncOff);
  const waits = useCancelWaits<HTMLParagraphElement>(unknown && v.cancelWaits && flow.busy === "cancel");
  const after = () => void client.invalidateQueries({ queryKey: keys.sendRoutes(walletId) });
  // A cancelled payment shows as that at once, before the list is read again.
  const answered = (cancelled: SendRouteView | null) => {
    client.setQueryData<SendRouteView[]>(keys.sendRoutes(walletId), (all) => withRoute(all, cancelled));
    after();
  };
  // A refusal stays (Home's line keeps saying it) until the next call on the payment.
  const close = () => {
    flow.show(null);
    // A result the user has now seen is put away: a payment sent, or cancelled by them.
    if (refusal === null && (v.state.kind === "sent" || v.state.kind === "cancelled")) void flow.dismiss(v).then(after);
  };
  const dismiss = () =>
    void flow.dismiss(v).then(() => {
      after();
      if (flow.error === null) close();
    });
  const asReview = (facts: ReactNode) => (compact ? <div className="review-rows">{facts}</div> : facts);
  return (
    <Sheet title={tr(unknown ? "pay.result.title.unknown" : "pay.route.pending.title")} width="small" testId="route-sheet" grants={flow.grants} focusKey={flow.busy === "cancel" ? "cancels" : "payment"} onClose={close}>
      {/* A phone draws it as every review: one card of rows, Pending as history's chip (B2-24). */}
      {asReview(<>
      <dl className={compact ? "detail-list card-l1" : "detail-list"} data-testid="route-sheet-facts" data-state={v.state.kind} data-auto={v.auto.kind} {...summaryMark(tr("components.pinStep.action.send", { amount: fmt.duffs(v.amountDuffs) }), tr("components.pinStep.tail.send", { who: v.recipient }))}>
        <div className="detail-row">
          <dt className="detail-label">{tr("pay.route.confirm.to")}</dt>
          <dd className={compact ? "detail-value" : "detail-value withdraw-to"} data-testid="route-sheet-to">
            {compact ? <span className="address-full"><AddressLine address={v.recipient} /></span> : v.recipient}
          </dd>
        </div>
        <div className="detail-row">
          <dt className="detail-label">{tr("pay.route.confirm.amount")}</dt>
          <dd className="detail-value" data-testid="route-sheet-amount">
            <bdi dir="ltr" data-headline="">{fmt.duffs(v.amountDuffs)}</bdi>
            {onItsWay && (
              <>
                {" "}
                <span className={compact ? "chip chip-info" : "chip"} data-testid="route-sheet-pending">
                  {tr("pay.route.pending.chip")}
                </span>
              </>
            )}
          </dd>
        </div>
        {v.state.kind === "ready" && v.auto.kind !== "armed" && (
          <div className="detail-row review-summary-total">
            <dt className="detail-label">{tr("transfer.review.rows.totalAtMost")}</dt>
            <dd className="detail-value" data-testid="route-sheet-total">
              <bdi dir="ltr">{fmt.duffs(finishCap(v))}</bdi>
            </dd>
          </div>
        )}
      </dl>
      {text && (
        <p ref={waits.ref} className="sheet-text" data-testid="route-sheet-text" role="status" style={{ minHeight: waits.minHeight }}>
          {waits.says ? tr("pay.route.card.cancelWaits") : text}
        </p>
      )}
      {refusal && (
        <p className="form-problem" role="alert" data-testid="route-sheet-refused">
          {refusal}
          <ArrivalSeen walletId={walletId} txid={arrivedAfterAll(own !== null ? last?.error : v.auto.kind === "refused" ? v.auto.error : null)} />
        </p>
      )}
      </>)}
      <div className="sheet-actions">
        {routeCancellable(v) && (
          <DashButton variant="tintedGray" size="large" data-testid="route-sheet-cancel" disabled={flow.busy !== null} onClick={() => setAsking(v)}>
            {tr("pay.route.card.cancel")}
          </DashButton>
        )}
        {routeResumable(v) && (
          <DashButton variant="filledBlue" size="large" data-testid="route-sheet-finish" arm disabled={flow.busy !== null || (keyless && !unknown)} why={keyless && !unknown ? tr("home.keysFirst") : null} onClick={() => void flow.resume(v).then(after)}>
            {flow.busy === "finish" || flow.busy === "resume" ? tr("pay.route.card.finishing") : tr("pay.route.card.finish")}
          </DashButton>
        )}
        {!routeCancellable(v) && (
          <DashButton variant="filledBlue" size="large" data-testid="route-sheet-dismiss" disabled={flow.busy !== null} onClick={() => (unknown ? setAsking(v) : dismiss())}>
            {tr("pay.route.card.dismiss")}
          </DashButton>
        )}
      </div>
      {asking?.state.kind === "unknown" && <UnknownAsk gone={!routeCancellable(asking)} onClose={() => setAsking(null)} onConfirm={() => (setAsking(null), routeCancellable(asking) ? void flow.cancel(asking).then(answered) : dismiss())} />}
      {asking && asking.state.kind !== "unknown" && (
        <QuestionSheet
          title={tr("pay.route.cancelAsk.title")}
          text={tr("pay.route.cancelAsk.text")}
          confirm={tr("pay.route.cancelAsk.confirm")}
          back={tr("pay.route.cancelAsk.keep")}
          testId="pay-route-cancel-ask"
          destructive
          confirmTestId="pay-route-cancel-yes"
          onConfirm={() => {
            setAsking(null);
            void flow.cancel(asking).then(answered);
          }}
          onClose={() => setAsking(null)}
        />
      )}
    </Sheet>
  );
}
