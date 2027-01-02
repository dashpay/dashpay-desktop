// Pay ▸ Payment request (BIP70/BIP72, IOS-049): a `dash:` or `pay:` link with `r=`. The request
// is fetched and verified by dw-app (`bip70Open`) when this shows, which is when the user opened
// the link or chose to pay it; never in the background. Its payment goes through the normal
// confirm sheet (payment grant, signing window, limits), with the request's own draft: dw-app
// writes exactly the request's outputs into it before it signs, sends it at most once per order
// (`bip70Broadcast`), then tells the merchant and reads the answer.

import { leaveFinishedFlow, useBackHandler } from "../../app/navigation";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { errorMessage } from "../../api/errorText";
import type { Bip70Ack, Bip70Open, Bip70Payment, Bip70Request, NetworkInfo, OutPoint, PaymentRequestLink } from "../../api/generated/types";
import { useBackend, useLockStatus, usePlainSpendable, usePoolBalances, useShieldedStatus, useWallets } from "../../api/queries";
import { WAITS_FOR_NETWORK } from "../../api/queryDefaults";
import { closeSendDraft } from "../../api/send";
import { openPayForm, useUi } from "../../app/ui";
import { AmountText, Chip, DashButton } from "../../components/basics";
import { CopyValue, DetailRow } from "../../components/detail";
import { LoadingState } from "../../components/history";
import { showToast } from "../../components/toast";
import { useDisplay } from "../../format/display";
import { useCoreGap } from "../../payments/coreGap";
import { useCompact } from "../../app/layout";
import { useT } from "../../i18n";
import { FromStep } from "./PayFromBalance";
import { sourceLabel, type FromRow } from "./fromBalance";
import { fundsRows, tileSays, useChosenFunds, usePayFunds, type FundsChoice } from "./payFunds";
import { ConfirmSheet } from "./ConfirmSheet";
import { draftSpec, useEstimate, usePaySheets } from "./form";
import { confirmedOf, DEFAULT_ADVANCED, failureText as sendFailureText } from "./model";
import { heldShort } from "./sendFunds";
import { ackNote, expiryText, failureText, requestLive, type RequestFacts } from "./paymentRequest";
import { ResultSheet, SendingSheet } from "./ResultSheet";
import type { DraftApi, DraftSpec } from "./useDraft";
import "./paymentRequest.css";
import { NotKept } from "../../app/KeptPage";

type Shown = ReturnType<typeof useDisplay>;

const closed = (message: string) => ({ code: "send.cancelled", message, data: null });

/** Re-renders when the request expires, and every second while `ticking`. */
function useNow(expiresAt: number | null | undefined, ticking: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  // A request arrives after its fetch: count from then, not from the mount.
  useEffect(() => setNow(Date.now()), [expiresAt]);
  useEffect(() => {
    if (expiresAt == null || !requestLive(expiresAt, now)) return;
    const ms = ticking ? 1000 : Math.min(expiresAt * 1000 - Date.now() + 50, 2_147_483_647);
    const id = window.setTimeout(() => setNow(Date.now()), Math.max(0, ms));
    return () => window.clearTimeout(id);
  }, [expiresAt, now, ticking]);
  return now;
}

const factsOf = (r: Bip70Request, provider: string | undefined): RequestFacts => ({
  merchant: r.merchant,
  requestHost: r.requestHost,
  memo: r.memo,
  expiresAt: r.expiresAt,
  provider,
});

/** The request's draft (`bip70Draft`): estimated, signed and sent as the confirm sheet asks; sent with
 * `bip70Broadcast`. `giftOrder`: the request is a gift card order's, `provider`'s, and `send` sends it. */
export function useRequestDraft(
  walletId: string,
  locked: boolean,
  request: Bip70Request | null,
  giftOrder?: { provider: string; send: (requestId: string, draft: number, prepared: number) => Promise<Bip70Payment> },
): DraftApi {
  const { provider, send } = giftOrder ?? {};
  const forOrder = giftOrder !== undefined;
  const b = useBackend();
  const draftRef = useRef<Promise<number> | null>(null);
  const chainRef = useRef<Promise<unknown>>(Promise.resolve());
  const broadcastsRef = useRef(new Set<Promise<unknown>>());
  const acks = useRef(new Map<number, Bip70Ack>());
  const id = request?.id ?? null;
  const expiresAt = request?.expiresAt ?? null;

  const serial = useCallback(<T,>(job: () => Promise<T>): Promise<T> => {
    const run = chainRef.current.then(job, job);
    chainRef.current = run.catch(() => undefined);
    return run;
  }, []);

  const close = useCallback(async () => {
    const pending = draftRef.current;
    draftRef.current = null;
    const handle = await pending?.catch(() => null);
    if (handle === null || handle === undefined) return;
    const running = [...broadcastsRef.current];
    await Promise.allSettled(running);
    try {
      const { warning } = await closeSendDraft(handle, running.length > 0);
      if (warning) showToast(warning);
    } catch {
      // A handle a network switch already dropped.
    }
  }, []);

  useEffect(() => () => void close(), [close, walletId, id]);
  useEffect(() => {
    if (locked) void close();
  }, [close, locked]);

  const ensureDraft = useCallback(async (): Promise<number> => {
    if (locked || id === null) throw closed("The payment request is not open.");
    draftRef.current ??= b.bip70Draft(walletId, id);
    const made = draftRef.current;
    try {
      return await made;
    } catch (e) {
      if (draftRef.current === made) draftRef.current = null;
      throw e;
    }
  }, [b, walletId, locked, id]);

  const estimate = useCallback((_spec: DraftSpec) => serial(async () => b.draftEstimate(await ensureDraft())), [b, ensureDraft, serial]);

  const prepare = useCallback(
    (_spec: DraftSpec, grantId: string) =>
      serial(async () => {
        const d = await ensureDraft();
        if (!requestLive(expiresAt, Date.now())) throw { code: "uri.payment_request_expired", message: "the payment request has expired", data: null };
        return { draft: d, prepared: await b.draftPrepare(d, grantId) };
      }),
    [b, ensureDraft, serial, expiresAt],
  );

  const open = useCallback((_spec: DraftSpec) => serial(ensureDraft), [ensureDraft, serial]);

  const createUnsigned = useCallback(async () => {
    throw { code: "invalid_argument", message: "A payment request is paid from this wallet only.", data: null };
  }, []);

  const spendOnly = useCallback(
    (coins: OutPoint[] | null) => serial(async () => void (await b.draftSetSource(await ensureDraft(), coins ? { kind: "outpoints", outpoints: coins } : { kind: "any" }))),
    [b, ensureDraft, serial],
  );

  const broadcast = useCallback(
    (d: number, prepared: number) => {
      if (id === null) return Promise.reject(closed("The payment request is not open."));
      const run = (send ?? b.bip70Broadcast)(id, d, prepared).then(({ outcome, ack }) => {
        acks.current.set(prepared, ack);
        return outcome;
      });
      broadcastsRef.current.add(run);
      void run.finally(() => broadcastsRef.current.delete(run)).catch(() => undefined);
      return run;
    },
    [b, id, send],
  );

  const abandon = useCallback(async (d: number, prepared: number) => void (await b.draftAbandon(d, prepared).catch(() => null)), [b]);

  const sentNote = useCallback((prepared: number) => {
    const ack = acks.current.get(prepared);
    return ack ? ackNote(ack) : undefined;
  }, []);

  const facts = useMemo(() => (request ? factsOf(request, provider) : undefined), [request, provider]);
  return useMemo(
    () => ({ giftOrder: forOrder, paymentRequest: facts, sentNote, estimate, open, prepare, createUnsigned, broadcast, abandon, close, spendOnly }),
    [forOrder, facts, sentNote, estimate, open, prepare, createUnsigned, broadcast, abandon, close, spendOnly],
  );
}

/** The request's outputs as the confirm sheet's recipients, in its order. */
export function requestSpec(request: Bip70Request): DraftSpec | null {
  const [first, ...rest] = request.outputs.map((o) => ({ address: o.address, amount: o.amount, subtractFeeFromAmount: false, label: null, message: null }));
  return first ? draftSpec(first, null, DEFAULT_ADVANCED, rest) : null;
}

/** What the page shows for the request, before any sheet. */
export type RequestView =
  | { kind: "loading"; host: string | null }
  | { kind: "failed"; open: Extract<Bip70Open, { kind: "failed" }> }
  | { kind: "error"; text: string }
  | { kind: "ready"; request: Bip70Request };

export function RequestPanel({
  view,
  shown,
  nowMs,
  problem,
  canReview,
  watchOnly,
  onReview,
  onRetry,
  onFallback,
  onBack,
  reviewRef,
  from = null,
  sentBefore = false,
}: {
  view: RequestView;
  shown: Shown;
  nowMs: number;
  /** Why Review is off (an estimate's refusal); `null` when it is not. */
  problem: string | null;
  canReview: boolean;
  watchOnly: boolean;
  onReview: () => void;
  onRetry: () => void;
  onFallback: () => void;
  onBack: () => void;
  reviewRef?: React.Ref<HTMLButtonElement>;
  /** The balances it can be paid from, where there is a choice. */
  from?: { rows: readonly FromRow<FundsChoice>[]; choice: FundsChoice; onChange: (choice: FundsChoice) => void; disabled: boolean } | null;
  /** Whether this wallet already sent to the link's own address; `null` while that is being read. */
  sentBefore?: boolean | null;
}) {
  const t = useT();
  // A phone says who is paid and the amount once, on one edge (B2-10); a window keeps its dialog.
  const compact = useCompact();
  const unit = shown.name;
  if (view.kind === "loading") {
    return (
      <section className="card-l1 request-panel" data-testid="pay-request">
        <h2>{t("pay.request.title")}</h2>
        <LoadingState testId="pay-request-loading" text={view.host ? t("pay.request.loading", { host: view.host }) : t("pay.request.loadingNoHost")} />
      </section>
    );
  }
  if (view.kind === "failed" || view.kind === "error") {
    const fallback = view.kind === "failed" ? view.open.fallback : null;
    return (
      <section className="card-l1 request-panel" data-testid="pay-request">
        <h2>{t("pay.request.title")}</h2>
        <p className="form-problem" role="alert" data-testid="pay-request-failure">
          {view.kind === "failed" ? failureText(view.open.reason) : view.text}
        </p>
        {fallback && (
          <p className="placeholder-note" data-testid="pay-request-fallback-note">
            {t("pay.request.fallbackNote")}
          </p>
        )}
        {fallback && sentBefore === true && (
          <p className="form-problem" data-testid="pay-request-fallback-sent">
            {t("pay.request.fallbackSent")}
          </p>
        )}
        <div className="sheet-actions sheet-actions-fit">
          <DashButton variant="tintedGray" size="large" data-testid="pay-request-back" onClick={onBack}>
            {t("pay.request.back")}
          </DashButton>
          {fallback && (
            <DashButton variant="tintedBlue" size="large" data-testid="pay-request-fallback" disabled={sentBefore === null} onClick={onFallback}>
              {t("pay.request.payAddress")}
            </DashButton>
          )}
          <DashButton variant="filledBlue" size="large" data-testid="pay-request-retry" onClick={onRetry}>
            {t("pay.request.tryAgain")}
          </DashButton>
        </div>
      </section>
    );
  }
  const r = view.request;
  const live = requestLive(r.expiresAt, nowMs);
  const many = r.outputs.length > 1;
  return (
    <section className="card-l1 request-panel" data-testid="pay-request">
      <h2>{t("pay.request.title")}</h2>
      <div className="confirm-summary">
        <AmountText className="confirm-amount" text={shown.exact(r.total)} unitName={unit} glyphFactor={0.8} />
        {!compact && <p className="placeholder-note">{t("pay.request.feeNote")}</p>}
      </div>
      <dl className="detail-list" data-testid="pay-request-facts">
        {compact ? (
          // Who is paid: the name the merchant's certificate proved, else where the request came from.
          <DetailRow label={t("pay.request.payTo")} testId="pay-request-merchant">
            <span className="confirm-label verbatim" data-testid={r.merchant.kind === "verified" ? "pay-request-name" : undefined}>
              {r.merchant.kind === "verified" ? r.merchant.name : r.requestHost}
            </span>
          </DetailRow>
        ) : (
        <DetailRow label={t("pay.request.merchant")} testId="pay-request-merchant">
          {r.merchant.kind === "verified" ? (
            <span className="request-merchant">
              <span className="confirm-label verbatim" data-testid="pay-request-name">{r.merchant.name}</span>
              <Chip tone="info">{t("pay.request.verified")}</Chip>
            </span>
          ) : (
            <span className="request-merchant">
              <span className="confirm-label verbatim">{r.requestHost}</span>
              <Chip tone="warning">{t("pay.request.unverified")}</Chip>
            </span>
          )}
        </DetailRow>
        )}
        {!compact && r.merchant.kind === "verified" && (
          <DetailRow label={t("pay.request.requestedFrom")} testId="pay-request-host">
            <span className="verbatim">{r.requestHost}</span>
          </DetailRow>
        )}
        {r.memo && (
          <DetailRow label={t("pay.request.memo")} testId="pay-request-memo">
            <span className="verbatim">{r.memo}</span>
          </DetailRow>
        )}
        {!compact && r.outputs.map((o, i) => (
          <DetailRow key={o.address} label={i === 0 ? (many ? t("pay.request.payToMany", { count: r.outputs.length }) : t("pay.request.payTo")) : ""} testId={`pay-request-output-${i}`}>
            <span className="request-output">
              <span className="address-full">{o.address}</span>
              <AmountText className="detail-amount" text={shown.exact(o.amount)} unitName={unit} glyph={false} />
            </span>
          </DetailRow>
        ))}
        {!compact && (
          <DetailRow label={t("pay.request.total")} testId="pay-request-total">
            <AmountText text={shown.exact(r.total)} unitName={unit} glyph={false} />
          </DetailRow>
        )}
        <DetailRow label={t("pay.request.expires")} testId="pay-request-expiry">
          {expiryText(r.expiresAt, nowMs)}
        </DetailRow>
        {r.paidTxid && (
          <DetailRow label={t("pay.request.paidTxid")} testId="pay-request-paid-txid">
            <CopyValue value={r.paidTxid} action={t("pay.result.copyTxid")} mono truncate />
          </DetailRow>
        )}
      </dl>
      {r.merchant.kind === "verified" ? (
        !compact && (
          <p className="placeholder-note" data-testid="pay-request-verified-note">
            {t("pay.request.verifiedNote")}
          </p>
        )
      ) : (
        <p className="fee-warning" data-testid="pay-request-unverified-note">
          {t("pay.request.unverifiedNote", { host: r.requestHost })}
        </p>
      )}
      {from && !r.paidTxid && live && !watchOnly && <FromStep rows={from.rows} source={from.choice} onChange={from.onChange} disabled={from.disabled} />}
      {r.paidTxid ? (
        <p className="placeholder-note" role="status" data-testid="pay-request-paid">
          {t("pay.request.paid")}
        </p>
      ) : !live ? (
        <p className="form-problem" role="alert" data-testid="pay-request-expired">
          {t("pay.request.expired")}
        </p>
      ) : watchOnly ? (
        <p className="form-problem" role="alert" data-testid="pay-request-watch-only">
          {t("pay.request.watchOnly")}
        </p>
      ) : (
        problem && (
          <p className="form-problem" role="alert" data-testid="pay-request-problem">
            {problem}
          </p>
        )
      )}
      <div className="sheet-actions sheet-actions-fit">
        {/* A phone goes back from its header while Review is offered; the other states keep their Back. */}
        {!(compact && !r.paidTxid && live && !watchOnly) && (
          <DashButton variant="tintedGray" size="large" data-testid="pay-request-back" onClick={onBack}>
            {t("pay.request.back")}
          </DashButton>
        )}
        {!r.paidTxid && live && !watchOnly && (
          <DashButton ref={reviewRef} variant="filledBlue" size="large" data-testid="pay-request-review" disabled={!canReview} onClick={onReview}>
            {t("pay.request.review")}
          </DashButton>
        )}
      </div>
    </section>
  );
}

/** `opened`: which opening of a link this is (`payLinks`): each opening fetches the request again,
 * a remount of the same one (after a lock) shows the answer it had. */
export function PaymentRequestPay({ link, opened: openedAs, walletId, network }: { link: PaymentRequestLink; opened: number; walletId: string; network: NetworkInfo }) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const shown = useDisplay(network);
  const locked = useLockStatus().data?.state === "locked";
  const watchOnly = useWallets().data?.find((w) => w.walletId === walletId)?.watchOnly === true;
  const [attempt, setAttempt] = useState(0);
  const queryKey = ["pay-request", network.dirName, walletId, link.uri, openedAs, attempt] as const;
  const opened = useQuery({
    queryKey,
    queryFn: () => b.bip70Open(link.uri),
    retry: false,
    ...WAITS_FOR_NETWORK,
    staleTime: Infinity,
    gcTime: 5 * 60_000,
  });
  const request = opened.data?.kind === "ready" ? opened.data.request : null;
  const fallbackAddress = opened.data?.kind === "failed" ? (opened.data.fallback?.address ?? null) : null;
  const sentQuery = useQuery({
    queryKey: ["pay-request-sent-before", network.dirName, walletId, fallbackAddress],
    queryFn: () => b.historyPage(walletId, { sort: "newestFirst", cursor: null, limit: 1, categories: ["sent"], text: fallbackAddress }),
    enabled: fallbackAddress !== null,
    staleTime: 0,
    gcTime: 0,
  });
  // A history read that failed warns too: it cannot rule a payment out.
  const sentBefore = sentQuery.isPending ? null : sentQuery.isError || sentQuery.data.rows.length > 0;
  const [choice, setChoice] = useState<FundsChoice>("auto");
  const own = usePlainSpendable(walletId).data;
  const funds = usePayFunds(walletId, choice, own, request !== null && !watchOnly);
  const discreet = useUi((s) => s.discreet);
  const held = (duffs: number) => (discreet ? null : shown.briefWithUnit(duffs));
  const draft = useChosenFunds(walletId, useRequestDraft(walletId, locked, request), network, request?.expiresAt ?? 0, t("pay.request.fundedMoved"), funds.choice);
  const sheets = usePaySheets(`request:${walletId}:${request?.id ?? "none"}`, walletId, draft, () => undefined, null, "opened");
  const { phase } = sheets;
  // The order has its payment now: the page says so, and offers no second one.
  const recordPaid = (txid: string) =>
    client.setQueryData<Bip70Open>(queryKey, (o) => (o?.kind === "ready" ? { ...o, request: { ...o.request, paidTxid: txid } } : o));
  const sentInBackground = phase.kind === "result" && phase.dismissed && phase.outcome.kind === "sent" ? phase.outcome.txid : null;
  useEffect(() => {
    if (sentInBackground === null) return;
    recordPaid(sentInBackground);
    sheets.done(false);
  }, [sentInBackground, recordPaid, sheets]);
  const nowMs = useNow(request?.expiresAt, phase.kind === "editing");
  const live = request !== null && requestLive(request.expiresAt, nowMs);
  const spec = useMemo(() => (request ? requestSpec(request) : null), [request]);
  const settled = request !== null && request.paidTxid !== null;
  const { estimate, general, ready } = useEstimate(walletId, draft, spec, DEFAULT_ADVANCED, locked || sheets.held || settled || !live || watchOnly, shown, `bip70:${request?.id ?? ""}:${funds.choice}:${funds.comes}`);
  // A link can open the app: a request refused before Shielded was read is estimated again once it is, once for each
  // reading (an estimate that runs again is no error meanwhile, so the refusal alone would ask forever).
  const { data: shielded } = useShieldedStatus(walletId, true, estimate.isError);
  const shieldedNow = shielded ? `${shielded.ready} ${shielded.balance}` : null;
  const { isError: refused, refetch: estimateAgain } = estimate;
  const askedAt = useRef<string | null>(null);
  useEffect(() => {
    if (!refused || shieldedNow === null || askedAt.current === shieldedNow) return;
    askedAt.current = shieldedNow;
    void estimateAgain();
  }, [refused, shieldedNow, estimateAgain]);
  const platform = usePoolBalances(walletId).platform;
  const coreGap = useCoreGap(walletId, network, own ?? null, "send");
  const short = request !== null && funds.choice !== "shielded"
    ? heldShort(general, {
      asked: request.total, most: funds.available, parts: coreGap,
      platform: funds.choice === "auto" && typeof platform === "number" && platform > 0 ? t("pay.funds.inPlatform", { amount: discreet ? shown.masked() : shown.briefWithUnit(platform) }) : null,
    }, (d) => (discreet ? shown.masked() : shown.withUnit(d)))
    : null;
  const problem = short ?? general ?? (estimate.isError ? sendFailureText(estimate.error, shown.chain, shown.amountUnit) : null);
  const reviewButton = useRef<HTMLButtonElement>(null);
  // A phone's Back is its header (and the system's back): it does what the request's Back does, back to Send's form.
  useBackHandler(useCompact(), () => openPayForm(), { page: true });

  const view: RequestView = opened.isPending
    ? { kind: "loading", host: link.host }
    : opened.isError
      ? { kind: "error", text: errorMessage(opened.error) }
      : opened.data.kind === "failed"
        ? { kind: "failed", open: opened.data }
        : { kind: "ready", request: opened.data.request };

  return (
    <>
      <NotKept when={sheets.inFlight} />
      <RequestPanel
        view={view}
        shown={shown}
        nowMs={nowMs}
        problem={tileSays(funds, problem) ? null : problem}
        canReview={ready && !!estimate.data && !!spec}
        watchOnly={watchOnly}
        from={funds.offered && request ? { rows: fundsRows(funds, { label: sourceLabel("core"), balance: own === undefined ? null : held(own), reason: null }, held, request.total), choice: funds.choice, onChange: setChoice, disabled: phase.kind !== "editing" } : null}
        reviewRef={reviewButton}
        sentBefore={sentBefore}
        onReview={() => {
          if (phase.kind !== "editing" || !spec || !estimate.data || !request || !requestLive(request.expiresAt, Date.now())) return;
          sheets.review(confirmedOf(spec.recipient, estimate.data, spec.change, spec.more), spec);
        }}
        onRetry={() => setAttempt((n) => n + 1)}
        onFallback={() => {
          const fallback = opened.data?.kind === "failed" ? opened.data.fallback : null;
          if (fallback) openPayForm({ payPrefill: { address: fallback.address, amount: fallback.amount, label: fallback.label, message: fallback.message, username: null, memo: fallback.memo } });
        }}
        onBack={() => openPayForm()}
      />
      {phase.kind === "confirm" && (
        <ConfirmSheet
          confirmed={phase.confirmed}
          spec={phase.spec}
          coins={DEFAULT_ADVANCED}
          walletId={walletId}
          network={network}
          draft={draft}
          returnFocus={() => reviewButton.current}
          onCancel={sheets.cancel}
          onOutcome={sheets.outcome}
          onSend={sheets.begin}
        />
      )}
      {phase.kind === "sending" && !phase.dismissed && <SendingSheet sending={phase.sending} network={network} onClose={sheets.cancel} />}
      {phase.kind === "sending" && phase.dismissed && (
        <p className="field-hint" role="status" data-testid="pay-request-sending">
          {t("pay.confirm.sending")}
        </p>
      )}
      {phase.kind === "result" && sentInBackground === null && (
        <ResultSheet
          outcome={phase.outcome}
          network={network}
          draft={draft}
          returnFocus={() => reviewButton.current}
          retrying={phase.retrying}
          onRetry={sheets.retry}
          onDone={(show) => {
            const { outcome } = phase;
            if (outcome.kind !== "failed") recordPaid(outcome.txid);
            sheets.done(show);
            if (outcome.kind === "sent" && !show) leaveFinishedFlow();
          }}
        />
      )}
    </>
  );
}
